use super::*;
use crate::mesh::net::{devices::ROLE_MEMBER, scratch};

fn tree() -> String {
    format!("sha384:{}", "0".repeat(96))
}
const NOW: u64 = 1_800_000_000;

fn setup() -> (Identity, Identity, Device) {
    let (submitter, boxed) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let device = Device::of(&submitter, "mac", ROLE_MEMBER);
    (submitter, boxed, device)
}

#[test]
fn a_job_signed_for_this_box_opens() {
    let (submitter, boxed, device) = setup();
    let body = new_body(&submitter, &boxed.id_hex(), &tree(), "command=echo hi\n", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    let opened = open(&envelope, &device, &boxed.id_hex(), &submitter.id_hex(), NOW + 5).unwrap();
    assert_eq!(opened, body);
    assert_eq!(opened.expires - opened.issued, JOB_VALID_S);
}

#[test]
fn a_job_from_an_unknown_device_or_for_another_box_is_refused() {
    let (submitter, boxed, device) = setup();
    let body = new_body(&submitter, &boxed.id_hex(), &tree(), "x", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    // the connection belongs to another id than the signer
    let stranger = Identity::generate().unwrap();
    assert!(open(&envelope, &device, &boxed.id_hex(), &stranger.id_hex(), NOW).unwrap_err().contains("another device"));
    // signed with a key the list does not have for this device
    let forged = sign(&stranger, &Body { signer: submitter.id_hex(), ..body.clone() }).unwrap();
    assert!(open(&forged, &device, &boxed.id_hex(), &submitter.id_hex(), NOW).is_err());
    // for another box
    let other_box = Identity::generate().unwrap();
    assert!(open(&envelope, &device, &other_box.id_hex(), &submitter.id_hex(), NOW).unwrap_err().contains("another box"));
}

#[test]
fn a_job_that_expired_or_comes_from_the_future_is_refused_with_the_numbers() {
    let (submitter, boxed, device) = setup();
    let body = new_body(&submitter, &boxed.id_hex(), &tree(), "x", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    let late = open(&envelope, &device, &boxed.id_hex(), &submitter.id_hex(), NOW + JOB_VALID_S + 100).unwrap_err();
    assert!(late.contains("expired 100 seconds ago"), "{late}");
    let early = open(&envelope, &device, &boxed.id_hex(), &submitter.id_hex(), NOW - SKEW_S - 30).unwrap_err();
    assert!(early.contains("in the future"), "{early}");
    // valid for too long
    let long = Body { expires: NOW + JOB_MAX_VALID_S + 1, ..body.clone() };
    let envelope = sign(&submitter, &long).unwrap();
    assert!(open(&envelope, &device, &boxed.id_hex(), &submitter.id_hex(), NOW).unwrap_err().contains("at most"));
}

#[test]
fn a_bad_tree_or_nonce_is_refused() {
    let (submitter, boxed, device) = setup();
    let body = new_body(&submitter, &boxed.id_hex(), "sha384:12", "x", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    assert!(open(&envelope, &device, &boxed.id_hex(), &submitter.id_hex(), NOW).unwrap_err().contains("sha384"));
    let body = Body { nonce: "zz".to_string(), ..new_body(&submitter, &boxed.id_hex(), &tree(), "x", NOW).unwrap() };
    let envelope = sign(&submitter, &body).unwrap();
    assert!(open(&envelope, &device, &boxed.id_hex(), &submitter.id_hex(), NOW).unwrap_err().contains("nonce"));
}

#[test]
fn a_nonce_is_taken_once_and_remembered_across_a_restart() {
    let file = scratch("signed-nonces").join("nonces.log");
    let mut nonces = Nonces::load(&file, NOW);
    nonces.take("aa11", NOW + 300, NOW).unwrap();
    assert!(nonces.take("aa11", NOW + 300, NOW).unwrap_err().contains("sent before"));
    nonces.take("bb22", NOW + 300, NOW).unwrap();
    let mut restarted = Nonces::load(&file, NOW + 10);
    assert!(restarted.take("aa11", NOW + 300, NOW + 10).is_err(), "a restart does not let a job in a second time");
    // what ran out long ago is forgotten
    let mut later = Nonces::load(&file, NOW + 100_000);
    later.take("aa11", NOW + 100_300, NOW + 100_000).unwrap();
}
