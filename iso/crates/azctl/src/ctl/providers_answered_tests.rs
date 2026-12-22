//! A provider's answer is sorted once, by its status (REVIEW28 X-AR3-NA4; ARCH28 RF13): the retry
//! rule, the "credentials refused" error and the adapters' probes read the same table.

use azlin_proto::outcome::Failure;

use super::*;

/// The table: 401 and 403 refuse the caller, 408, 425 and 429 are "not now", a 5xx may have been
/// done, the rest of the 4xx judged the request.
#[test]
fn x_ar3_na4_a_provider_answer_is_sorted_by_its_status_once() {
    for (code, want) in [
        (401, Failure::Denied),
        (403, Failure::Denied),
        (408, Failure::Busy),
        (425, Failure::Busy),
        (429, Failure::Busy),
        (500, Failure::NoAnswer),
        (502, Failure::NoAnswer),
        (503, Failure::NoAnswer),
        (599, Failure::NoAnswer),
        (400, Failure::Rejected),
        (404, Failure::Rejected),
        (409, Failure::Rejected),
        (422, Failure::Rejected),
    ] {
        assert_eq!(Answered(code).failure(), want, "{code}");
    }
}

/// The retry rule reads the table: a call that may pass (no answer, busy, a 5xx) is tried again if
/// it is idempotent, and nothing else is; a POST (an order may have been done) never.
#[test]
fn x_ar3_na4_the_retry_rule_follows_the_table() {
    for method in ["GET", "PUT", "DELETE", "HEAD"] {
        assert!(retryable(method, None), "{method}: no answer");
        for code in [408, 425, 429, 500, 503] {
            assert!(retryable(method, Some(code)), "{method} {code}");
        }
        for code in [400, 401, 403, 404, 409, 422] {
            assert!(!retryable(method, Some(code)), "{method} {code}");
        }
    }
    for code in [None, Some(429), Some(503)] {
        assert!(!retryable("POST", code), "a POST is never tried again");
    }
}
