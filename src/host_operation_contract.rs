//! Proposed host-v2 operation primitives. No ledger or execution authority.

use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Accepted,
    Running,
    Succeeded,
    Failed,
    Aborted,
    Interrupted,
    Partial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    InProgress,
    Terminal,
    ReconciliationRequired,
}

impl Disposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::Terminal => "terminal",
            Self::ReconciliationRequired => "reconciliation_required",
        }
    }
}

impl OperationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Aborted => "aborted",
            Self::Interrupted => "interrupted",
            Self::Partial => "partial",
        }
    }

    pub fn parse(wire: &str) -> Option<Self> {
        Some(match wire {
            "accepted" => Self::Accepted,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "aborted" => Self::Aborted,
            "interrupted" => Self::Interrupted,
            "partial" => Self::Partial,
            _ => return None,
        })
    }

    pub fn disposition(self) -> Disposition {
        match self {
            Self::Accepted | Self::Running => Disposition::InProgress,
            Self::Succeeded | Self::Failed | Self::Aborted => Disposition::Terminal,
            Self::Interrupted | Self::Partial => Disposition::ReconciliationRequired,
        }
    }
}

pub fn valid_idempotency_key(key: &str) -> bool {
    (8..=64).contains(&key.len())
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Proposed wire binding; callers must independently validate all fields before comparison.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OperationBinding {
    pub(super) host_id: String,
    pub(super) idempotency_key: String,
    pub(super) target_instance: String,
    pub(super) command: String,
    pub(super) body_sha256: String,
    pub(super) expected_revision: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingComparison {
    SameRequest,
    Conflict,
    DifferentKey,
    DifferentHost,
}

impl BindingComparison {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameRequest => "same_request",
            Self::Conflict => "conflict",
            Self::DifferentKey => "different_key",
            Self::DifferentHost => "different_host",
        }
    }
}

/// Pure comparison of validated bindings, never permission to execute or replay.
pub fn compare_binding(
    existing: &OperationBinding,
    incoming: &OperationBinding,
) -> BindingComparison {
    if existing.host_id != incoming.host_id {
        BindingComparison::DifferentHost
    } else if existing.idempotency_key != incoming.idempotency_key {
        BindingComparison::DifferentKey
    } else if existing == incoming {
        BindingComparison::SameRequest
    } else {
        BindingComparison::Conflict
    }
}

#[cfg(test)]
mod tests {
    use super::{OperationBinding, OperationState, compare_binding, valid_idempotency_key};
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Corpus {
        contract_version: u32,
        availability: String,
        state_cases: Vec<StateCase>,
        key_cases: Vec<KeyCase>,
        binding_cases: Vec<BindingCase>,
    }

    #[derive(Deserialize)]
    struct StateCase {
        wire: String,
        expected: String,
    }

    #[derive(Deserialize)]
    struct KeyCase {
        id: String,
        key: String,
        valid: bool,
    }

    #[derive(Deserialize)]
    struct BindingCase {
        id: String,
        existing: OperationBinding,
        incoming: OperationBinding,
        expected: String,
    }

    fn corpus() -> Corpus {
        let corpus: Corpus =
            serde_json::from_str(include_str!("../contracts/host-v2/operation-cases.json"))
                .expect("shared operation fixture must parse");
        assert_eq!(corpus.contract_version, 2);
        assert_eq!(corpus.availability, "proposed");
        corpus
    }

    #[test]
    fn operation_states_distinguish_reconciliation_from_terminal_outcomes() {
        let corpus = corpus();
        assert_eq!(corpus.state_cases.len(), 12);
        for case in corpus.state_cases {
            let actual = OperationState::parse(&case.wire)
                .map(|state| state.disposition().as_str())
                .unwrap_or("invalid");
            assert_eq!(actual, case.expected, "state {:?}", case.wire);
        }
    }

    #[test]
    fn idempotency_key_grammar_is_bounded() {
        let corpus = corpus();
        assert_eq!(corpus.key_cases.len(), 10);
        for case in corpus.key_cases {
            assert_eq!(valid_idempotency_key(&case.key), case.valid, "{}", case.id);
        }
    }

    #[test]
    fn immutable_binding_conflicts_do_not_replay_as_success() {
        let corpus = corpus();
        assert_eq!(corpus.binding_cases.len(), 7);
        for case in corpus.binding_cases {
            assert_eq!(
                compare_binding(&case.existing, &case.incoming).as_str(),
                case.expected,
                "{}",
                case.id
            );
        }
    }
}
