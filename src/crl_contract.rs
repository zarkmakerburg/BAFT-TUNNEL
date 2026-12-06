//! The published CRL-failure operator contract.
//!
//! `contracts/crl_failure_surface.json` is the single source for the id, the severity a CRL state
//! gets, the text the warning carries and the remedy an operator is told to run. It is compiled in
//! here and only the members the agent emits are parsed, so changing a value means changing the
//! contract rather than restating it in Rust. `docs/CRL_FAILURE_OPERATOR_CONTRACT.md` and the tests
//! are checked against the same file, and `scripts/panel-qa/crl-refused.js` reads it to hold the
//! panel's severity mapping to it.
//!
//! The parse cannot fail in a green tree: the file is embedded at build time and
//! `the_contract_parses_and_is_complete` validates it, so a broken contract fails the build's tests
//! rather than a running agent.

use std::collections::BTreeMap;
use std::sync::OnceLock;

const SOURCE: &str = include_str!("../contracts/crl_failure_surface.json");

#[derive(Debug, serde::Deserialize)]
struct Contract {
    warning: WarningContract,
    remedies: Vec<Remedy>,
}

#[derive(Debug, serde::Deserialize)]
struct WarningContract {
    id: String,
    severity_by_state: BTreeMap<String, String>,
    text_by_state: BTreeMap<String, String>,
}

#[derive(Debug, serde::Deserialize)]
struct Remedy {
    when_reason_contains: Option<String>,
    text: String,
}

fn contract() -> &'static Contract {
    static CONTRACT: OnceLock<Contract> = OnceLock::new();
    CONTRACT.get_or_init(|| {
        serde_json::from_str(SOURCE)
            .expect("contracts/crl_failure_surface.json is a valid contract")
    })
}

/// The warning id the contract fixes for the CRL entry.
pub fn warning_id() -> &'static str {
    contract().warning.id.as_str()
}

/// The severity the contract assigns to a CRL state. `None` means the state raises no warning (`ok`)
/// or is not a published state, in which case nothing is invented.
pub fn severity_for_state(state: &str) -> Option<&'static str> {
    contract()
        .warning
        .severity_by_state
        .get(state)
        .map(String::as_str)
}

/// The warning text the contract fixes for a state, with the loader's reason substituted for
/// `{reason}` where the template has the placeholder. A placeholder without a reason yields the
/// sentence before it, because an empty cause is not worth a dangling colon.
pub fn text_for_state(state: &str, reason: Option<&str>) -> Option<String> {
    let template = contract().warning.text_by_state.get(state)?;
    Some(match (template.contains("{reason}"), reason) {
        (true, Some(reason)) => template.replace("{reason}", reason),
        (true, None) => template
            .split(": {reason}")
            .next()
            .unwrap_or(template)
            .to_string(),
        (false, _) => template.clone(),
    })
}

/// The remedy the contract publishes for this cause: the first entry whose `when_reason_contains`
/// appears in the reason, else the catch-all entry.
pub fn remedy_for(reason: Option<&str>) -> &'static str {
    let contract = contract();
    let matched = reason.and_then(|reason| {
        contract.remedies.iter().find(|remedy| {
            remedy
                .when_reason_contains
                .as_deref()
                .is_some_and(|needle| reason.contains(needle))
        })
    });
    matched
        .or_else(|| {
            contract
                .remedies
                .iter()
                .find(|remedy| remedy.when_reason_contains.is_none())
        })
        .map(|remedy| remedy.text.as_str())
        .unwrap_or("")
}

/// The whole published document, for the checks that hold the descriptive members (`version`,
/// `emitted_by`, `panel`, …) to the code. Production parses only what it emits, so those members
/// cannot become dead weight there.
#[cfg(test)]
fn document() -> serde_json::Value {
    serde_json::from_str(SOURCE).expect("contracts/crl_failure_surface.json is valid JSON")
}

#[cfg(test)]
fn states() -> Vec<String> {
    document()["crl_state_values"]
        .as_array()
        .expect("crl_state_values is an array")
        .iter()
        .map(|state| state.as_str().expect("a state is a string").to_string())
        .collect()
}

#[cfg(test)]
fn severity_is_published(severity: &str) -> bool {
    document()["warning"]["severity_values"]
        .as_array()
        .expect("severity_values is an array")
        .iter()
        .any(|value| value.as_str() == Some(severity))
}

