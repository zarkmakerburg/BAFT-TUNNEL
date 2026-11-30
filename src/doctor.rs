//! `baft-tunnel doctor` (ADR-0042): read-only checks of one config file on this host.
//! Results are PASS / WARNING / FAIL / UNKNOWN. UNKNOWN means "tried, inconclusive" and is never
//! folded into PASS. Anything that needs a live agent (integrity, link health) is listed under
//! `not_checked`, not reported as a result. No secrets are read or printed, nothing is changed.

use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Warning,
    Fail,
    Unknown,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warning => "WARNING",
            Self::Fail => "FAIL",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub id: String,
    pub status: Status,
    pub detail: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub checks: Vec<Check>,
    pub not_checked: Vec<String>,
}

const CERT_WARNING_SECONDS: i64 = 30 * 24 * 3600;
const CRL_WARNING_SECONDS: i64 = 72 * 3600;

impl Report {
    fn add(&mut self, id: &str, status: Status, detail: impl Into<String>) {
        self.checks.push(Check {
            id: id.to_owned(),
            status,
            detail: detail.into(),
        });
    }

    /// 1 when any check failed, else 2 when any is unknown, else 0 (warnings do not fail), so a
    /// script can never read an inconclusive run as healthy.
    pub fn exit_code(&self) -> u8 {
        if self.checks.iter().any(|c| c.status == Status::Fail) {
            1
        } else if self.checks.iter().any(|c| c.status == Status::Unknown) {
            2
        } else {
            0
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "application": "baft-tunnel",
            "exit_code": self.exit_code(),
            "checks": self.checks.iter().map(|c| json!({
                "id": c.id, "status": c.status.as_str(), "detail": c.detail
            })).collect::<Vec<_>>(),
            "not_checked": self.not_checked,
        })
    }

    pub fn human(&self) -> String {
        let mut out = String::new();
        for c in &self.checks {
            out.push_str(&format!(
                "{:<8} {:<22} {}\n",
                c.status.as_str(),
                c.id,
                c.detail
            ));
        }
        for n in &self.not_checked {
            out.push_str(&format!("-        not checked            {n}\n"));
        }
        out.push_str(&format!("exit code {}\n", self.exit_code()));
        out
    }
}

fn expiry_status(seconds: i64, warn_below: i64) -> Status {
    if seconds <= 0 {
        Status::Fail
    } else if seconds < warn_below {
        Status::Warning
    } else {
        Status::Pass
    }
}

fn check_key_permissions(report: &mut Report, key: &Path) {
    match std::fs::metadata(key) {
        Ok(meta) if meta.permissions().mode() & 0o077 == 0 => report.add(
            "key.permissions",
            Status::Pass,
            "private key is not group/other accessible",
        ),
        Ok(_) => report.add(
            "key.permissions",
            Status::Fail,
            "private key is readable by group or others; run chmod 600 on it",
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => report.add(
            "key.permissions",
            Status::Fail,
            "private key file does not exist",
        ),
        Err(e) => report.add(
            "key.permissions",
            Status::Unknown,
            format!("cannot inspect the private key as this user ({})", e.kind()),
        ),
    }
}

/// The certificate and the private key must be one pair. Nothing else offline can see a mismatch:
/// the file is present, the key is 0600, the certificate has not expired — and every TLS handshake
/// still fails because the leaf's public key is not the key's. This check derives the public key
/// from the configured private key and compares it with the leaf's SubjectPublicKeyInfo, so it
/// needs no signature round-trip and no network.
fn check_key_matches_certificate(report: &mut Report, cert: &Path, key: &Path) {
    // A missing file already fails `tls.cert` / `key.permissions`; a second failure here would just
    // be noise, and "unknown" would understate a condition the operator is already told to fix.
    if !cert.is_file() || !key.is_file() {
        return;
    }
    // The leaf is the first certificate in the configured file, as rustls reads it.
    let leaf = match crate::tls::certificates(cert) {
        Ok(chain) => match chain.into_iter().next() {
            Some(leaf) => leaf,
            None => {
                report.add(
                    "cert.keymatch",
                    Status::Unknown,
                    "the certificate file has no certificate",
                );
                return;
            }
        },
        Err(e) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                format!("cannot read the certificate: {e:#}"),
            );
            return;
        }
    };
    let expected = match x509_parser::parse_x509_certificate(leaf.as_ref()) {
        Ok((_, parsed)) => parsed.tbs_certificate.subject_pki.raw.to_vec(),
        Err(e) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                format!("cannot parse the certificate: {e}"),
            );
            return;
        }
    };
    let der = match crate::tls::private_key(key) {
        Ok(der) => der,
        Err(e) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                format!("cannot read the private key: {e:#}"),
            );
            return;
        }
    };
    let signing = match rustls::crypto::ring::sign::any_supported_type(&der) {
        Ok(signing) => signing,
        Err(_) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                "this build cannot sign with the private key's algorithm, so the pair is not verified",
            );
            return;
        }
    };
    match signing.public_key() {
        Some(actual) if actual.as_ref() == expected.as_slice() => report.add(
            "cert.keymatch",
            Status::Pass,
            "the private key matches the certificate's public key",
        ),
        Some(_) => report.add(
            "cert.keymatch",
            Status::Fail,
            "the private key does not match the certificate; every TLS handshake fails until the pair matches",
        ),
        None => report.add(
            "cert.keymatch",
            Status::Unknown,
            "the signing key does not expose a public key, so the pair is not verified",
        ),
    }
}

