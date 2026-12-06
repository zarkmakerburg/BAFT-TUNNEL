//! `baft-tunnel security`: read-only view of the trust state the local agent reports.
//!
//! Mission M06's M2 item 1 is "PKI/certificate/CRL status and safe operator workflow". The agent
//! already publishes that status (`GET /v1/security`: `crl_seconds_remaining`/`crl_state` and, since
//! the certificate-state slice, `certificate_seconds_remaining`/`certificate_state`), but an
//! operator without a browser had no way to ask for it: `baft-tunnel doctor` reads one *config file*
//! offline, and the panel is the only live reader.
//!
//! This command adds no rule of its own. A state is exactly the agent's string; one the agent does
//! not publish — an agent older than the field, a missing member, an unrecognised value — is
//! `unknown` here and is never reported as `ok`. The command only ranks those states for an exit
//! code (definite failure 1, inconclusive 2, warning 0, matching `doctor`'s convention) and prints
//! the seconds the agent sent, unedited.

use std::path::Path;

use anyhow::Result;
use serde_json::{Value, json};

use crate::policy_cli::{exchange, loopback_target, read_token};

const PATH: &str = "/v1/security";

/// What the command reports about one trust component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// The engine does not use TLS at all, so there is no trust state to report.
    NoTls,
    Ok,
    /// Valid but inside the agent's planning window (`renew_soon`).
    Warn,
    /// Needs action now (`renew_now`, `expired`).
    Action,
    /// The agent did not publish a state this build understands; nothing is claimed.
    Unknown,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoTls => "no-tls",
            Self::Ok => "ok",
            Self::Warn => "warning",
            Self::Action => "needs-action",
            Self::Unknown => "unknown",
        }
    }

    /// `doctor`'s convention: 1 for a definite failure, 2 for an inconclusive reading, 0 otherwise.
    /// A warning does not fail, and an engine without TLS has no trust state to fail.
    pub fn exit_code(self) -> i32 {
        match self {
            Self::NoTls | Self::Ok | Self::Warn => 0,
            Self::Action => 1,
            Self::Unknown => 2,
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Action => 4,
            Self::Unknown => 3,
            Self::Warn => 2,
            Self::Ok => 1,
            Self::NoTls => 0,
        }
    }
}

/// One component's reading, kept verbatim from the agent plus the field it came from.
#[derive(Debug, Clone)]
pub struct Finding {
    pub component: &'static str,
    pub field: &'static str,
    pub state: String,
    pub seconds: Option<i64>,
    pub level: Level,
    pub detail: String,
    /// The agent's own remedy for an unreadable CRL (`crl_next`), printed instead of this command's
    /// generic advice when it is published. None for every other state and component.
    pub published_next: Option<String>,
}

/// The agent's state string, ranked for presentation. This is the only place the command interprets
/// a state, and every arm is an exact value the agent documents; anything else is `unknown`.
fn level_of(state: &str) -> Level {
    match state {
        "ok" => Level::Ok,
        "renew_soon" => Level::Warn,
        "renew_now" | "expired" => Level::Action,
        _ => Level::Unknown,
    }
}

fn component(security: &Value, name: &'static str, field: &'static str) -> Finding {
    let published = security[field].as_str();
    let state = published.unwrap_or("unknown").to_string();
    let level = level_of(&state);
    let seconds = security[format!("{name}_seconds_remaining")].as_i64();
    // The agent explains a CRL it could not read (`crl_error`/`crl_next`); a state it published as
    // `unknown` therefore has a cause, and the operator gets it instead of "not reported".
    let reason = security[format!("{name}_error")].as_str();
    let detail = match (published, reason) {
        (Some(_), Some(reason)) => reason.to_string(),
        (Some(_), None) => String::new(),
        (None, _) => format!(
            "the agent did not report {field} (an agent older than this command does not publish it); \
             nothing is claimed about this component"
        ),
    };
    let published_next = (name == "crl")
        .then(|| security["crl_next"].as_str())
        .flatten()
        .map(str::to_string);
    Finding {
        component: name,
        field,
        state,
        seconds,
        level,
        detail,
        published_next,
    }
}