#[cfg(test)]
fn state_is_published(state: &str) -> bool {
    states().iter().any(|value| value == state)
}

/// The panel's visual severity for an agent severity, as the contract fixes it.
#[cfg(test)]
pub(crate) fn panel_visual(severity: &str) -> Option<String> {
    document()["panel"]["severity_map"][severity]
        .as_str()
        .map(str::to_string)
}

/// The remedies as published, in order (text only); used to reject a next action the contract does
/// not list.
#[cfg(test)]
fn published_remedies() -> Vec<String> {
    document()["remedies"]
        .as_array()
        .expect("remedies is an array")
        .iter()
        .map(|remedy| {
            remedy["text"]
                .as_str()
                .expect("a remedy has text")
                .to_string()
        })
        .collect()
}

/// Check a `/v1/security` body against the published contract. Every failure names what drifted and
/// what the contract allows, so a broken emitter is diagnosable from the test alone.
#[cfg(test)]
pub fn validate_security(security: &serde_json::Value) -> Result<(), String> {
    let state = security["crl_state"]
        .as_str()
        .ok_or_else(|| format!("crl_state is not a string: {security}"))?;
    if !state_is_published(state) {
        return Err(format!(
            "crl_state {state:?} is not one of the published states {:?}",
            states()
        ));
    }
    let error = &security["crl_error"];
    let next = &security["crl_next"];
    if state == "unknown" {
        let reason = error
            .as_str()
            .ok_or_else(|| format!("a refused CRL must publish crl_error: {security}"))?;
        if reason.trim().is_empty() {
            return Err("crl_error must not be empty".into());
        }
        if reason.lines().count() != 1 {
            return Err(format!(
                "crl_error must be a single line, got {} lines",
                reason.lines().count()
            ));
        }
        let next = next
            .as_str()
            .ok_or_else(|| format!("a refused CRL must publish crl_next: {security}"))?;
        if !published_remedies().iter().any(|text| text == next) {
            return Err(format!(
                "crl_next {next:?} is not a published remedy {:?}",
                published_remedies()
            ));
        }
        if next != remedy_for(Some(reason)) {
            return Err("crl_next is not the remedy the contract selects for this cause".into());
        }
    } else if !error.is_null() || !next.is_null() {
        return Err(format!(
            "crl_error/crl_next must be null when the CRL loads, state is {state:?}: {security}"
        ));
    }
    Ok(())
}

