//! Test-first conformance gate for the proposed host-v2 error envelope.
#[cfg(test)]
mod tests {
    use super::{HostDecodeError, decode_host_error};
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Corpus {
        contract_version: u32,
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    struct Case {
        id: String,
        http_status: u16,
        body: String,
        expected: String,
        expected_retry_after_seconds: Option<u32>,
    }

    fn corpus() -> Corpus {
        let corpus: Corpus =
            serde_json::from_str(include_str!("../contracts/host-v2/http-error-cases.json"))
                .expect("shared host-v2 fixture must parse");
        assert_eq!(corpus.contract_version, 2);
        assert!(!corpus.cases.is_empty());
        corpus
    }

    fn check(case: &Case) {
        let (outcome, retry) = match decode_host_error(case.http_status, &case.body) {
            Ok(error) => (error.code.as_str(), error.retry_after_seconds),
            Err(HostDecodeError::Malformed) => ("malformed", None),
            Err(HostDecodeError::UnsupportedContractVersion) => {
                ("unsupported_contract_version", None)
            }
        };
        assert_eq!(outcome, case.expected, "case {}", case.id);
        assert_eq!(
            retry, case.expected_retry_after_seconds,
            "case {}",
            case.id
        );
    }

    #[test]
    fn rejects_unknown_fields_and_unsupported_version() {
        let corpus = corpus();
        for id in ["unknown_field", "unknown_contract_version", "duplicate_version"] {
            let case = corpus.cases.iter().find(|case| case.id == id).expect(id);
            check(case);
        }
    }

    #[test]
    fn shared_http_error_corpus_matches() {
        let corpus = corpus();
        let mut ids = std::collections::BTreeSet::new();
        for case in &corpus.cases {
            assert!(ids.insert(&case.id), "duplicate case {}", case.id);
            check(case);
        }
    }
}
