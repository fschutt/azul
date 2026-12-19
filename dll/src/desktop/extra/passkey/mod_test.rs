//! What a scenario's mocked passkey answers `create` and `get` with. The tests hand the store's
//! verdict in instead of arming the process-wide store, which the other tests of this binary share.

use azul_css::{AzString, OptionU8Vec, U8Vec};
use azul_layout::request::mock::{Answer, MockPasskey};

use super::*;
use crate::unified::passkey::byte_list;

fn prf_bytes() -> [u8; 32] {
    core::array::from_fn(|i| (i as u8).wrapping_mul(7))
}

fn mocked(prf: Option<[u8; 32]>, credential_id: &[u8]) -> Answer<Option<MockPasskey>> {
    Answer::Mocked(Some(MockPasskey { prf, credential_id: credential_id.to_vec() }))
}

fn create_options() -> PasskeyCreateOptions {
    PasskeyCreateOptions::create(
        AzString::from_const_str("azlin.io"),
        U8Vec::from_vec(vec![1; 16]),
        AzString::from_const_str("Drive"),
        U8Vec::from_vec(vec![2; 32]),
    )
}

fn get_options() -> PasskeyGetOptions {
    PasskeyGetOptions::create(AzString::from_const_str("azlin.io"), U8Vec::from_vec(vec![3; 32]))
}

fn salt() -> OptionU8Vec {
    OptionU8Vec::Some(U8Vec::from_vec(vec![9; 32]))
}

#[test]
fn a_mocked_registration_names_the_credential_and_whether_it_has_prf() {
    let registration = registration_from(mocked(Some(prf_bytes()), b"cred-1"), &create_options());
    assert_eq!(registration.status, PasskeyStatus::Ok);
    assert_eq!(registration.credential_id.as_slice(), b"cred-1");
    assert!(registration.prf_enabled);
    assert!(registration.prf_first.is_none(), "no PRF input was given at create");
    assert_eq!(registration.attachment, PasskeyAttachment::Platform);
    assert!(registration.message.as_str().is_empty());

    let mut options = create_options();
    options.prf_first = salt();
    let evaluated = registration_from(mocked(Some(prf_bytes()), b"cred-1"), &options);
    assert_eq!(evaluated.prf_first.as_ref().map(U8Vec::as_slice), Some(prf_bytes().as_slice()));

    let without = registration_from(mocked(None, b"cred-2"), &options);
    assert!(!without.prf_enabled);
    assert!(without.prf_first.is_none());
}

#[test]
fn a_mocked_registration_of_an_excluded_passkey_is_invalid_state() {
    let mut options = create_options();
    options.exclude_credentials = byte_list(&[b"other".as_slice(), b"cred-1".as_slice()]).expect("a list");
    assert_eq!(registration_from(mocked(None, b"cred-1"), &options).status, PasskeyStatus::InvalidState);
    assert_eq!(registration_from(mocked(None, b"cred-3"), &options).status, PasskeyStatus::Ok);
}

#[test]
fn a_mocked_assertion_gives_the_prf_output_only_when_asked() {
    let plain = assertion_from(mocked(Some(prf_bytes()), b"cred-1"), &get_options());
    assert_eq!(plain.status, PasskeyStatus::Ok);
    assert_eq!(plain.credential_id.as_slice(), b"cred-1");
    assert!(plain.prf_first.is_none());
    assert!(plain.signature.as_slice().is_empty(), "the mock signs nothing");

    let mut options = get_options();
    options.prf_first = salt();
    let sealed = assertion_from(mocked(Some(prf_bytes()), b"cred-1"), &options);
    assert_eq!(sealed.prf_first.as_ref().map(U8Vec::as_slice), Some(prf_bytes().as_slice()));
    assert!(sealed.prf_second.is_none());

    let mut by_credential = get_options();
    by_credential.prf_by_credential = byte_list(&[b"cred-1".as_slice(), [5u8; 32].as_slice()]).expect("pairs");
    let named = assertion_from(mocked(Some(prf_bytes()), b"cred-1"), &by_credential);
    assert!(named.prf_first.is_some(), "evalByCredential names this passkey");
    let other = assertion_from(mocked(Some(prf_bytes()), b"cred-2"), &by_credential);
    assert!(other.prf_first.is_none(), "evalByCredential names another passkey");

    let no_prf = assertion_from(mocked(None, b"cred-1"), &options);
    assert_eq!(no_prf.status, PasskeyStatus::Ok);
    assert!(no_prf.prf_first.is_none(), "an authenticator without PRF gives no output, as in a browser");
}

#[test]
fn a_passkey_the_allow_list_does_not_name_is_not_allowed() {
    let mut options = get_options();
    options.allow_credentials = byte_list(&[b"other".as_slice(), b"cred".as_slice()]).expect("a list");
    assert_eq!(assertion_from(mocked(None, b"cred"), &options).status, PasskeyStatus::Ok);
    assert_eq!(assertion_from(mocked(None, b"stranger"), &options).status, PasskeyStatus::NotAllowed);
}

/// `null` in the mock op is the person cancelling, and an armed store with nothing queued answers
/// the same: `NotAllowedError`, as a browser says it.
#[test]
fn a_mocked_cancel_is_not_allowed_and_an_unarmed_store_is_not_available() {
    assert_eq!(registration_from(Answer::Mocked(None), &create_options()).status, PasskeyStatus::NotAllowed);
    assert_eq!(registration_from(Answer::Unmocked, &create_options()).status, PasskeyStatus::NotAllowed);
    assert_eq!(assertion_from(Answer::Mocked(None), &get_options()).status, PasskeyStatus::NotAllowed);
    assert_eq!(assertion_from(Answer::NotArmed, &get_options()).status, PasskeyStatus::NotAvailable);
}

#[test]
fn the_mock_offers_a_platform_authenticator_with_prf() {
    let caps = mocked_capabilities();
    assert!(caps.platform_authenticator && caps.user_verifying_platform_authenticator && caps.prf);
    assert!(caps.any());
    assert!(!PasskeyCapabilities::none().any());
}