/// Check one `/v1/status` warning against the published contract, including the severity set and the
/// remedy list. A severity or a next action the contract does not publish is an error, not a variant.
#[cfg(test)]
pub fn validate_warning(warning: &serde_json::Value) -> Result<(), String> {
    if warning["id"].as_str() != Some(warning_id()) {
        return Err(format!(
            "warning id {:?} is not the published id {:?}",
            warning["id"],
            warning_id()
        ));
    }
    let state = warning["state"]
        .as_str()
        .ok_or_else(|| format!("warning state is not a string: {warning}"))?;
    let severity = warning["severity"]
        .as_str()
        .ok_or_else(|| format!("warning severity is not a string: {warning}"))?;
    if !severity_is_published(severity) {
        return Err(format!(
            "severity {severity:?} is not one of the published severities {:?}",
            document()["warning"]["severity_values"]
        ));
    }
    let published =
        severity_for_state(state).ok_or_else(|| format!("state {state:?} has no severity"))?;
    if severity != published {
        return Err(format!(
            "state {state:?} must be {published:?}, got {severity:?}"
        ));
    }
    let next = warning["next"]
        .as_str()
        .ok_or_else(|| format!("warning next is not a string: {warning}"))?;
    if !published_remedies().iter().any(|text| text == next) {
        return Err(format!("next {next:?} is not a published remedy"));
    }
    let text = warning["text"]
        .as_str()
        .ok_or_else(|| format!("warning text is not a string: {warning}"))?;
    if text.lines().count() != 1 {
        return Err(format!(
            "warning text must be a single line, got {} lines",
            text.lines().count()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contract_parses_and_is_complete() {
        let contract = contract();
        let doc = document();
        assert_eq!(doc["version"], 1);
        assert_eq!(doc["status"], "published");
        assert_eq!(doc["title"], "CRL failure operator surface");
        assert!(doc["documented_in"].as_str().unwrap().contains("docs/"));
        assert!(!contract.warning.id.is_empty());
        assert_eq!(contract.warning.id, "crl");
        assert!(!doc["warning"]["emitted_by"].as_array().unwrap().is_empty());
        assert!(!doc["warning"]["position"].as_str().unwrap().is_empty());
        assert!(
            doc["panel"]["invariant"]
                .as_str()
                .unwrap()
                .contains("verbatim"),
            "the panel invariant must be stated in the contract"
        );
        for field in [
            &doc["security_fields"]["crl_error"],
            &doc["security_fields"]["crl_next"],
        ] {
            assert!(
                !field["emitted_by"].as_array().unwrap().is_empty(),
                "a field must name where it is emitted"
            );
            assert!(!field["shape"].as_str().unwrap().is_empty());
            assert!(!field["operator_action"].as_str().unwrap().is_empty());
            assert!(!field["null_when"].as_str().unwrap().is_empty());
            assert!(!field["non_null_when"].as_array().unwrap().is_empty());
            assert!(field["type"].as_str().unwrap().contains("string"));
        }
        // Every non-ok state has exactly one severity and one text, and the published severity set is
        // exactly the set those states use — no value that never occurs, none that occurs unlisted.
        let non_ok: Vec<String> = states().into_iter().filter(|state| state != "ok").collect();
        assert!(!non_ok.is_empty());
        for state in &non_ok {
            assert!(
                contract.warning.severity_by_state.contains_key(state),
                "state {state:?} has no published severity"
            );
            assert!(
                contract.warning.text_by_state.contains_key(state),
                "state {state:?} has no published text"
            );
        }
        assert_eq!(contract.warning.severity_by_state.len(), non_ok.len());
        assert_eq!(contract.warning.text_by_state.len(), non_ok.len());
        let used: std::collections::BTreeSet<&String> =
            contract.warning.severity_by_state.values().collect();
        let published: std::collections::BTreeSet<String> =
            document()["warning"]["severity_values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap().to_string())
                .collect();
        assert_eq!(
            used,
            published.iter().collect::<std::collections::BTreeSet<_>>(),
            "severity_values must list exactly the severities states use"
        );
        // The panel maps every agent severity onto one of its own visuals, and claims no severity the
        // agent never emits.
        let panel_only: Vec<String> = doc["panel"]["panel_only_severities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_string())
            .collect();
        let severity_map = doc["panel"]["severity_map"].as_object().unwrap();
        assert_eq!(severity_map.len(), published.len());
        for severity in &published {
            let visual = severity_map
                .get(severity)
                .and_then(|visual| visual.as_str())
                .unwrap_or_else(|| panic!("severity {severity:?} has no panel mapping"));
            assert!(
                panel_only.iter().any(|own| own == visual),
                "panel visual {visual:?} is not one of the panel's own severities"
            );
            assert!(doc["panel"]["severity_labels"][visual].is_string());
        }
        // Exactly one catch-all remedy, and it is the last entry: a cause-specific remedy must win.
        assert_eq!(
            contract
                .remedies
                .iter()
                .filter(|remedy| remedy.when_reason_contains.is_none())
                .count(),
            1
        );
        assert!(
            contract
                .remedies
                .last()
                .is_some_and(|remedy| remedy.when_reason_contains.is_none())
        );
        for remedy in &contract.remedies {
            assert!(!remedy.text.is_empty());
        }
    }

    #[test]
    fn the_published_document_quotes_the_contract() {
        let contract = contract();
        let markdown = include_str!("../docs/CRL_FAILURE_OPERATOR_CONTRACT.md");
        assert!(
            markdown.contains("contracts/crl_failure_surface.json"),
            "the document must name the machine-readable contract"
        );
        for name in ["crl_error", "crl_next"] {
            assert!(markdown.contains(name), "the document must describe {name}");
        }
        for severity in document()["warning"]["severity_values"].as_array().unwrap() {
            assert!(
                markdown.contains(&format!("`{}`", severity.as_str().unwrap())),
                "the document must list severity {severity}"
            );
        }
        for remedy in &contract.remedies {
            assert!(
                markdown.contains(&remedy.text),
                "the document must quote the published remedy {}",
                remedy.text
            );
        }
        for (severity, visual) in document()["panel"]["severity_map"].as_object().unwrap() {
            assert!(
                markdown.contains(&format!("`{severity}` → `{}`", visual.as_str().unwrap())),
                "the document must state the panel mapping {severity}"
            );
        }
    }

    #[test]
    fn a_severity_or_remedy_the_contract_does_not_publish_is_rejected() {
        assert!(severity_is_published("error"));
        assert!(severity_is_published("warning"));
        assert!(!severity_is_published("fatal"));
        assert!(!severity_is_published("warn"));
        assert!(state_is_published("unknown"));
        assert!(!state_is_published("missing"));
        assert_eq!(panel_visual("error").as_deref(), Some("bad"));
        assert_eq!(panel_visual("warning").as_deref(), Some("warn"));
        assert_eq!(panel_visual("fatal"), None);

        let duplicate = "certificate revocation list file ca.crl has two CRLs from the same issuer";
        assert_eq!(
            remedy_for(Some(duplicate)),
            contract().remedies[0].text,
            "the duplicate-issuer cause must get its own remedy, not the renewal"
        );
        assert_eq!(
            remedy_for(Some("unexpected end of file")),
            contract().remedies[1].text
        );
        assert_eq!(remedy_for(None), contract().remedies[1].text);

        let mut warning = serde_json::json!({
            "id": "crl", "state": "unknown", "severity": "error", "seconds_remaining": null,
            "text": text_for_state("unknown", Some(duplicate)).unwrap(),
            "next": remedy_for(Some(duplicate)),
        });
        assert_eq!(validate_warning(&warning), Ok(()));
        warning["severity"] = serde_json::json!("fatal");
        assert!(
            validate_warning(&warning).is_err(),
            "an unpublished severity must be rejected"
        );
        let mut warning = serde_json::json!({
            "id": "crl", "state": "unknown", "severity": "error",
            "text": text_for_state("unknown", Some(duplicate)).unwrap(),
            "next": "restart the tunnel service",
        });
        assert!(
            validate_warning(&warning).is_err(),
            "a next action the contract does not publish must be rejected"
        );
        warning["next"] = serde_json::json!(remedy_for(Some(duplicate)));
        warning["state"] = serde_json::json!("renew_soon");
        assert!(
            validate_warning(&warning).is_err(),
            "renew_soon must not carry the refused severity"
        );
        let mut security = serde_json::json!({
            "crl_state": "unknown", "crl_error": duplicate, "crl_next": remedy_for(Some(duplicate)),
        });
        assert_eq!(validate_security(&security), Ok(()));
        security["crl_next"] = serde_json::json!("restart the tunnel service");
        assert!(
            validate_security(&security).is_err(),
            "an unpublished remedy must be rejected"
        );
        security["crl_next"] = serde_json::json!(remedy_for(Some(duplicate)));
        security["crl_error"] = serde_json::json!("line one\nline two");
        assert!(
            validate_security(&security).is_err(),
            "crl_error must be a single line"
        );
    }

    /// The panels do not restate this contract: `scripts/panel-contract/generate.mjs` writes the
    /// classic panel's module and the React panel's module from it, and both read what it wrote. A
    /// contract edit nobody regenerated therefore fails here as well as in the `panel-ui` job's
    /// `--check`, so a stale generated module cannot reach `main` through the Rust suite alone.
    #[test]
    fn the_panel_modules_are_generated_from_the_contract() {
        let classic = include_str!("../panel/crl-contract.js");
        let react = include_str!("../panel-react/src/crl-contract.generated.mjs");
        for (name, module) in [
            ("panel/crl-contract.js", classic),
            ("panel-react/src/crl-contract.generated.mjs", react),
        ] {
            assert!(
                module.contains("GENERATED FILE")
                    && module.contains("scripts/panel-contract/generate.mjs"),
                "{name} is not marked as generated by scripts/panel-contract/generate.mjs"
            );
            for (severity, visual) in document()["panel"]["severity_map"].as_object().unwrap() {
                assert!(
                    module.contains(&format!("{severity}: \"{}\"", visual.as_str().unwrap())),
                    "{name} does not carry the published mapping {severity} -> {visual}"
                );
            }
            for (visual, key) in document()["panel"]["severity_labels"].as_object().unwrap() {
                assert!(
                    module.contains(&format!("{visual}: \"{}\"", key.as_str().unwrap())),
                    "{name} does not carry the published label for {visual}"
                );
            }
            for severity in document()["warning"]["severity_values"].as_array().unwrap() {
                assert!(
                    module.contains(&format!("\"{}\"", severity.as_str().unwrap())),
                    "{name} does not list the published severity {severity}"
                );
            }
        }
    }
}
