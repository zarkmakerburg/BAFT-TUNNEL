//! Proposed host-v2 engine observations. No route, store access or installation authority.

use crate::host_wire::{digest, identifier, object_only};
use serde::de::value::StringDeserializer;
use serde::{Deserialize, Deserializer};

const MAX_BODY_BYTES: usize = 4096;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    LinuxAmd64,
    LinuxArm64,
    Other,
    Unknown,
}

#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "snake_case")]
pub enum Builtin {
    Bundled,
    Unknown,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "snake_case")]
pub enum BaftState {
    InstalledVerified,
    Absent,
    Incompatible,
    UnsupportedPlatform,
    VerificationFailed,
    Unknown,
}

// Serde also accepts object representations of unit variants. The wire uses strings only.
fn string_enum<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(StringDeserializer::new(String::deserialize(deserializer)?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaftInstallation {
    #[serde(deserialize_with = "string_enum")]
    pub state: BaftState,
    // Both members are mandatory even when explicitly null.
    #[serde(deserialize_with = "Option::deserialize")]
    pub version: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub artifact_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Engines {
    #[serde(rename = "tcp-tls", deserialize_with = "string_enum")]
    pub tcp_tls: Builtin,
    #[serde(rename = "noise-tcp", deserialize_with = "string_enum")]
    pub noise_tcp: Builtin,
    #[serde(deserialize_with = "object_only")]
    pub baft: BaftInstallation,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostEngineInventory {
    contract_version: u32,
    pub host_id: String,
    pub observed_unix: i64,
    #[serde(deserialize_with = "string_enum")]
    pub platform: Platform,
    #[serde(deserialize_with = "object_only")]
    pub engines: Engines,
}

fn version_label(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-' | b'_'))
}

impl BaftInstallation {
    fn consistent_with(&self, platform: &Platform) -> bool {
        let supported = *platform == Platform::LinuxAmd64;
        if self.state == BaftState::InstalledVerified {
            return supported
                && self.version.as_deref().is_some_and(version_label)
                && self.artifact_sha256.as_deref().is_some_and(digest);
        }
        if self.version.is_some() || self.artifact_sha256.is_some() {
            return false;
        }
        match self.state {
            BaftState::Unknown => true,
            BaftState::UnsupportedPlatform => {
                matches!(platform, Platform::LinuxArm64 | Platform::Other)
            }
            _ => supported,
        }
    }
}

/// A malformed, unavailable or misdirected report is never evidence of absence.
pub fn decode_engine_inventory(
    status: u16,
    body: &str,
    expected_host_id: &str,
) -> Option<HostEngineInventory> {
    if status != 200 || body.len() > MAX_BODY_BYTES || !identifier(expected_host_id) {
        return None;
    }
    let mut parser = serde_json::Deserializer::from_str(body);
    let report: HostEngineInventory = object_only(&mut parser).ok()?;
    parser.end().ok()?;
    (report.contract_version == 2
        && report.host_id == expected_host_id
        && report.observed_unix >= 0
        && report.engines.baft.consistent_with(&report.platform))
    .then_some(report)
}

#[cfg(test)]
mod tests {
    use super::decode_engine_inventory;
    use serde::Deserialize;
    use serde_json::{Value, json};
    use std::collections::HashSet;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Corpus {
        contract_version: u32,
        availability: String,
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Case {
        id: String,
        http_status: u16,
        expected_host_id: String,
        body: String,
        expected: Value,
    }

    fn fixtures() -> Vec<Case> {
        let corpus: Corpus = serde_json::from_str(include_str!(
            "../contracts/host-v2/engine-inventory-cases.json"
        ))
        .unwrap();
        assert_eq!(corpus.contract_version, 2);
        assert_eq!(corpus.availability, "proposed");
        assert_eq!(corpus.cases.len(), 80);
        corpus.cases
    }

    #[test]
    fn shared_inventory_preserves_host_installation_and_pin() {
        let mut ids = HashSet::new();
        for case in fixtures() {
            assert!(ids.insert(case.id.clone()));
            let actual =
                decode_engine_inventory(case.http_status, &case.body, &case.expected_host_id)
                    .map(|report| {
                        let engines = report.engines;
                        json!({
                            "host_id": report.host_id,
                            "observed_unix": report.observed_unix,
                            "platform": report.platform,
                            "tcp_tls": engines.tcp_tls,
                            "noise_tcp": engines.noise_tcp,
                            "baft": engines.baft.state,
                            "version": engines.baft.version,
                            "artifact_sha256": engines.baft.artifact_sha256,
                        })
                    })
                    .unwrap_or(Value::Null);
            assert_eq!(actual, case.expected, "{}", case.id);
        }
    }

    #[test]
    fn valid_inventory_at_byte_limit_only() {
        let case = fixtures()
            .into_iter()
            .find(|case| case.id == "bundled-with-absent-baft")
            .unwrap();
        let body = format!("{:<4096}", case.body);
        assert!(decode_engine_inventory(200, &body, &case.expected_host_id).is_some());
        assert!(decode_engine_inventory(200, &(body + " "), &case.expected_host_id).is_none());
    }
}
