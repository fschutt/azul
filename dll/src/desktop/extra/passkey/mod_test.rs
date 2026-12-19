//! What `Passkey::register` and `Passkey::prf` resume with: the mock store's answer when it is
//! armed, `NotAvailable` from a platform that is not wired, `Failed` for a malformed request;
//! always through the request queue, never inside the call.
//!
//! The tests hand the store's verdict in (`register_with` / `prf_with`) instead of arming the
//! process-wide store, which the other tests of this binary share.

use azul_core::{callbacks::Update, refany::RefAny, task::RequestId};
use azul_layout::{
    callbacks::{CallbackInfo, ResumeCallback},
    request::{
        self,
        mock::{Answer, MockPasskey},
    },
};

use super::*;

extern "C" fn noop(_: RefAny, _: CallbackInfo, _: RefAny) -> Update {
    Update::DoNothing
}

fn prf_bytes() -> [u8; 32] {
    core::array::from_fn(|i| (i as u8).wrapping_mul(7))
}

/// The result of the completed request `id`, taken off the process-wide queue. The queue is
/// shared with the other tests of this binary: their completions are put back.
fn take_result(id: RequestId) -> RefAny {
    let mut ours = None;
    for completed in request::take_completed() {
        if completed.request_id == id && ours.is_none() {
            ours = Some(completed.result);
        } else {
            let _ = request::complete_erased(completed.data, completed.callback, completed.result);
        }
    }
    ours.expect("the request completed (queued, not run inside the call)")
}

fn mocked(prf: Option<[u8; 32]>, credential_id: &[u8]) -> Answer<Option<MockPasskey>> {
    Answer::Mocked(Some(MockPasskey {
        prf,
        credential_id: credential_id.to_vec(),
    }))
}

#[test]
fn a_mocked_prf_completes_one_request_whose_result_is_the_output() {
    let cb = ResumeCallback::create(noop);
    let id = prf_with(
        || mocked(Some(prf_bytes()), b"cred-1"),
        "azlin.io",
        &[],
        RefAny::new(()),
        cb,
    );
    let result = PasskeyPrf::downcast(take_result(id))
        .into_option()
        .expect("a PasskeyPrf");
    assert_eq!(result.status, PasskeyStatus::Ok);
    assert_eq!(result.credential_id.as_slice(), b"cred-1");
    let output = result.output.into_option().expect("an output");
    assert_eq!(output.as_slice(), prf_bytes().as_slice());
    assert!(result.signature_der.as_slice().is_empty());
    assert!(result.client_data_json.as_slice().is_empty());
}

#[test]
fn a_mocked_registration_says_whether_the_authenticator_has_prf() {
    let id = register_with(
        || mocked(None, b"cred-2"),
        "azlin.io",
        RefAny::new(()),
        ResumeCallback::create(noop),
    );
    let result = PasskeyRegistration::downcast(take_result(id))
        .into_option()
        .expect("a PasskeyRegistration");
    assert_eq!(result.status, PasskeyStatus::Ok);
    assert!(!result.prf_supported);
    assert_eq!(result.credential_id.as_slice(), b"cred-2");
    assert!(result.public_key_spki.as_slice().is_empty());

    let with_prf = registration_from(mocked(Some(prf_bytes()), b"cred-3"));
    assert!(with_prf.prf_supported);
}

#[test]
fn an_unmocked_call_completes_with_not_available() {
    let id = prf_with(
        || Answer::NotArmed,
        "azlin.io",
        &[],
        RefAny::new(()),
        ResumeCallback::create(noop),
    );
    let prf = PasskeyPrf::downcast(take_result(id)).into_option().expect("a PasskeyPrf");
    assert_eq!(prf.status, PasskeyStatus::NotAvailable);
    assert!(prf.output.into_option().is_none());

    let id = register_with(
        || Answer::NotArmed,
        "azlin.io",
        RefAny::new(()),
        ResumeCallback::create(noop),
    );
    let registration = PasskeyRegistration::downcast(take_result(id))
        .into_option()
        .expect("a PasskeyRegistration");
    assert_eq!(registration.status, PasskeyStatus::NotAvailable);
}

