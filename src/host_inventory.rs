//! Proposed host-v2 inventory for a previously authenticated host. No live route.

use crate::apply::valid_instance;
use crate::host_engine_inventory::{Engines, Platform, version_label};
use crate::host_wire::{digest, identifier, object_only, string_enum};
use serde::{Deserialize, Deserializer};
use std::collections::HashSet;
use std::net::SocketAddr;

// A compact page of 32 configured instances with long IDs can exceed 32 KiB.
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_INSTANCES: usize = 32;

// Proposed route IDs in #766. Discovery of a capability grants no authorization.
const CAPABILITIES: &[&str] = &[
    "host_inventory",
    "engine_install",
    "tunnel_prepare",
    "tunnel_pair",
    "tunnel_commit",
    "tunnel_manage",
    "diagnostics_read",
    "diagnostics_run",
    "operation_detail",
    "operation_list",
    "workflow_list",
    "workflow_detail",
    "workflow_prepare",
    "workflow_manage",
    "metadata_update",
    "import_prepare",
    "import_commit",
];

/// Caller-owned snapshots captured at dispatch and at response consumption.
/// A new connection or credential scope must advance the generation.
#[derive(PartialEq, Eq)]
pub struct HostInventoryContext<'a> {
    pub profile_id: &'a str,
    pub host_id: &'a str,
    pub generation: i64,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub struct HostInventory {
    contract_version: u32,
    pub host_id: String,
    pub observed_unix: i64,
    #[serde(deserialize_with = "string_enum")]
    pub platform: Platform,
    #[serde(deserialize_with = "object_only")]
    pub engines: Engines,
    pub agent_version: String,
    #[serde(deserialize_with = "object_only")]
    pub metadata: Metadata,
    pub capabilities: Vec<String>,
    pub total: u32,
    #[serde(deserialize_with = "instance_list")]
    pub instances: Vec<HostInstance>,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub revision: String,
    pub display_name: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub country_override: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "snake_case")]
