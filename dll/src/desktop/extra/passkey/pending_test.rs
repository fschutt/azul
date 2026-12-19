//! The wait a timeout gives, the first outcome winning the slot, and the results a request
//! resumes with.

use super::*;
use crate::unified::passkey::{OptionPasskeyAssertion, OptionPasskeyRegistration};

#[test]
fn a_timeout_of_zero_waits_the_default_and_a_long_one_is_capped() {
    assert_eq!(wait_of(0), DEFAULT_TIMEOUT);
    assert_eq!(wait_of(1_500), Duration::from_millis(1_500));
    assert_eq!(wait_of(u32::MAX), MAX_TIMEOUT);
}

#[test]
fn the_first_outcome_wins_the_slot() {
    let slot: Slot = Arc::default();
    assert_eq!(take(&slot), None);
    fill(&slot, Outcome::Ended(PasskeyStatus::NotAllowed, String::from("first")));
    fill(&slot, Outcome::Ended(PasskeyStatus::Unknown, String::from("second")));
    assert_eq!(take(&slot), Some(Outcome::Ended(PasskeyStatus::NotAllowed, String::from("first"))));
    assert_eq!(take(&slot), None);
}

#[test]
fn an_ended_create_resumes_with_a_registration_and_a_get_with_an_assertion() {
    let created = result_of(Kind::Create, Outcome::timed_out());
    let OptionPasskeyRegistration::Some(registration) = PasskeyRegistration::downcast(created) else {
        panic!("a create resumes with a PasskeyRegistration");
    };
    assert_eq!(registration.status, PasskeyStatus::NotAllowed);
    assert_eq!(registration.message.as_str(), "the passkey request timed out");

    let raw = RawAssertion { signature: vec![9; 4], ..RawAssertion::default() };
    let got = result_of(Kind::Get, Outcome::Assertion(raw));
    let OptionPasskeyAssertion::Some(assertion) = PasskeyAssertion::downcast(got) else {
        panic!("a get resumes with a PasskeyAssertion");
    };
    assert_eq!(assertion.status, PasskeyStatus::Ok);
    assert_eq!(assertion.signature.as_slice(), &[9; 4]);
}

#[test]
fn a_cancelled_request_resumes_with_abort() {
    let cancelled = (on_cancel(Kind::Get))();
    let OptionPasskeyAssertion::Some(assertion) = PasskeyAssertion::downcast(cancelled) else {
        panic!("a cancelled get resumes with a PasskeyAssertion");
    };
    assert_eq!(assertion.status, PasskeyStatus::Abort);
}
