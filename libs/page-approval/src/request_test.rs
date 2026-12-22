use azul_crypto::rng::OsRng;

use super::*;
use crate::fixtures::{owner, HOST, NOW};

fn request() -> Request {
    Request { id: [1; 16], to: "ab".repeat(16), host: HOST.to_string(), version: 4, build: [2; 32], file: [3; 32], size: 900, statements: Some(([4; 32], 12)), name: "Sam Sender".to_string(), note: "Please".to_string(), issued: NOW, until: NOW + 60 }
}

#[test]
fn a_request_reads_back_with_the_id_of_its_signer() {
    let owner = owner();
    for request in [request(), Request { statements: None, note: String::new(), ..request() }] {
        let opened = Request::open(&request.sign(&owner, &mut OsRng).unwrap()).unwrap();
        assert_eq!((opened.request, opened.publisher), (request, owner.publisher()));
    }
}

#[test]
fn what_a_reader_refuses_is_not_signed() {
    let owner = owner();
    for bad in [
        Request { host: "../etc".to_string(), ..request() },
        Request { version: 0, ..request() },
        Request { size: 0, ..request() },
        Request { until: NOW, ..request() },
        Request { until: NOW + MAX_SECONDS + 1, ..request() },
        Request { name: "a\u{202e}b".to_string(), ..request() },
        Request { note: "x ".repeat(MAX_NOTE), ..request() },
        Request { statements: Some(([4; 32], MAX_STATEMENTS_BYTES + 1)), ..request() },
    ] {
        assert_eq!(bad.sign(&owner, &mut OsRng).unwrap_err().code, "malformed", "{bad:?}");
    }
}

#[test]
fn only_the_sender_takes_a_request_back() {
    let sender = owner();
    let text = withdrawal(&[1; 16], &sender, &mut OsRng).unwrap();
    assert!(is_withdrawn(&text, &[1; 16], &sender.publisher()));
    assert!(!is_withdrawn(&text, &[2; 16], &sender.publisher()));
    assert!(!is_withdrawn(&text, &[1; 16], &owner().publisher()));
    assert!(!is_withdrawn("", &[1; 16], &sender.publisher()));
}
