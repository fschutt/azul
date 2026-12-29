use super::*;
use crate::{
    alert::What,
    help::{alert, id, keys, NET, NOW},
};

#[test]
fn a_signed_text_reads_back_and_names_its_signer() {
    let server = keys().1;
    let body = alert(&server, 1, What::Ends);
    let signed = Signed::sign(&body, &server).unwrap();
    let (by, read) = signed.by_server::<Alert>().unwrap();
    assert_eq!((by, read), (id(&server), body));
}

#[test]
fn a_changed_body_and_other_keys_are_refused() {
    let (one, two) = (keys().1, keys().1);
    let mut signed = Signed::sign(&alert(&one, 1, What::Ends), &one).unwrap();
    let other = Signed::sign(&alert(&one, 1, What::Ends), &two).unwrap();
    assert_eq!(Signed { keys: other.keys, ..signed.clone() }.by_server::<Alert>().unwrap_err(), NotTaken::NotSigned);
    signed.body = signed.body.replace("\"number\":1", "\"number\":2");
    assert_eq!(signed.by_server::<Alert>().unwrap_err(), NotTaken::NotSigned);
}

#[test]
fn one_kind_of_text_never_passes_as_another() {
    let owner = keys().1;
    let ask = Signed::sign(&Ask { server: "a".into(), network: NET.into(), at_ms: NOW }, &owner).unwrap();
    assert!(ask.by_owner::<Ask>(&owner.verify_keys()).is_ok());
    assert_eq!(ask.by_owner::<Beat>(&owner.verify_keys()).unwrap_err(), NotTaken::NotSigned);
    assert_eq!(ask.by_owner::<Baseline>(&owner.verify_keys()).unwrap_err(), NotTaken::NotSigned);
}

#[test]
fn the_owner_is_not_taken_from_the_text() {
    let (owner, server) = (keys().1, keys().1);
    let signed = Signed::sign(&Ask { server: "a".into(), network: NET.into(), at_ms: NOW }, &server).unwrap();
    assert_eq!(signed.by_owner::<Ask>(&owner.verify_keys()).unwrap_err(), NotTaken::NotSigned);
}

#[test]
fn rubbish_is_no_panic() {
    for (sig, keys) in [("", ""), ("zz", "00"), ("00", "00"), ("0", "ä"), ("ff", "ff")] {
        let signed = Signed { body: "{}".into(), sig: sig.into(), keys: keys.into() };
        assert!(signed.by_server::<Alert>().is_err());
    }
    let long = Signed { body: "x".repeat(MOST_BODY + 1), sig: String::new(), keys: String::new() };
    assert_eq!(long.by_server::<Alert>().unwrap_err(), NotTaken::TooLong);
}