/// Rank the agent's published states. No component is invented and no state is derived from the
/// seconds count: a certificate with `-86401` seconds and no `certificate_state` is `unknown`, not
/// `expired`, because this command does not own that rule.
pub fn verdict(security: &Value) -> (Level, Vec<Finding>) {
    if security["tls"] != json!(true) {
        return (Level::NoTls, Vec::new());
    }
    let findings = vec![
        component(security, "certificate", "certificate_state"),
        component(security, "crl", "crl_state"),
    ];
    let level = findings
        .iter()
        .map(|f| f.level)
        .max_by_key(|l| l.rank())
        .unwrap_or(Level::Unknown);
    (level, findings)
}

fn seconds_text(seconds: Option<i64>) -> String {
    match seconds {
        Some(s) => format!("{s} s remaining"),
        None => "remaining time not reported".to_string(),
    }
}

fn next_step(f: &Finding) -> Option<String> {
    if let Some(published) = &f.published_next {
        return Some(published.clone());
    }
    match (f.component, f.level) {
        ("certificate", Level::Action) => Some(
            "renew this node's certificate and install it before the next session; an expired one \
             fails every TLS handshake"
                .to_string(),
        ),
        ("certificate", Level::Warn) => {
            Some("plan the certificate renewal now; the agent renews nothing by itself".to_string())
        }
        ("certificate", Level::Unknown) => Some(
            "re-run against an agent that reports certificate_state, or read GET /v1/security \
             directly"
                .to_string(),
        ),
        ("crl", Level::Action) => Some(
            "renew the CRL (baft-pki.sh renew-crl) and distribute it (push-crl.sh)".to_string(),
        ),
        ("crl", Level::Warn) => {
            Some("renew the CRL (baft-pki.sh renew-crl) before its expiry".to_string())
        }
        ("crl", Level::Unknown) => {
            Some("make the CRL readable by the agent to learn its state".to_string())
        }
        _ => None,
    }
}

/// Text form. The state, the seconds and the field name are the agent's or the message says they
/// are missing; nothing is filled in.
pub fn render(security: &Value, level: Level, findings: &[Finding]) -> String {
    let mut out = String::new();
    out.push_str(&format!("security: {}\n", level.as_str()));
    out.push_str(&format!(
        "  engine: {}\n",
        security["engine"].as_str().unwrap_or("unknown")
    ));
    if level == Level::NoTls {
        out.push_str("  this engine does not use TLS, so there is no certificate or CRL state\n");
        return out;
    }
    for f in findings {
        out.push_str(&format!(
            "  {}: {} ({})\n",
            f.component,
            f.state,
            seconds_text(f.seconds)
        ));
        if !f.detail.is_empty() {
            out.push_str(&format!("    {}\n", f.detail));
        }
        if let Some(next) = next_step(f) {
            out.push_str(&format!("    next: {next}\n"));
        }
    }
    out
}

/// The `--json` form: the agent's object exactly as returned, plus this command's ranking of it.
pub fn render_json(security: &Value, level: Level, findings: &[Finding]) -> Value {
    json!({
        "verdict": {
            "level": level.as_str(),
            "exit_code": level.exit_code(),
            "components": findings.iter().map(|f| json!({
                "component": f.component,
                "field": f.field,
                "state": f.state,
                "seconds_remaining": f.seconds,
                "level": f.level.as_str(),
            })).collect::<Vec<_>>(),
        },
        "security": security,
    })
}

/// One read of `GET /v1/security` through the loopback agent. A refused or unreadable answer is an
/// error: only a read that did not happen is a failure here, never an invented state.
pub async fn read(agent: &str, token_file: &Path) -> Result<Value> {
    let target = loopback_target(agent)?;
    if !token_file.is_file() {
        anyhow::bail!(missing_token(token_file));
    }
    let token = read_token(token_file)?;
    let (code, value) = exchange(&target, "GET", PATH, &token, None).await?;
    if code != 200 {
        let reason = value["error"]
            .as_str()
            .or(value["reason"].as_str())
            .unwrap_or("no reason given");
        anyhow::bail!("the agent refused {PATH} with {code}: {reason}");
    }
    if value.get("engine").is_none() {
        anyhow::bail!(
            "the agent's answer is not a security object (no `engine`) but a {code} JSON body"
        );
    }
    Ok(value)
}