pub enum InstanceState {
    Setup,
    Configured,
    Unknown,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub struct HostInstance {
    pub instance: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub agent_listen: Option<String>,
    #[serde(deserialize_with = "string_enum")]
    pub state: InstanceState,
    #[serde(deserialize_with = "required_config")]
    pub config: Option<InstanceConfig>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub last_verified_unix: Option<i64>,
}

// The default struct deserializer also accepts positional arrays. Constrain
// each object while the parser can still see repeated (including escaped) keys.
fn instance_list<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<HostInstance>, D::Error> {
    #[derive(Deserialize)]
    #[serde(transparent)]
    struct Row(#[serde(deserialize_with = "object_only")] HostInstance);
    Vec::<Row>::deserialize(input).map(|rows| rows.into_iter().map(|row| row.0).collect())
}

fn required_config<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<Option<InstanceConfig>, D::Error> {
    #[derive(Deserialize)]
    #[serde(transparent)]
    struct Config(#[serde(deserialize_with = "object_only")] InstanceConfig);
    Option::<Config>::deserialize(input).map(|value| value.map(|c| c.0))
}

#[derive(Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "kebab-case")]
pub enum InventoryEngine {
    TcpTls,
    NoiseTcp,
    Baft,
}

#[derive(Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Direct,
    Reverse,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Entry,
    Service,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub struct InstanceConfig {
    pub revision: String,
    pub config_sha256: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub observed_sha256: Option<String>,
    pub tunnel_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub peer_host_id: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub peer_instance: Option<String>,
    #[serde(deserialize_with = "string_enum")]
    pub engine: InventoryEngine,
    #[serde(deserialize_with = "string_enum")]
    pub direction: Direction,
    #[serde(deserialize_with = "string_enum")]
    pub role: Role,
    pub user_port: u16,
    pub transport_port: u16,
    pub service_port: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Drift {
    Match,
    Changed,
    Unknown,
}

impl InstanceConfig {
    pub fn drift(&self) -> Drift {
        match &self.observed_sha256 {
            None => Drift::Unknown,
            Some(hash) if hash == &self.config_sha256 => Drift::Match,
            Some(_) => Drift::Changed,
        }
    }

    fn valid_for(&self, host_id: &str) -> bool {
        let peer_valid = match (&self.peer_host_id, &self.peer_instance) {
            (None, None) => true,
            (Some(peer), Some(instance)) => {
                peer != host_id && identifier(peer) && valid_instance(instance)
            }
            _ => false,
        };
        peer_valid
            && identifier(&self.tunnel_id)
            && identifier(&self.revision)
            && digest(&self.config_sha256)
            && self.observed_sha256.as_deref().is_none_or(digest)
            && (self.direction == Direction::Direct || self.engine == InventoryEngine::TcpTls)
            && self.user_port >= 1024
            && self.transport_port >= 1024
            && self.service_port > 0
    }
}

fn loopback_endpoint(value: &str) -> bool {
    value.parse::<SocketAddr>().is_ok_and(|addr| {
        addr.ip().is_loopback()
            && addr.port() != 0
            && !value.contains('%')
            && value == addr.to_string()
    })
}

impl Metadata {
    fn valid(&self) -> bool {
        identifier(&self.revision)
            && self.display_name.len() <= 128
            // Preserve joiners in Persian names without counting them as a name on their own.
            && self.display_name.chars().any(|c| {
                !c.is_whitespace()
                    && !matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')
            })
            && !self.display_name.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            && self
                .country_override
                .as_ref()
                .is_none_or(|cc| cc.len() == 2 && cc.bytes().all(|b| b.is_ascii_uppercase()))
    }
}

impl HostInventory {
    pub fn truncated(&self) -> bool {
        self.total as usize > self.instances.len()
    }

    fn valid_capabilities(&self) -> bool {
        let mut seen = HashSet::new();
        self.capabilities
            .iter()
            .all(|name| CAPABILITIES.contains(&name.as_str()) && seen.insert(name.as_str()))
            && seen.contains("host_inventory")
    }

    fn valid_instances(&self) -> bool {
        if self.total > i32::MAX as u32
            || self.instances.len() != (self.total as usize).min(MAX_INSTANCES)
        {
            return false;
        }
        let mut names = HashSet::new();
        let mut endpoints = HashSet::new();
        self.instances.iter().all(|row| {
            valid_instance(&row.instance)
                && names.insert(&row.instance)
                && row
                    .agent_listen
                    .as_deref()
                    .is_none_or(|s| loopback_endpoint(s) && endpoints.insert(s))
                && match row.state {
                    InstanceState::Configured => {
                        row.config
                            .as_ref()
                            .is_some_and(|cfg| cfg.valid_for(&self.host_id))
                            && row
                                .last_verified_unix
                                .is_none_or(|at| (0..=self.observed_unix).contains(&at))
                    }
                    InstanceState::Setup | InstanceState::Unknown => {
                        row.config.is_none() && row.last_verified_unix.is_none()
                    }
                }
        })
    }
}

/// A missing or malformed response must never be treated as an empty host.
pub fn decode_inventory(
    status: u16,
    body: &str,
    request: &HostInventoryContext<'_>,
    current: &HostInventoryContext<'_>,
) -> Option<HostInventory> {
    if request != current
        || request.profile_id.is_empty()
        || request.generation < 0
        || !identifier(request.host_id)
        || status != 200
        || body.len() > MAX_BODY_BYTES
    {
        return None;
    }
    let mut parser = serde_json::Deserializer::from_str(body);
    let report: HostInventory = object_only(&mut parser).ok()?;
    parser.end().ok()?;
    (report.contract_version == 2
        && report.host_id == request.host_id
        && report.observed_unix >= 0
        && report.engines.baft.consistent_with(&report.platform)
        && version_label(&report.agent_version)
        && report.metadata.valid()
        && report.valid_capabilities()
        && report.valid_instances())
    .then_some(report)
}

#[cfg(test)]
mod tests {
    use super::{Drift, HostInventory, HostInventoryContext, decode_inventory};
    use serde::Deserialize;
    use serde_json::{Value, json};
    use std::collections::HashSet;

    const REQUEST: HostInventoryContext<'static> = HostInventoryContext {
        profile_id: "profile-1",
        host_id: "node:a1",
        generation: 7,
    };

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
        accepted: bool,
    }

    fn fixtures() -> Vec<Case> {
        let corpus: Corpus = serde_json::from_str(include_str!(
            "../contracts/host-v2/host-inventory-cases.json"
        ))
        .unwrap();
        assert_eq!(corpus.contract_version, 2);
        assert_eq!(corpus.availability, "proposed");
        assert_eq!(corpus.cases.len(), 100);
        corpus.cases
    }

    fn body(id: &str) -> String {
        fixtures().into_iter().find(|c| c.id == id).unwrap().body
    }

    fn read(text: &str) -> Option<HostInventory> {
        decode_inventory(200, text, &REQUEST, &REQUEST)
    }

    #[test]
    fn shared_inventory_corpus_preserves_every_accepted_field() {
        let mut ids = HashSet::new();
        for case in fixtures() {
            assert!(ids.insert(case.id.clone()));
            let context = HostInventoryContext {
                host_id: &case.expected_host_id,
                ..REQUEST
            };
            let report = decode_inventory(case.http_status, &case.body, &context, &context);
            assert_eq!(report.is_some(), case.accepted, "{}", case.id);
            if let Some(report) = report {
                let wire: Value = serde_json::from_str(&case.body).unwrap();
                assert_eq!(serde_json::to_value(report).unwrap(), wire, "{}", case.id);
            }
        }
    }

    #[test]
    fn recorded_revision_is_not_evidence_of_a_matching_live_digest() {
        let report = read(&body("mixed")).unwrap();
        let outcomes: Vec<_> = report
            .instances
            .iter()
            .map(|row| row.config.as_ref().map(|cfg| cfg.drift()))
            .collect();
        assert_eq!(
            outcomes,
            [
                Some(Drift::Match),
                Some(Drift::Changed),
                Some(Drift::Unknown),
                None,
                None
            ]
        );
    }

    #[test]
    fn delayed_reply_cannot_cross_profile_reconnect_or_host_replacement() {
        let text = body("mixed");
        assert!(read(&text).is_some());
        for current in [
            HostInventoryContext {
                profile_id: "profile-2",
                ..REQUEST
            },
            HostInventoryContext {
                host_id: "node:b2",
                ..REQUEST
            },
            HostInventoryContext {
                generation: 8,
                ..REQUEST
            },
        ] {
            assert!(decode_inventory(200, &text, &REQUEST, &current).is_none());
        }
    }

    #[test]
    fn matching_contexts_still_require_valid_identity_and_generation() {
        let text = body("empty");
        for invalid in [
            HostInventoryContext {
                profile_id: "",
                ..REQUEST
            },
            HostInventoryContext {
                host_id: "bad/id",
                ..REQUEST
            },
            HostInventoryContext {
                generation: -1,
                ..REQUEST
            },
        ] {
            let wire = text.replace(REQUEST.host_id, invalid.host_id);
            assert!(decode_inventory(200, &wire, &invalid, &invalid).is_none());
        }
    }

    #[test]
    fn inventory_truncation_cannot_hide_missing_visible_rows() {
        let mut report: Value = serde_json::from_str(&body("empty")).unwrap();
        let rows: Vec<_> = (0..33)
            .map(|i| {
                json!({
                    "instance": format!("s{i}"), "agent_listen": null,
                    "state": "unknown", "config": null, "last_verified_unix": null
                })
            })
            .collect();
        for (total, count, expected) in [
            (32, 32, Some(false)),
            (33, 32, Some(true)),
            (33, 33, None),
            (33, 31, None),
        ] {
            report["total"] = json!(total);
            report["instances"] = json!(&rows[..count]);
            assert_eq!(
                read(&report.to_string()).map(|value| value.truncated()),
                expected
            );
        }
    }

    #[test]
    fn a_full_page_with_long_identifiers_fits() {
        let mut report: Value = serde_json::from_str(&body("long-identifiers")).unwrap();
        let row = &report["instances"][0];
        let rows: Vec<_> = (10..42)
            .map(|i| {
                let mut item = row.clone();
                item["instance"] = json!(format!("{}{i}", "a".repeat(61)));
                item["agent_listen"] = json!(format!("127.255.255.255:100{i}"));
                item["config"]["tunnel_id"] = json!(format!("{}{i}", "t".repeat(126)));
                item
            })
            .collect();
        report["total"] = json!(32);
        report["instances"] = json!(rows);
        assert_eq!(read(&report.to_string()).unwrap().instances.len(), 32);
    }

    #[test]
    fn limit_counts_utf8_bytes_not_characters() {
        let mut text = body("empty").replace("Server 1", "سرور");
        text.push_str(&" ".repeat(65536 - text.len()));
        assert!(read(&text).is_some());
        text.push(' ');
        assert!(read(&text).is_none());
    }
}
