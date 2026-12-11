//! Proposed host-v2 HTTP error decoder. No routes are registered by this module.

use serde::Deserialize;

const MAX_BODY_BYTES: usize = 4096;
const MAX_WIRE_INTEGER: u32 = i32::MAX as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostErrorCode {
    MalformedBody,
    UnsupportedVersion,
    Unauthenticated,
    Forbidden,
    UnsupportedRoute,
    Conflict,
    InvalidFields,
    RateLimited,
}

impl HostErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MalformedBody => "malformed_body",
            Self::UnsupportedVersion => "unsupported_version",
            Self::Unauthenticated => "unauthenticated",
            Self::Forbidden => "forbidden",
            Self::UnsupportedRoute => "unsupported_route",
            Self::Conflict => "conflict",
            Self::InvalidFields => "invalid_fields",
            Self::RateLimited => "rate_limited",
        }
    }

    fn from_wire(status: u16, code: &str) -> Option<Self> {
        Some(match (status, code) {
            (400, "malformed_body") => Self::MalformedBody,
            (400, "unsupported_version") => Self::UnsupportedVersion,
            (401, "unauthenticated") => Self::Unauthenticated,
            (403, "forbidden") => Self::Forbidden,
            (404, "unsupported_route") => Self::UnsupportedRoute,
            (409, "conflict") => Self::Conflict,
            (422, "invalid_fields") => Self::InvalidFields,
            (429, "rate_limited") => Self::RateLimited,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostApiError {
    pub code: HostErrorCode,
    pub retry_after_seconds: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostDecodeError {
    Malformed,
    UnsupportedContractVersion,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireError {
    contract_version: u32,
    code: String,
    // Missing is allowed, but a present null is not an integer.
    #[serde(default, deserialize_with = "present_retry")]
    retry_after_seconds: Option<u32>,
}

fn present_retry<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    u32::deserialize(deserializer).map(Some)
}

/// Decode an error only. This function never infers success or compatibility from HTTP status.
pub fn decode_host_error(status: u16, body: &str) -> Result<HostApiError, HostDecodeError> {
    // Serde's struct visitor also accepts sequences; the published wire shape is an object.
    if body.len() > MAX_BODY_BYTES
        || !body
            .trim_start_matches([' ', '\t', '\r', '\n'])
            .starts_with('{')
    {
        return Err(HostDecodeError::Malformed);
    }
    let wire: WireError = serde_json::from_str(body).map_err(|_| HostDecodeError::Malformed)?;
    if wire.contract_version > MAX_WIRE_INTEGER
        || wire
            .retry_after_seconds
            .is_some_and(|retry| retry == 0 || retry > MAX_WIRE_INTEGER)
    {
        return Err(HostDecodeError::Malformed);
    }
    if wire.contract_version != 2 {
        return Err(HostDecodeError::UnsupportedContractVersion);
    }
    let code = HostErrorCode::from_wire(status, &wire.code).ok_or(HostDecodeError::Malformed)?;
    if (code == HostErrorCode::RateLimited) != wire.retry_after_seconds.is_some() {
        return Err(HostDecodeError::Malformed);
    }
    Ok(HostApiError {
        code,
        retry_after_seconds: wire.retry_after_seconds,
    })
}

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
        assert_eq!(retry, case.expected_retry_after_seconds, "case {}", case.id);
    }

    #[test]
    fn rejects_unknown_fields_and_unsupported_version() {
        let corpus = corpus();
        for id in [
            "unknown_field",
            "unknown_contract_version",
            "duplicate_version",
        ] {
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
