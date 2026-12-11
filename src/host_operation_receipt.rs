//! Test-first proposed per-host operation receipt contract. No live route.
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
        assert_eq!(corpus.cases.len(), 59);
        for case in corpus.cases {
            let actual = decode_receipt(
                case.http_status,
                &case.mode,
                &case.body,
                &case.expectation,
            )
            .map(|receipt| Projection {
                state: receipt.state_wire().to_owned(),
                stage: receipt.stage_wire().to_owned(),
                resource_kind: receipt.resource_kind().map(str::to_owned),
                operation_id: receipt.operation_id,
                accepted_unix: receipt.accepted_unix,
                updated_unix: receipt.updated_unix,
            });
            assert_eq!(actual, case.expected, "{}", case.id);
        }
    }
}