/// `null` in the mock op is the person cancelling; an armed store with nothing queued resolves
/// as cancelled too; a passkey without PRF answers `NoPrf`.
#[test]
fn a_mocked_cancel_and_a_passkey_without_prf_have_their_own_status() {
    assert_eq!(prf_from(Answer::Mocked(None), &[]).status, PasskeyStatus::Cancelled);
    assert_eq!(prf_from(Answer::Unmocked, &[]).status, PasskeyStatus::Cancelled);
    assert_eq!(
        registration_from(Answer::Mocked(None)).status,
        PasskeyStatus::Cancelled
    );
    let no_prf = prf_from(mocked(None, b"cred"), &[]);
    assert_eq!(no_prf.status, PasskeyStatus::NoPrf);
    assert!(no_prf.output.into_option().is_none());
}

#[test]
fn a_passkey_the_allow_list_does_not_name_is_no_credential() {
    let allowed: [&[u8]; 2] = [b"other", b"cred"];
    assert_eq!(
        prf_from(mocked(Some(prf_bytes()), b"cred"), &allowed).status,
        PasskeyStatus::Ok
    );
    assert_eq!(
        prf_from(mocked(Some(prf_bytes()), b"stranger"), &allowed).status,
        PasskeyStatus::NoCredential
    );
}

/// A malformed request fails at once and leaves the store's answer for the next call.
#[test]
fn a_malformed_request_fails_without_taking_the_stores_answer() {
    let id = prf_with(
        || panic!("the store is not asked"),
        "azlin.io",
        &[0, 9, 1],
        RefAny::new(()),
        ResumeCallback::create(noop),
    );
    let prf = PasskeyPrf::downcast(take_result(id)).into_option().expect("a PasskeyPrf");
    assert_eq!(prf.status, PasskeyStatus::Failed);

    let id = register_with(
        || panic!("the store is not asked"),
        "",
        RefAny::new(()),
        ResumeCallback::create(noop),
    );
    let registration = PasskeyRegistration::downcast(take_result(id))
        .into_option()
        .expect("a PasskeyRegistration");
    assert_eq!(registration.status, PasskeyStatus::Failed);
}

#[test]
fn downcasting_a_foreign_result_gives_none() {
    assert!(PasskeyPrf::downcast(RefAny::new(7u32)).into_option().is_none());
    assert!(PasskeyRegistration::downcast(RefAny::new(PasskeyPrf::with_status(PasskeyStatus::Ok)))
        .into_option()
        .is_none());
}

#[test]
fn a_credential_list_round_trips_and_a_malformed_one_is_refused() {
    let longest = [0xffu8; MAX_CREDENTIAL_ID_LEN];
    let ids: [&[u8]; 2] = [b"a".as_slice(), longest.as_slice()];
    let list = credential_list(&ids).expect("valid ids");
    assert_eq!(&list.as_slice()[..3], &[0, 1, b'a']);
    assert_eq!(parse_credential_list(list.as_slice()), Some(ids.to_vec()));
    assert_eq!(parse_credential_list(&[]), Some(Vec::new()));

    assert!(credential_list(&[b"".as_slice()]).is_none(), "an empty id");
    let too_long = [0u8; MAX_CREDENTIAL_ID_LEN + 1];
    assert!(credential_list(&[too_long.as_slice()]).is_none(), "too long");
    let many = vec![b"x".as_slice(); MAX_CREDENTIAL_IDS + 1];
    assert!(credential_list(&many).is_none(), "too many");

    assert_eq!(parse_credential_list(&[0]), None, "half a length");
    assert_eq!(parse_credential_list(&[0, 3, 1, 2]), None, "a length past the end");
    assert_eq!(parse_credential_list(&[0, 0]), None, "an empty id");
    let mut too_many = Vec::new();
    for _ in 0..=MAX_CREDENTIAL_IDS {
        too_many.extend_from_slice(&[0, 1, b'x']);
    }
    assert_eq!(parse_credential_list(&too_many), None, "too many ids");
}

#[test]
fn the_namespace_is_one_zero_byte() {
    assert_eq!(Passkey::new(), Passkey::default());
    assert_eq!(core::mem::size_of::<Passkey>(), 1);
}