fn check_file_exists(report: &mut Report, id: &str, path: &Path) {
    if path.is_file() {
        report.add(id, Status::Pass, "file present");
    } else {
        report.add(id, Status::Fail, "file is missing");
    }
}

/// Run every offline check; `network` adds one TCP connect per dialed remote (no data is sent).
pub fn run(path: &Path, network: bool) -> Report {
    let mut report = Report::default();
    let config = match config::load(path) {
        Ok(c) => {
            report.add("config.parse", Status::Pass, "JSON parsed, no unknown keys");
            c
        }
        Err(e) => {
            report.add("config.parse", Status::Fail, format!("{e:#}"));
            return report;
        }
    };
    match config.validate_public() {
        Ok(()) => report.add(
            "config.validate",
            Status::Pass,
            "identities, sockets and engine settings are valid",
        ),
        Err(e) => report.add("config.validate", Status::Fail, format!("{e:#}")),
    }
    let (local, peer, tunnel) = config.ids();
    report.add(
        "node.identity",
        Status::Pass,
        format!(
            "{local} -> {peer}, tunnel {tunnel}, {} / {}",
            config.direction_name(),
            config.engine_name()
        ),
    );
    report.add(
        "protocol.version",
        Status::Pass,
        format!(
            "protocol v{}; both nodes must use the same version (strict, no mixed mode)",
            config.protocol_version()
        ),
    );

    let inputs = config.doctor_inputs();
    match (inputs.key, inputs.key_credential) {
        (Some(key), _) => check_key_permissions(&mut report, key),
        (None, true) => report
            .not_checked
            .push("private key custody (systemd credential, not inspectable here)".into()),
        (None, false) => {}
    }
    if inputs.uses_certificates {
        for (id, file) in [
            ("tls.ca", inputs.ca),
            ("tls.crl", inputs.crl),
            ("tls.cert", inputs.cert),
        ] {
            check_file_exists(&mut report, id, file);
        }
        match crate::tls::certificate_seconds_remaining(inputs.cert) {
            Ok(s) => report.add(
                "cert.expiry",
                expiry_status(s, CERT_WARNING_SECONDS),
                if s <= 0 {
                    "node certificate has expired".to_owned()
                } else {
                    format!("node certificate valid for {} more days", s / 86400)
                },
            ),
            Err(e) => report.add("cert.expiry", Status::Unknown, format!("{e:#}")),
        }
        match inputs.key {
            Some(key) => check_key_matches_certificate(&mut report, inputs.cert, key),
            None => report
                .not_checked
                .push("certificate/private-key match (no key file named in the config)".into()),
        }
        match crate::tls::crl_seconds_remaining(inputs.crl) {
            Ok(s) => report.add(
                "crl.expiry",
                expiry_status(s, CRL_WARNING_SECONDS),
                if s <= 0 {
                    "revocation list has expired; TLS fails closed".to_owned()
                } else {
                    format!("revocation list valid for {} more hours", s / 3600)
                },
            ),
            Err(e) => report.add("crl.expiry", Status::Unknown, format!("{e:#}")),
        }
    }
    if !inputs.remotes.is_empty() {
        report.add(
            "links",
            Status::Pass,
            format!("{} link(s), in priority order", inputs.remotes.len()),
        );
        if network {
            for remote in &inputs.remotes {
                let id = format!("reach.{remote}");
                match remote.parse::<SocketAddr>() {
                    Ok(addr) => match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
                        Ok(_) => {
                            report.add(&id, Status::Pass, "TCP connect succeeded (no data sent)")
                        }
                        Err(e) => report.add(
                            &id,
                            Status::Fail,
                            format!("TCP connect failed: {}", e.kind()),
                        ),
                    },
                    Err(_) => report.add(&id, Status::Fail, "not an IP:port address"),
                }
            }
        } else {
            report
                .not_checked
                .push("network reachability (add --network)".into());
        }
    }
    report
        .not_checked
        .push("integrity evidence (needs the live agent)".into());
    report
        .not_checked
        .push("link health, RTT and loss (needs the live agent)".into());
    report
        .not_checked
        .push("agent control socket security (checked by the agent)".into());
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("baft-doctor-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn exit_code_never_reads_unknown_as_healthy() {
        let mut r = Report::default();
        r.add("a", Status::Pass, "");
        r.add("b", Status::Warning, "");
        assert_eq!(r.exit_code(), 0, "warnings alone do not fail");
        r.add("c", Status::Unknown, "");
        assert_eq!(r.exit_code(), 2);
        r.add("d", Status::Fail, "");
        assert_eq!(r.exit_code(), 1, "fail wins over unknown");
    }

    #[test]
    fn expiry_thresholds() {
        assert_eq!(expiry_status(-5, 100), Status::Fail);
        assert_eq!(expiry_status(0, 100), Status::Fail);
        assert_eq!(expiry_status(50, 100), Status::Warning);
        assert_eq!(expiry_status(500, 100), Status::Pass);
    }

    #[test]
    fn key_permissions_pass_fail_missing() {
        let dir = temp("key");
        let key = dir.join("k");
        std::fs::write(&key, b"x").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut r = Report::default();
        check_key_permissions(&mut r, &key);
        assert_eq!(r.checks[0].status, Status::Pass);
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o640)).unwrap();
        let mut r = Report::default();
        check_key_permissions(&mut r, &key);
        assert_eq!(r.checks[0].status, Status::Fail);
        let mut r = Report::default();
        check_key_permissions(&mut r, &dir.join("absent"));
        assert_eq!(r.checks[0].status, Status::Fail);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A real self-signed pair on disk, written the way enrollment writes them.
    fn write_pair(dir: &std::path::Path, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let key = rcgen::KeyPair::generate().unwrap();
        let params = rcgen::CertificateParams::new(vec![format!("{name}.test")]).unwrap();
        let cert = params.self_signed(&key).unwrap();
        let cert_path = dir.join(format!("{name}.crt"));
        let key_path = dir.join(format!("{name}.key"));
        std::fs::write(&cert_path, cert.pem()).unwrap();
        std::fs::write(&key_path, key.serialize_pem()).unwrap();
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        (cert_path, key_path)
    }

    fn keymatch(report: &Report) -> Option<&Check> {
        report.checks.iter().find(|c| c.id == "cert.keymatch")
    }

    #[test]
    fn a_matching_pair_passes() {
        let dir = temp("match");
        let (cert, key) = write_pair(&dir, "node");
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert, &key);
        let check = keymatch(&r).expect("a keymatch result");
        assert_eq!(check.status, Status::Pass, "{}", check.detail);
        assert_eq!(r.exit_code(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_key_from_another_certificate_fails_because_every_handshake_would_fail() {
        let dir = temp("mismatch");
        let (cert_a, _) = write_pair(&dir, "a");
        let (_, key_b) = write_pair(&dir, "b");
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert_a, &key_b);
        let check = keymatch(&r).expect("a keymatch result");
        assert_eq!(check.status, Status::Fail, "{}", check.detail);
        assert!(check.detail.contains("does not match"), "{}", check.detail);
        assert_eq!(r.exit_code(), 1, "a mismatch must fail the run");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unreadable_side_is_unknown_not_pass_and_not_fail() {
        let dir = temp("unreadable");
        let (cert, key) = write_pair(&dir, "node");
        let garbage = dir.join("garbage.key");
        std::fs::write(&garbage, b"not a key").unwrap();
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert, &garbage);
        let check = keymatch(&r).expect("a keymatch result");
        assert_eq!(check.status, Status::Unknown, "{}", check.detail);
        assert_eq!(
            r.exit_code(),
            2,
            "inconclusive is never healthy and never a failure"
        );

        let empty = dir.join("empty.crt");
        std::fs::write(&empty, b"").unwrap();
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &empty, &key);
        assert_eq!(
            keymatch(&r).expect("a keymatch result").status,
            Status::Unknown
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_file_is_left_to_the_checks_that_already_name_it() {
        let dir = temp("missing");
        let (cert, key) = write_pair(&dir, "node");
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert, &dir.join("absent.key"));
        assert!(
            keymatch(&r).is_none(),
            "no duplicate failure for a missing key"
        );
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &dir.join("absent.crt"), &key);
        assert!(
            keymatch(&r).is_none(),
            "no duplicate failure for a missing cert"
        );
        // A config that names no key file at all is reported as not checked, never as a pass.
        let run_report = run(&dir.join("absent.json"), false);
        assert_eq!(run_report.checks[0].id, "config.parse");
        assert_eq!(run_report.exit_code(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_run_reports_the_pair_and_a_swapped_key_fails_the_run() {
        let dir = temp("runpair");
        let (cert, key) = write_pair(&dir, "node");
        let (_, other) = write_pair(&dir, "other");
        let empty_crl = dir.join("empty.crl");
        std::fs::write(&empty_crl, b"").unwrap();
        let cfg = dir.join("config.json");
        let write_config = |key: &std::path::Path| {
            let config = serde_json::json!({
                "mode": "forward", "listen": "127.0.0.1:18082",
                "remote": "203.0.113.10:9443", "server_name": "tunnel.example.test",
                "local_id": "node-iran", "peer_id": "node-abroad",
                "tunnel_id": "demo-tunnel", "direction": "direct",
                "peer_fingerprint": "a".repeat(64),
                "ca": cert, "cert": cert, "key": key, "crl": empty_crl,
            });
            std::fs::write(&cfg, serde_json::to_vec(&config).unwrap()).unwrap();
        };

        write_config(&key);
        let r = run(&cfg, false);
        let check = keymatch(&r).expect("the run must check the pair");
        assert_eq!(check.status, Status::Pass, "{}", check.detail);

        write_config(&other);
        let r = run(&cfg, false);
        let check = keymatch(&r).expect("the run must check the pair");
        assert_eq!(check.status, Status::Fail, "{}", check.detail);
        assert_eq!(r.exit_code(), 1, "a swapped key must fail `doctor`");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bad_config_fails_fast_and_lists_nothing_as_passed() {
        let dir = temp("cfg");
        let missing = run(&dir.join("nope.json"), false);
        assert_eq!(missing.exit_code(), 1);
        assert_eq!(missing.checks.len(), 1);
        let bad = dir.join("bad.json");
        std::fs::write(&bad, br#"{"mode":"forward","surprise":1}"#).unwrap();
        let r = run(&bad, false);
        assert_eq!(r.exit_code(), 1);
        assert_eq!(r.checks[0].id, "config.parse");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn json_and_human_output_agree_and_expose_not_checked() {
        let mut r = Report::default();
        r.add("x", Status::Warning, "careful");
        r.not_checked.push("integrity".into());
        let j = r.to_json();
        assert_eq!(j["exit_code"], 0);
        assert_eq!(j["checks"][0]["status"], "WARNING");
        assert_eq!(j["not_checked"][0], "integrity");
        let h = r.human();
        assert!(h.contains("WARNING") && h.contains("not checked") && h.contains("exit code 0"));
    }
}
