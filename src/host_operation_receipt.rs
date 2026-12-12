//! Proposed host-v2 per-host receipt decoder. No live route or execution authority.

use crate::host_operation_contract::{
    Disposition, OperationBinding, OperationState, valid_idempotency_key,
};
use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};
use std::collections::HashSet;
use std::fmt;
use std::hash::Hash;
use std::marker::PhantomData;

const MAX_BODY_BYTES: usize = 8192;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptExpectation {
    pub operation_id: Option<String>,
    pub workflow_id: String,
    pub binding: OperationBinding,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStage {
    Accepted,
    Preflight,
    StageResources,
    Apply,
    Verify,
    RecordOutcome,
    Reconcile,
}

impl ReceiptStage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Preflight => "preflight",
            Self::StageResources => "stage_resources",
            Self::Apply => "apply",
            Self::Verify => "verify",
            Self::RecordOutcome => "record_outcome",
            Self::Reconcile => "reconcile",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    PreflightChecked,
    ResourceObserved,
    RollbackObserved,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryAction {
    Refresh,
    Inspect,
    Resume,
    Abort,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Staged,
    Configured,
}

impl ResourceKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Configured => "configured",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceReceipt {
    target_instance: String,
    kind: ResourceKind,
    observed_revision: String,
    resource_sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostOperationReceipt {
    contract_version: u32,
    pub operation_id: String,
    pub workflow_id: String,
    #[serde(deserialize_with = "object_only")]
    pub binding: OperationBinding,
    pub state: OperationState,
    pub stage: ReceiptStage,
    pub accepted_unix: i64,
    pub updated_unix: i64,
    pub evidence: Vec<Evidence>,
    pub recovery_actions: Vec<RecoveryAction>,
    #[serde(deserialize_with = "required_resource")]
    pub resource_receipt: Option<ResourceReceipt>,
}

impl HostOperationReceipt {
    pub fn state_wire(&self) -> &'static str {
        self.state.as_str()
    }

    pub fn stage_wire(&self) -> &'static str {
        self.stage.as_str()
    }

    pub fn resource_kind(&self) -> Option<&'static str> {
        self.resource_receipt
            .as_ref()
            .map(|value| value.kind.as_str())
    }
}

/// A derived struct also accepts sequences. Require an actual JSON object at each
/// object boundary, preserving duplicate keys for the derived field visitor.
fn object_only<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct ObjectVisitor<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
        type Value = T;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a JSON object")
        }

        fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(MapAccessDeserializer::new(map))
        }
    }

    deserializer.deserialize_map(ObjectVisitor(PhantomData))
}

// No serde default: the member must be present, although its value can be null.
fn required_resource<'de, D>(deserializer: D) -> Result<Option<ResourceReceipt>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(transparent)]
    struct Object(#[serde(deserialize_with = "object_only")] ResourceReceipt);

    Option::<Object>::deserialize(deserializer).map(|value| value.map(|object| object.0))
}

fn identifier(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn distinct<T: Eq + Hash>(values: &[T]) -> bool {
    let mut seen = HashSet::new();
    values.iter().all(|value| seen.insert(value))
}

/// Accept only a receipt matching trusted local context, never a permission grant.
pub fn decode_receipt(
    status: u16,
    mode: &str,
    body: &str,
    expectation: &ReceiptExpectation,
) -> Option<HostOperationReceipt> {
    if body.len() > MAX_BODY_BYTES {
        return None;
    }
    let mut parser = serde_json::Deserializer::from_str(body);
    let receipt: HostOperationReceipt = object_only(&mut parser).ok()?;
    parser.end().ok()?;

    let binding = &receipt.binding;
    if receipt.contract_version != 2
        || !identifier(&receipt.operation_id)
        || !identifier(&receipt.workflow_id)
        || receipt.workflow_id != expectation.workflow_id
        || binding != &expectation.binding
        || expectation
            .operation_id
            .as_ref()
            .is_some_and(|id| id != &receipt.operation_id)
        || !identifier(&binding.host_id)
        || !identifier(&binding.target_instance)
        || !identifier(&binding.expected_revision)
        || !valid_idempotency_key(&binding.idempotency_key)
        || !digest(&binding.body_sha256)
        || receipt.accepted_unix < 0
        || receipt.updated_unix < receipt.accepted_unix
        || !distinct(&receipt.evidence)
        || !distinct(&receipt.recovery_actions)
    {
        return None;
    }
    let expected_kind = match binding.command.as_str() {
        "tunnel.prepare" => ResourceKind::Staged,
        "tunnel.commit" => ResourceKind::Configured,
        _ => return None,
    };
    match (mode, status) {
        ("read", 200) if expectation.operation_id.is_some() => {}
        ("mutation", 202) if receipt.state.disposition() == Disposition::InProgress => {}
        ("mutation", 200) if receipt.state.disposition() == Disposition::Terminal => {}
        _ => return None,
    }

    if let Some(resource) = &receipt.resource_receipt {
        if resource.target_instance != binding.target_instance
            || !identifier(&resource.observed_revision)
            || !digest(&resource.resource_sha256)
        {
            return None;
        }
    }
    if receipt.state == OperationState::Succeeded
        && !receipt
            .resource_receipt
            .as_ref()
            .is_some_and(|resource| resource.kind == expected_kind)
    {
        return None;
    }
    Some(receipt)
}

#[cfg(test)]
mod tests {
    use super::{ReceiptExpectation, decode_receipt};
    use serde::Deserialize;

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
        mode: String,
        expectation: ReceiptExpectation,
        body: String,
        expected: Option<Projection>,
    }

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    #[serde(deny_unknown_fields)]
    struct Projection {
        operation_id: String,
        state: String,
        stage: String,
        accepted_unix: i64,
        updated_unix: i64,
        resource_kind: Option<String>,
    }

    #[test]
    fn shared_receipt_corpus_preserves_identity_and_outcome() {
        let corpus: Corpus =
            serde_json::from_str(include_str!("../contracts/host-v2/receipt-cases.json"))
                .expect("shared receipt fixture must parse");
        assert_eq!(corpus.contract_version, 2);
        assert_eq!(corpus.availability, "proposed");
        assert_eq!(corpus.cases.len(), 95);
        for case in corpus.cases {
            let actual =
                decode_receipt(case.http_status, &case.mode, &case.body, &case.expectation).map(
                    |receipt| Projection {
                        state: receipt.state_wire().to_owned(),
                        stage: receipt.stage_wire().to_owned(),
                        resource_kind: receipt.resource_kind().map(str::to_owned),
                        operation_id: receipt.operation_id,
                        accepted_unix: receipt.accepted_unix,
                        updated_unix: receipt.updated_unix,
                    },
                );
            assert_eq!(actual, case.expected, "{}", case.id);
        }
    }
}
