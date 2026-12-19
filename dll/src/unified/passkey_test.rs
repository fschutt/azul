//! The checks a browser makes before it asks the authenticator, the byte lists, and the results'
//! shape; always through the request queue, never inside the call.

use azul_core::{callbacks::Update, refany::RefAny, task::RequestId};
use azul_css::{AzString, OptionU8Vec, U8Vec};
use azul_layout::{
    callbacks::{CallbackInfo, ResumeCallback},
    request,
};

use super::*;

extern "C" fn noop(_: RefAny, _: CallbackInfo, _: RefAny) -> Update {
    Update::DoNothing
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

#[test]
fn the_defaults_are_webauthns() {
    let create = create_options();
    assert_eq!(create.rp_name.as_str(), "azlin.io", "the name defaults to the id");
    assert_eq!(create.resident_key, PasskeyResidentKey::Required);
    assert_eq!(create.user_verification, PasskeyUserVerification::Preferred);
    assert_eq!(create.attachment, PasskeyAttachment::Any);
    assert_eq!(create.timeout_ms, 0);
    assert!(create.prf_first.is_none() && create.exclude_credentials.as_slice().is_empty());
    assert_eq!(check_create(&create), Ok(()));

    let get = get_options();
    assert_eq!(get.user_verification, PasskeyUserVerification::Preferred);
    assert!(get.allow_credentials.as_slice().is_empty() && get.prf_by_credential.as_slice().is_empty());
    assert_eq!(check_get(&get), Ok(()));
}

#[test]
fn malformed_create_options_are_a_type_error_by_name() {
    let cases: [(&str, fn(&mut PasskeyCreateOptions)); 7] = [
        ("rp_id must be a domain", |o| o.rp_id = AzString::from_const_str("https://azlin.io")),
        ("challenge must be 16 to 4096 bytes", |o| o.challenge = U8Vec::from_vec(vec![0; 15])),
        ("user_id must be 1 to 64 bytes", |o| o.user_id = U8Vec::from_vec(vec![0; 65])),
        ("user_id must be 1 to 64 bytes", |o| o.user_id = U8Vec::new()),
        ("user_name must be 1 to 4096 bytes", |o| o.user_name = AzString::from_const_str("")),
        ("exclude_credentials is not a byte list", |o| o.exclude_credentials = U8Vec::from_vec(vec![0, 9, 1])),
        ("prf_second needs prf_first", |o| o.prf_second = OptionU8Vec::Some(U8Vec::from_vec(vec![1]))),
    ];
    for (why, spoil) in cases {
        let mut options = create_options();
        spoil(&mut options);
        assert_eq!(check_create(&options), Err(why));
    }
}

#[test]
fn malformed_get_options_are_a_type_error_by_name() {
    let mut options = get_options();
    options.allow_credentials = U8Vec::from_vec(vec![0, 3, 1, 2]);
    assert_eq!(check_get(&options), Err("allow_credentials is not a byte list"));

    let mut options = get_options();
    options.prf_by_credential = byte_list(&[b"cred".as_slice()]).expect("one entry");
    assert_eq!(check_get(&options), Err("prf_by_credential is not a byte list of pairs"));

    let mut options = get_options();
    options.prf_first = OptionU8Vec::Some(U8Vec::new());
    assert_eq!(check_get(&options), Err("a PRF input must be 1 to 4096 bytes"));
}

/// A malformed request resumes with `Type` through the queue, and never reaches the platform or
/// the mock store.
#[test]
fn a_malformed_request_resumes_with_type() {
    let mut options = create_options();
    options.challenge = U8Vec::new();
    let id = Passkey::create(options, RefAny::new(()), ResumeCallback::create(noop));
    let registration = PasskeyRegistration::downcast(take_result(id)).into_option().expect("a PasskeyRegistration");
    assert_eq!(registration.status, PasskeyStatus::Type);
    assert_eq!(registration.message.as_str(), "challenge must be 16 to 4096 bytes");

    let mut options = get_options();
    options.rp_id = AzString::from_const_str("");
    let id = Passkey::get(options, RefAny::new(()), ResumeCallback::create(noop));
    let assertion = PasskeyAssertion::downcast(take_result(id)).into_option().expect("a PasskeyAssertion");
    assert_eq!(assertion.status, PasskeyStatus::Type);
}

#[test]
fn cancelling_an_unknown_request_is_false() {
    assert!(!Passkey::cancel(RequestId::invalid()));
}

#[test]
fn a_byte_list_round_trips_and_a_malformed_one_is_refused() {
    let longest = [0xffu8; MAX_LIST_ENTRY_LEN];
    let entries: [&[u8]; 2] = [b"a".as_slice(), longest.as_slice()];
    let list = byte_list(&entries).expect("valid entries");
    assert_eq!(&list.as_slice()[..3], &[0, 1, b'a']);
    assert_eq!(parse_byte_list(list.as_slice()), Some(entries.to_vec()));
    assert_eq!(parse_byte_list(&[]), Some(Vec::new()));

    assert!(byte_list(&[b"".as_slice()]).is_none(), "an empty entry");
    let too_long = [0u8; MAX_LIST_ENTRY_LEN + 1];
    assert!(byte_list(&[too_long.as_slice()]).is_none(), "too long");
    let many = vec![b"x".as_slice(); MAX_LIST_ENTRIES + 1];
    assert!(byte_list(&many).is_none(), "too many");

    assert_eq!(parse_byte_list(&[0]), None, "half a length");
    assert_eq!(parse_byte_list(&[0, 3, 1, 2]), None, "a length past the end");
    assert_eq!(parse_byte_list(&[0, 0]), None, "an empty entry");

    let pairs = byte_list(&[b"id".as_slice(), b"salt".as_slice()]).expect("a pair");
    assert_eq!(parse_prf_by_credential(pairs.as_slice()), Some(vec![(b"id".as_slice(), b"salt".as_slice())]));
}

#[test]
fn downcasting_a_foreign_result_gives_none() {
    assert!(PasskeyAssertion::downcast(RefAny::new(7u32)).into_option().is_none());
    let assertion = PasskeyAssertion::ended(PasskeyStatus::Ok, "");
    assert!(PasskeyRegistration::downcast(RefAny::new(assertion)).into_option().is_none());
}

#[test]
fn the_namespace_is_one_zero_byte() {
    assert_eq!(Passkey::new(), Passkey::default());
    assert_eq!(core::mem::size_of::<Passkey>(), 1);
}
