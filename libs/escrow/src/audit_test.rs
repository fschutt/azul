//! The audit record: the text, the signature set, the log entry form and the memory log.

use super::*;
use crate::testkit::{audit_keys, TestRng};
use azul_crypto::registry::{SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::sig::sig_keygen;
use azul_crypto::CryptoError;

fn lines() -> Vec<(&'static str, String)> {
    vec![("ticket", "T-1234 lost phone".to_owned()), ("generation", "1".to_owned())]
}

fn signed() -> (AuditRecord, VerifyKeys) {
    let (verify_keys, signing) = audit_keys(SUITE_STRONG_1024);
    let record = AuditRecord::sign(&Policy::strongest(), &signing, record_text(&lines()), &mut TestRng::new(1)).unwrap();
    (record, verify_keys)
}

#[test]
fn hex_is_lowercase_with_two_digits_for_each_byte() {
    assert_eq!(hex(&[]), "");
    assert_eq!(hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
}

#[test]
fn the_text_is_a_header_line_and_one_name_value_line_for_each_fact() {
    assert_eq!(record_text(&lines()), "azlin-escrow audit v1\nticket: T-1234 lost phone\ngeneration: 1\n");
    assert_eq!(record_text(&[]), "azlin-escrow audit v1\n");
}

#[test]
fn a_record_verifies_with_the_signers_keys_and_with_no_others() {
    let policy = Policy::strongest();
    let (record, signer) = signed();
    assert_eq!(record.signature.suite, SUITE_STRONG_1024);
    record.verify(&policy, &signer, SUITE_STRONG_1024).unwrap();
    let (stranger, _) = sig_keygen(SUITE_STRONG_1024, &mut TestRng::new(2)).unwrap();
    assert_eq!(record.verify(&policy, &stranger, SUITE_STRONG_1024), Err(EscrowError::AuditSignature));
}

#[test]
fn a_changed_text_or_another_suite_does_not_verify() {
    let policy = Policy::strongest();
    let (record, signer) = signed();
    let mut changed = record.clone();
    changed.text.push_str("extra: 1\n");
    assert_eq!(changed.verify(&policy, &signer, SUITE_STRONG_1024), Err(EscrowError::AuditSignature));
    let mut other_ticket = record.clone();
    other_ticket.text = other_ticket.text.replace("T-1234", "T-1235");
    assert_eq!(other_ticket.verify(&policy, &signer, SUITE_STRONG_1024), Err(EscrowError::AuditSignature));
    assert_eq!(record.verify(&policy, &signer, SUITE_ROOT_1024), Err(EscrowError::AuditSignature));
}

#[test]
fn a_record_has_a_log_entry_form_and_the_form_is_checked() {
    let policy = Policy::strongest();
    let limits = Limits::default();
    let (record, signer) = signed();
    let bytes = record.to_bytes();
    let back = AuditRecord::from_bytes(&bytes, &limits).unwrap();
    assert_eq!(back, record);
    back.verify(&policy, &signer, SUITE_STRONG_1024).unwrap();
    for cut in [0, 1, 3, 4, 5, bytes.len() / 2, bytes.len() - 1] {
        assert!(AuditRecord::from_bytes(&bytes[..cut], &limits).is_err(), "cut at {cut}");
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(AuditRecord::from_bytes(&trailing, &limits).is_err());
}

#[test]
fn a_log_entry_with_a_wrong_length_or_a_wrong_text_is_refused() {
    let limits = Limits::default();
    let (record, _) = signed();
    let mut huge = record.to_bytes();
    huge[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    let error = AuditRecord::from_bytes(&huge, &limits).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::TooLarge { what: "escrow-audit-text", len: usize::try_from(u32::MAX).unwrap(), max: MAX_AUDIT_TEXT }));
    let mut not_utf8 = Vec::new();
    not_utf8.extend_from_slice(&2u32.to_be_bytes());
    not_utf8.extend_from_slice(&[0xff, 0xfe]);
    not_utf8.extend_from_slice(&record.signature.to_bytes());
    assert_eq!(AuditRecord::from_bytes(&not_utf8, &limits), Err(EscrowError::Malformed("escrow-audit-text")));
}

#[test]
fn a_text_over_the_cap_is_refused_before_it_is_signed() {
    let (_, signing) = audit_keys(SUITE_STRONG_1024);
    let text = "x".repeat(MAX_AUDIT_TEXT + 1);
    let error = AuditRecord::sign(&Policy::strongest(), &signing, text, &mut TestRng::new(3)).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::TooLarge { what: "escrow-audit-text", len: MAX_AUDIT_TEXT + 1, max: MAX_AUDIT_TEXT }));
}

#[test]
fn the_memory_log_keeps_the_records_in_order() {
    let (first, _) = signed();
    let mut second = first.clone();
    second.text.push_str("second: 1\n");
    let mut sink = MemorySink::new();
    assert!(sink.records().is_empty());
    sink.append(&first).unwrap();
    sink.append(&second).unwrap();
    assert_eq!(sink.records(), [first, second].as_slice());
}
