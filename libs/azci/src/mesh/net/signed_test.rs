use super::*;
use crate::mesh::net::{members::Role, scratch};

fn tree() -> String {
    format!("sha384:{}", "0".repeat(96))
}
const NOW: u64 = 1_800_000_000;

fn setup() -> (Identity, Identity, Member) {
    let (submitter, boxed) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let member = Member::of(&submitter, "mac", Role::Member);
    (submitter, boxed, member)
}

/// The box reads the job of `from`, who gives the keys that the list has him by.
fn read(envelope: &Value, member: &Member, from: &Identity, boxed: &Identity, now: u64) -> Result<Body, String> {
    open(envelope, member, &from.keys_hex(), &boxed.id_text(), now)
}

fn read_control(envelope: &Value, member: &Member, from: &Identity, boxed: &Identity, now: u64) -> Result<Control, String> {
    open_control(envelope, member, &from.keys_hex(), &boxed.id_text(), now)
}

#[test]
fn a_job_signed_for_this_box_opens() {
    let (submitter, boxed, member) = setup();
    let body = new_body(&submitter, &boxed.id_text(), &tree(), "command=echo hi\n", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    let opened = read(&envelope, &member, &submitter, &boxed, NOW + 5).unwrap();
    assert_eq!(opened, body);
    assert_eq!(opened.expires - opened.issued, JOB_VALID_S);
}

#[test]
fn a_job_from_another_machine_or_for_another_box_is_refused() {
    let (submitter, boxed, member) = setup();
    let body = new_body(&submitter, &boxed.id_text(), &tree(), "x", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    // the connection belongs to another member than the one that signed
    let other = Identity::generate().unwrap();
    let other_member = Member::of(&other, "pc", Role::Member);
    let relayed = sign(&other, &body).unwrap();
    assert!(read(&relayed, &other_member, &other, &boxed, NOW).unwrap_err().contains("another machine"));
    // signed with other keys than the ones of this member, and named as his
    assert!(read(&relayed, &member, &submitter, &boxed, NOW).is_err());
    assert!(read(&relayed, &member, &other, &boxed, NOW).unwrap_err().contains("not the public keys"));
    // a role that this azci does not know sends nothing
    assert!(read(&envelope, &Member { role: Role::NotKnown, ..member.clone() }, &submitter, &boxed, NOW).unwrap_err().contains("may not send jobs"));
    assert!(read(&envelope, &Member { role: Role::Agent, ..member.clone() }, &submitter, &boxed, NOW).is_ok());
    // for another box
    let other_box = Identity::generate().unwrap();
    assert!(read(&envelope, &member, &submitter, &other_box, NOW).unwrap_err().contains("another box"));
}

#[test]
fn a_job_that_expired_or_comes_from_the_future_is_refused_with_the_numbers() {
    let (submitter, boxed, member) = setup();
    let body = new_body(&submitter, &boxed.id_text(), &tree(), "x", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    let late = read(&envelope, &member, &submitter, &boxed, NOW + JOB_VALID_S + 100).unwrap_err();
    assert!(late.contains("expired 100 seconds ago"), "{late}");
    let early = read(&envelope, &member, &submitter, &boxed, NOW - SKEW_S - 30).unwrap_err();
    assert!(early.contains("in the future"), "{early}");
    // valid for too long
    let long = Body { expires: NOW + JOB_MAX_VALID_S + 1, ..body.clone() };
    let envelope = sign(&submitter, &long).unwrap();
    assert!(read(&envelope, &member, &submitter, &boxed, NOW).unwrap_err().contains("at most"));
}

#[test]
fn a_bad_tree_or_nonce_is_refused() {
    let (submitter, boxed, member) = setup();
    let body = new_body(&submitter, &boxed.id_text(), "sha384:12", "x", NOW).unwrap();
    let envelope = sign(&submitter, &body).unwrap();
    assert!(read(&envelope, &member, &submitter, &boxed, NOW).unwrap_err().contains("sha384"));
    let body = Body { nonce: "zz".to_string(), ..new_body(&submitter, &boxed.id_text(), &tree(), "x", NOW).unwrap() };
    let envelope = sign(&submitter, &body).unwrap();
    assert!(read(&envelope, &member, &submitter, &boxed, NOW).unwrap_err().contains("nonce"));
}

#[test]
fn a_nonce_is_taken_once_and_remembered_across_a_restart() {
    let kept = scratch("signed-nonces");
    let file = kept.join("nonces.log");
    let mut nonces = Nonces::load(&file, NOW);
    nonces.take("aa11", NOW + 300, NOW, "m1").unwrap();
    assert!(nonces.take("aa11", NOW + 300, NOW, "m1").unwrap_err().contains("sent before"));
    nonces.take("bb22", NOW + 300, NOW, "m1").unwrap();
    let mut restarted = Nonces::load(&file, NOW + 10);
    assert!(restarted.take("aa11", NOW + 300, NOW + 10, "m1").is_err(), "a restart does not let a job in a second time");
    // what ran out long ago is forgotten
    let mut later = Nonces::load(&file, NOW + 100_000);
    later.take("aa11", NOW + 100_300, NOW + 100_000, "m1").unwrap();
}

#[test]
fn a_job_that_goes_on_without_its_submitter_says_so_in_the_signed_body() {
    let (submitter, boxed, member) = setup();
    let plain = new_body(&submitter, &boxed.id_text(), &tree(), "x", NOW).unwrap();
    assert!(!String::from_utf8(plain.to_bytes()).unwrap().contains("detach"), "a job that ends with its connection signs the bytes it always did");
    let body = Body { detach: true, ..plain };
    let envelope = sign(&submitter, &body).unwrap();
    let opened = read(&envelope, &member, &submitter, &boxed, NOW).unwrap();
    assert!(opened.detach);
    assert_eq!(opened, body);
}

#[test]
fn a_message_about_a_job_opens_only_for_its_box_its_signer_and_its_time() {
    let (submitter, boxed, member) = setup();
    let control = new_control(&submitter, &boxed.id_text(), "attach", "abc-defg-hij", 1234, NOW).unwrap();
    let envelope = sign_control(&submitter, &control).unwrap();
    let opened = read_control(&envelope, &member, &submitter, &boxed, NOW + 5).unwrap();
    assert_eq!((opened.op.as_str(), opened.job.as_str(), opened.offset), ("attach", "abc-defg-hij", 1234));
    assert_eq!(opened, control);
    // the signature of a job is no signature of a message: the domains differ
    let as_job = sign(&submitter, &Body { signer: control.signer.clone(), target: control.target.clone(), tree: tree(), spec: "x".to_string(), nonce: control.nonce.clone(), issued: NOW, expires: NOW + 300, detach: false, sealed: None }).unwrap();
    let swapped = json!({"v": 1, "body": hex(&control.to_bytes()), "sig": as_job["sig"]});
    assert!(read_control(&swapped, &member, &submitter, &boxed, NOW).is_err());
    // another connection, another box, a message that ran out
    let other = Identity::generate().unwrap();
    let relayed = sign_control(&other, &control).unwrap();
    assert!(read_control(&relayed, &Member::of(&other, "pc", Role::Member), &other, &boxed, NOW).unwrap_err().contains("the message is signed by another machine"));
    let other_box = Identity::generate().unwrap();
    assert!(read_control(&envelope, &member, &submitter, &other_box, NOW).unwrap_err().contains("the message is signed for another box"));
    let late = read_control(&envelope, &member, &submitter, &boxed, NOW + JOB_VALID_S + 100).unwrap_err();
    assert!(late.contains("the message expired 100 seconds ago"), "{late}");
}

#[test]
fn a_message_names_an_operation_and_a_code_that_a_box_knows() {
    let (submitter, boxed, member) = setup();
    let ask = |op: &str, job: &str| {
        let control = new_control(&submitter, &boxed.id_text(), op, job, 0, NOW).unwrap();
        read_control(&sign_control(&submitter, &control).unwrap(), &member, &submitter, &boxed, NOW)
    };
    for op in OPS {
        assert!(ask(op, "abc-defg-hij").is_ok(), "{op}");
    }
    assert!(ask("delete", "abc-defg-hij").unwrap_err().contains("\"delete\""));
    assert!(ask("status", "../../etc").unwrap_err().contains("not the code of a job"));
    assert!(ask("status", "").is_err());
    assert!(ask("status", &"a".repeat(MAX_JOB_CODE + 1)).is_err());
}

#[test]
fn a_box_remembers_who_sent_a_job_across_a_restart_and_keeps_the_newest() {
    let kept = scratch("signed-senders");
    let file = kept.join("senders.log");
    let mut senders = Senders::load(&file);
    let ended = |_: &str| false;
    senders.note("abc-defg-hij", "mac-id", &ended).unwrap();
    senders.note("klm-nprs-tvw", "pc-id", &ended).unwrap();
    assert_eq!(senders.of("abc-defg-hij").as_deref(), Some("mac-id"));
    assert_eq!(Senders::load(&file).of("klm-nprs-tvw").as_deref(), Some("pc-id"), "a restart keeps it");
    assert_eq!(senders.of("no-such"), None);
    assert!(senders.note("bad code", "x", &ended).is_err());
    // past twice the cap the file is cut to the newest
    for n in 0..(MAX_SENDERS * 2) {
        senders.note(&format!("job-{n}"), "mac-id", &|code| code == "klm-nprs-tvw").unwrap();
    }
    assert_eq!(senders.of("abc-defg-hij"), None, "the oldest went");
    assert_eq!(senders.of("klm-nprs-tvw").as_deref(), Some("pc-id"), "a job that still runs keeps its sender");
    assert_eq!(senders.of(&format!("job-{}", MAX_SENDERS * 2 - 1)).as_deref(), Some("mac-id"));
    assert!(fs::read_to_string(&file).unwrap().lines().count() <= MAX_SENDERS * 2);
}

#[test]
fn a_nonce_line_with_the_largest_number_loads_and_stays_in_the_table() {
    let kept = scratch("signed-nonces-max");
    let file = kept.join("nonces.log");
    fs::write(&file, format!("{} aa11 m1\n{} bb22\n", u64::MAX, u64::MAX)).unwrap();
    let mut nonces = Nonces::load(&file, NOW);
    assert!(nonces.take("aa11", NOW + 300, NOW, "m1").unwrap_err().contains("sent before"));
    assert!(nonces.take("bb22", NOW + 300, NOW, "m1").unwrap_err().contains("sent before"), "a line of the first file format has an empty machine");
    nonces.take("cc33", u64::MAX, NOW + 400, "m1").unwrap();
}

#[test]
fn one_machine_has_a_quota_of_nonces_and_the_others_keep_their_places() {
    let kept = scratch("signed-nonces-quota");
    let file = kept.join("nonces.log");
    let mut nonces = Nonces::load_with(&file, NOW, 3);
    for at in 0..3 {
        nonces.take(&format!("n{at}"), NOW + 300, NOW, "m1").unwrap();
    }
    let why = nonces.take("n3", NOW + 300, NOW, "m1").unwrap_err();
    assert!(why.contains("the most it takes from one machine"), "{why}");
    nonces.take("o1", NOW + 300, NOW, "m2").unwrap();
    // the quota is kept across a restart
    let mut restarted = Nonces::load_with(&file, NOW + 10, 3);
    assert!(restarted.take("n4", NOW + 310, NOW + 10, "m1").is_err());
    restarted.take("o2", NOW + 310, NOW + 10, "m2").unwrap();
    // what ran out is let go first: after the nonces have run out the machine has its quota again
    restarted.take("n5", NOW + 1000, NOW + 400, "m1").unwrap();
}

#[test]
fn the_count_of_a_machine_follows_its_nonces_through_a_restart_with_a_repeated_line() {
    let kept = scratch("signed-nonces-count");
    let file = kept.join("nonces.log");
    fs::write(&file, format!("{} aa11 m1\n{} aa11 m1\n{} bb22 m1\n{} cc33 m2\n", NOW + 300, NOW + 300, NOW + 300, NOW + 300)).unwrap();
    let mut nonces = Nonces::load_with(&file, NOW, 3);
    nonces.take("dd44", NOW + 300, NOW, "m1").unwrap();
    let why = nonces.take("ee55", NOW + 300, NOW, "m1").unwrap_err();
    assert!(why.contains("the most it takes from one machine"), "{why}");
    nonces.take("ff66", NOW + 300, NOW, "m2").unwrap();
}

#[test]
fn a_denied_nonce_leaves_the_file_as_it_is_and_a_prune_writes_it_when_nonces_ran_out() {
    let kept = scratch("signed-nonces-prune");
    let file = kept.join("nonces.log");
    let mut nonces = Nonces::load_with(&file, NOW, 2);
    nonces.take("n0", NOW + 300, NOW, "m1").unwrap();
    nonces.take("n1", NOW + 300, NOW, "m1").unwrap();
    fs::remove_file(&file).unwrap();
    assert!(nonces.take("n2", NOW + 300, NOW + 5, "m1").is_err());
    assert!(!file.exists(), "a call that is denied while every nonce is fresh leaves the file alone");
    nonces.take("n3", NOW + 2000, NOW + 400, "m1").unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains(" n3 m1"), "{text}");
}
