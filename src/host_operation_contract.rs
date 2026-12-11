//! Test-first contract for operation states and immutable request binding.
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
        let corpus: Corpus = serde_json::from_str(include_str!(
            "../contracts/host-v2/operation-cases.json"
        ))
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