/// A missing token file is a configuration error the operator can fix; name the path.
pub fn missing_token(path: &Path) -> String {
    format!(
        "no agent token at {}; pass --token-file PATH",
        path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(tls: bool, cert: Option<&str>, crl: Option<&str>) -> Value {
        let mut v = json!({"engine": "tcp-tls", "tls": tls});
        if let Some(c) = cert {
            v["certificate_state"] = json!(c);
        }
        if let Some(c) = crl {
            v["crl_state"] = json!(c);
        }
        v
    }

    #[test]
    fn an_engine_without_tls_has_no_trust_state_and_does_not_fail() {
        let (level, findings) = verdict(&json!({"engine": "udp", "tls": false}));
        assert_eq!(level, Level::NoTls);
        assert!(findings.is_empty());
        assert_eq!(level.exit_code(), 0);
        let text = render(&json!({"engine": "udp", "tls": false}), level, &findings);
        assert!(text.contains("does not use TLS"), "{text}");
        assert!(!text.contains("ok ("), "nothing is claimed: {text}");
    }

    #[test]
    fn healthy_states_exit_zero_and_are_repeated_verbatim() {
        let security = json!({
            "engine": "tcp-tls", "tls": true,
            "certificate_state": "ok", "certificate_seconds_remaining": 7_775_999,
            "crl_state": "ok", "crl_seconds_remaining": 2_592_000,
        });
        let (level, findings) = verdict(&security);
        assert_eq!(level, Level::Ok);
        assert_eq!(level.exit_code(), 0);
        let text = render(&security, level, &findings);
        assert!(
            text.contains("certificate: ok (7775999 s remaining)"),
            "{text}"
        );
        assert!(text.contains("crl: ok (2592000 s remaining)"), "{text}");
    }

    /// A CRL the agent could not read is published as `unknown` **with** the cause and the agent's
    /// own remedy. Without this the terminal told an operator "make the CRL readable" while the
    /// tunnel was refusing every connection and the agent already knew why (a bundle with two lists
    /// from one issuer, for instance). The state and the ranking stay the agent's.
    #[test]
    fn a_refused_crl_prints_the_agents_reason_and_remedy_instead_of_a_generic_line() {
        let security = json!({
            "engine": "tcp-tls", "tls": true,
            "certificate_state": "ok", "certificate_seconds_remaining": 7_775_999,
            "crl_state": "unknown", "crl_seconds_remaining": null,
            "crl_error": "certificate revocation list file /etc/baft-tunnel/ca.crl has two CRLs \
                          from the same issuer (CN=baft-ca): a verifier keeps one list per issuer",
            "crl_next": "replace the CRL file with one list per issuer",
        });
        let (level, findings) = verdict(&security);
        assert_eq!(
            level,
            Level::Unknown,
            "the agent's state is still the agent's"
        );
        assert_eq!(level.exit_code(), 2);
        let crl = findings
            .iter()
            .find(|f| f.component == "crl")
            .expect("a crl finding");
        assert!(
            crl.detail.contains("two CRLs from the same issuer"),
            "the cause must be printed, got {:?}",
            crl.detail
        );
        let text = render(&security, level, &findings);
        assert!(
            text.contains("two CRLs from the same issuer"),
            "the rendered text must carry the reason: {text}"
        );
        assert!(
            text.contains("next: replace the CRL file with one list per issuer"),
            "the agent's remedy must win over this command's generic advice: {text}"
        );
        assert!(
            !text.contains("make the CRL readable by the agent"),
            "the generic advice must not stand in when the agent published one: {text}"
        );
    }

    #[test]
    fn the_agents_planning_window_is_a_warning_and_does_not_fail_the_command() {
        let (level, _) = verdict(&state(true, Some("ok"), Some("renew_soon")));
        assert_eq!(level, Level::Warn);
        assert_eq!(level.exit_code(), 0);
    }

    #[test]
    fn states_that_need_action_now_exit_one() {
        for state_name in ["renew_now", "expired"] {
            let (level, _) = verdict(&state(true, Some(state_name), Some("ok")));
            assert_eq!(level, Level::Action, "{state_name}");
            assert_eq!(level.exit_code(), 1, "{state_name}");
        }
        // A negative seconds count alone changes nothing: the state is still the agent's.
        let security = json!({
            "engine": "tcp-tls", "tls": true,
            "certificate_state": "expired", "certificate_seconds_remaining": -86_401,
            "crl_state": "ok", "crl_seconds_remaining": 0,
        });
        let (level, findings) = verdict(&security);
        assert_eq!(level, Level::Action);
        let text = render(&security, level, &findings);
        assert!(
            text.contains("certificate: expired (-86401 s remaining)"),
            "{text}"
        );
        assert!(text.contains("renew this node's certificate"), "{text}");
    }

    #[test]
    fn a_state_the_agent_does_not_publish_is_unknown_never_ok() {
        // The pre-certificate-state agent: seconds present, no classification.
        let security = json!({
            "engine": "tcp-tls", "tls": true,
            "certificate_seconds_remaining": 7_775_999,
            "crl_state": "ok", "crl_seconds_remaining": 2_592_000,
        });
        let (level, findings) = verdict(&security);
        assert_eq!(level, Level::Unknown, "an unreported state is inconclusive");
        assert_eq!(level.exit_code(), 2);
        let cert = findings
            .iter()
            .find(|f| f.component == "certificate")
            .expect("certificate finding");
        assert_eq!(cert.state, "unknown");
        assert!(cert.detail.contains("did not report certificate_state"));
        let text = render(&security, level, &findings);
        assert!(text.contains("certificate: unknown"), "{text}");
        assert!(!text.contains("certificate: ok"), "{text}");
        // A malformed or unrecognised value is unknown too.
        assert_eq!(
            verdict(&state(true, Some("fine"), Some("ok"))).0,
            Level::Unknown
        );
        assert_eq!(
            verdict(&json!({"engine": "tcp-tls", "tls": true})).0,
            Level::Unknown
        );
    }

    #[test]
    fn a_definite_failure_outranks_an_inconclusive_one() {
        // crl expired is definite even when the certificate state is not published.
        let security = json!({
            "engine": "tcp-tls", "tls": true,
            "crl_state": "expired", "crl_seconds_remaining": -1,
        });
        let (level, _) = verdict(&security);
        assert_eq!(level, Level::Action);
        assert_eq!(level.exit_code(), 1);
        // unknown outranks a warning, which outranks ok.
        assert_eq!(
            verdict(&state(true, None, Some("renew_soon"))).0,
            Level::Unknown
        );
        assert_eq!(
            verdict(&state(true, Some("renew_soon"), Some("ok"))).0,
            Level::Warn
        );
    }

    #[test]
    fn the_json_form_carries_the_agent_object_unchanged_next_to_the_ranking() {
        let security = state(true, Some("renew_now"), Some("ok"));
        let (level, findings) = verdict(&security);
        let out = render_json(&security, level, &findings);
        assert_eq!(
            out["security"], security,
            "the agent's object is not rewritten"
        );
        assert_eq!(out["verdict"]["level"], json!("needs-action"));
        assert_eq!(out["verdict"]["exit_code"], json!(1));
        let components = out["verdict"]["components"].as_array().unwrap();
        assert_eq!(components.len(), 2);
        assert_eq!(components[0]["field"], json!("certificate_state"));
        assert_eq!(components[1]["field"], json!("crl_state"));
    }

    #[test]
    fn a_missing_token_reads_as_a_fixable_configuration_error() {
        let text = missing_token(Path::new("/var/lib/baft-tunnel-agent/token"));
        assert!(text.contains("--token-file"), "{text}");
        assert!(text.contains("/var/lib/baft-tunnel-agent/token"), "{text}");
    }
}
