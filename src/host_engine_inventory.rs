//! Host-v2 engine inventory and read-only local observations.

use crate::host_wire::{digest, identifier, object_only, string_enum};
use serde::Deserialize;

const MAX_BODY_BYTES: usize = 4096;

#[derive(Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    LinuxAmd64,
    LinuxArm64,
    Other,
    Unknown,
}

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Builtin {
    Bundled,
    Unknown,
}

#[derive(Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BaftState {
    InstalledVerified,
    Absent,
    Incompatible,
    UnsupportedPlatform,
    VerificationFailed,
    Unknown,
}

#[derive(Debug, Deserialize, serde::Serialize)]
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

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Engines {
    #[serde(rename = "tcp-tls", deserialize_with = "string_enum")]
    pub tcp_tls: Builtin,
    #[serde(rename = "noise-tcp", deserialize_with = "string_enum")]
    pub noise_tcp: Builtin,
    #[serde(deserialize_with = "object_only")]
    pub baft: BaftInstallation,
}

#[derive(Debug, Deserialize, serde::Serialize)]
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

pub(crate) fn version_label(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-' | b'_'))
}

impl BaftInstallation {
    pub(crate) fn consistent_with(&self, platform: &Platform) -> bool {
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

pub(crate) fn observe_baft(
    store: &std::path::Path,
    platform: &Platform,
    pin: &crate::runtime_host::EngineRuntime,
) -> BaftInstallation {
    use BaftState::*;
    let unavailable = |state| BaftInstallation {
        state,
        version: None,
        artifact_sha256: None,
    };
    if *platform == Platform::Unknown {
        return unavailable(Unknown);
    }
    if *platform != Platform::LinuxAmd64 {
        return unavailable(UnsupportedPlatform);
    }
    let current = store.join("baft/current");
    let target = match std::fs::read_link(&current) {
        Ok(target) => target,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return unavailable(Absent);
        }
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            return unavailable(VerificationFailed);
        }
        Err(_) => return unavailable(Unknown),
    };
    let Some(sha) = target.to_str().and_then(|s| s.strip_prefix("releases/")) else {
        return unavailable(VerificationFailed);
    };
    if !digest(sha) {
        return unavailable(VerificationFailed);
    }
    let Ok(binary) = crate::engine_store::verify_current(store, "baft") else {
        return unavailable(VerificationFailed);
    };
    let expected = store.join("baft").join(&target).join("engine");
    if binary != expected || std::fs::read_link(current).ok().as_ref() != Some(&target) {
        return unavailable(Unknown);
    }
    if !sha.eq_ignore_ascii_case(&pin.artifact_sha256) {
        return unavailable(Incompatible);
    }
    BaftInstallation {
        state: InstalledVerified,
        version: Some(pin.version.clone()),
        artifact_sha256: Some(sha.to_owned()),
    }
}

pub fn local_report(store: &std::path::Path, host_id: &str) -> anyhow::Result<String> {
    use anyhow::Context;
    use std::time::{SystemTime, UNIX_EPOCH};

    anyhow::ensure!(identifier(host_id), "invalid host id");
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Platform::LinuxAmd64,
        ("linux", "aarch64") => Platform::LinuxArm64,
        _ => Platform::Other,
    };
    let manifest = crate::runtime_host::Manifest::parse(crate::baft_engine::PINNED_MANIFEST)?;
    let pin = manifest.engine("baft").context("missing BAFT pin")?;
    let baft = observe_baft(store, &platform, pin);
    let report = HostEngineInventory {
        contract_version: 2,
        host_id: host_id.to_owned(),
        observed_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_secs()
            .try_into()?,
        platform,
        engines: Engines {
            tcp_tls: Builtin::Bundled,
            noise_tcp: Builtin::Bundled,
            baft,
        },
    };
    let body = serde_json::to_string(&report)?;
    anyhow::ensure!(
        decode_engine_inventory(200, &body, host_id).is_some(),
        "invalid local inventory"
    );
    Ok(body)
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
