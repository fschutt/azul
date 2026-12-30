use azlin_orders::{OsRng, Unsure};

use super::*;
use crate::server_orders::server_orders_test::{own, with, Answer};

const ANNA: &str = "anna@example.org";
/// Texts that a shell would take for a command or the end of a line.
static HOSTILE: [&str; 7] = ["$(reboot)", "`id`", "a'b\"c", "two\nlines", "; rm x", "../../etc/passwd", ""];

fn public() -> DropKey {
    DropKey { suite: 5, key_id: "0123456789abcdef0123456789abcdef".to_string(), public: "QUJD".to_string() }
}

fn there(name: &str, endpoint: &str, region: &str, bucket: &str) -> Outcome<Drive> {
    drive(name, endpoint, region, bucket, &public())
}

fn done(done: Done) -> Answer {
    Ended::Done(azlin_root::Done::Drive(done))
}

fn no(no: No) -> Answer {
    Ended::No(azlin_root::No::Drive(no))
}

fn stopped(why: No, left: Left) -> Answer {
    Ended::Stopped { why: azlin_root::No::Drive(why), left }
}

fn ask<T>(answer: Answer, work: impl FnOnce(&OwnedServer<'_>, &mut Known) -> T) -> T {
    with(vec![own(answer)], work)
}

#[test]
fn a_value_that_is_none_names_its_field() {
    assert!(there("d-1", "https://storage.example.org", "auto", "copies").is_ok());
    for (made, field) in [
        (there("../d", "https://storage.example.org", "auto", "copies"), "drive"),
        (there("d-1", "http://storage.example.org", "auto", "copies"), "endpoint"),
        (there("d-1", "https://storage.example.org", "a b", "copies"), "region"),
        (there("d-1", "https://storage.example.org", "auto", ""), "bucket"),
    ] {
        assert_eq!(made.unwrap_err().get("field"), Some(field));
    }
    for hostile in HOSTILE {
        let key = |key_id: &str, public: &str| seal_to(&DropKey { suite: 5, key_id: key_id.to_string(), public: public.to_string() });
        assert_eq!(key(hostile, "QUJD").unwrap_err().get("field"), Some("drop.key_id"), "{hostile:?}");
        assert_eq!(key(&public().key_id, hostile).unwrap_err().get("field"), Some("drop.public"), "{hostile:?}");
        assert!(rules([(hostile, Then::Stays)]).is_err(), "{hostile:?}");
    }
    assert_eq!(key("a b", "secret").unwrap_err().get("field"), Some("id"));
    assert_eq!(key("AKIA1", "").unwrap_err().get("field"), Some("secret"));
}

#[test]
fn a_key_that_is_not_kept_says_why() {
    let given = |answer| ask(answer, |owned, known| owned.give_key(known, &key("AKIA1", "secret").unwrap(), &mut OsRng)).map_err(|words| words.key);
    assert_eq!(given(done(Done::KeyKept)), Ok(()));
    for (answer, words) in [
        (no(No::KeyTooWide), "azworkspace-drive-key-wide"),
        (no(No::Storage(StorageSays::Denied)), "azworkspace-drive-key-denied"),
        (no(No::NoDrive), "azworkspace-drive-key-no-link"),
        // the one from before is in use again
        (stopped(No::DidNotStay, Left::AsBefore), "azworkspace-drive-key-not-running"),
        (stopped(No::DidNotStay, Left::NotKnown), "azworkspace-drive-key-stuck"),
        // an answer to another order is none
        (done(Done::KeyTaken), "azworkspace-orders-no-answer"),
        (Ended::NotKnown(Unsure::NotSeen), "azworkspace-orders-no-answer"),
    ] {
        assert_eq!(given(answer), Err(words.to_string()));
    }
}

#[test]
fn a_program_that_did_not_get_there_says_why() {
    let version = |text: &str| Version::try_from(text).unwrap();
    let brought = |answer| ask(answer, |owned, known| owned.bring_drive(known, version("0.5.0"), b"program", &mut OsRng));
    assert_eq!(brought(done(Done::Brought(Brought::AsItWas))), Ok(Brought::AsItWas));
    let newer = brought(no(No::Newer(version("0.10.0")))).unwrap_err();
    assert_eq!((newer.key.as_str(), newer.get("version")), ("azworkspace-install-program-newer", Some("0.10.0")));
    for (answer, words) in [
        (no(No::OtherVersion), "azworkspace-drive-program-no-start"),
        (no(No::DoesNotStart), "azworkspace-drive-program-no-start"),
        (no(No::NoRoom), "azworkspace-orders-no-room"),
        (no(No::NoAccount), "azworkspace-orders-refused"),
        // an answer to another order is none
        (done(Done::RulesSet), "azworkspace-orders-no-answer"),
    ] {
        assert_eq!(brought(answer).unwrap_err().key, words);
    }
}

#[test]
fn every_order_reads_its_own_answer() {
    let drive = there("d-1", "https://storage.example.org", "auto", "copies").unwrap();
    assert_eq!(ask(done(Done::DriveSet(Copying::WaitsForKey)), |owned, known| owned.set_drive(known, &drive, &mut OsRng)), Ok(Copying::WaitsForKey));
    assert_eq!(ask(done(Done::RulesSet), |owned, known| owned.set_rules(known, &Rules::default(), &mut OsRng)), Ok(()));
    assert_eq!(ask(done(Done::KeyTaken), |owned, known| owned.take_key(known, &mut OsRng)), Ok(()));
    assert_eq!(ask(done(Done::Looked(Looked::NoProgram)), |owned, known| owned.look_drive(known, &mut OsRng)), Ok(Looked::NoProgram));
    assert_eq!(ask(done(Done::DeletingStopped), |owned, known| owned.stop_deleting(known, ANNA, &mut OsRng)), Ok(()));
    // the wrong one of the two must not look like success
    assert!(ask(done(Done::DeletingStopped), |owned, known| owned.go_on_deleting(known, ANNA, &mut OsRng)).is_err());
    let taken = ask(stopped(No::StillRuns, Left::Changed), |owned, known| owned.take_key(known, &mut OsRng));
    assert_eq!(taken.unwrap_err().key, "azworkspace-drive-key-still-running");
}

struct List(Vec<Batch>);

impl Copies for List {
    fn total(&self) -> u64 {
        4
    }

    fn next_batch(&mut self) -> Outcome<Option<Batch>> {
        Ok(self.0.pop())
    }
}

/// Two batches of two messages, with an empty one between them. Gives what came of it, what was told on the way, and how often it waited.
fn back(go_on: GoOn, answers: Vec<Answer>) -> (Result<Back, String>, Vec<u64>, u32) {
    let batch = |frames: &[u8], messages| Batch { frames: frames.to_vec(), messages };
    let mut copies = List(vec![batch(b"two", 2), batch(b"", 0), batch(b"one", 2)]);
    let (mut told, mut waits) = (Vec::new(), 0);
    let came = with(answers.into_iter().map(own).collect(), |owned, known| {
        let mut progress = Progress {
            told: &mut |back, total| {
                assert_eq!(total, 4);
                told.push(back.done());
                go_on
            },
            wait: &mut |_| waits += 1,
        };
        owned.bring_back_copies(known, ANNA, &mut copies, &mut OsRng, &mut progress)
    });
    (came.map_err(|words| words.key), told, waits)
}

fn put(restored: u64, present: u64) -> Answer {
    done(Done::Back(azlin_root::drive::Back { restored, present, failed: 0, copying: Again::AsBefore }))
}

fn uploads(uploads: Uploads) -> Answer {
    Ended::Done(azlin_root::Done::Mail(azlin_root::mail::Done::Uploads(uploads)))
}

#[test]
fn a_batch_without_an_answer_is_sent_again() {
    let lost = || Ended::NotKnown(Unsure::NotSeen);
    let whole = Ok(Back { restored: 3, present: 1, failed: 0 });
    assert_eq!(back(GoOn::Yes, vec![put(2, 0), lost(), Ended::Refused(Refusal::Busy), put(1, 1)]), (whole, vec![2, 4], 2));
    assert_eq!(back(GoOn::Yes, vec![lost(), lost(), lost()]).0, Err("azworkspace-orders-no-answer".to_string()));
    assert_eq!(back(GoOn::Stop, vec![put(2, 0)]), (Ok(Back { restored: 2, present: 0, failed: 0 }), vec![2], 0));
}

#[test]
fn the_limit_of_the_mail_server_goes_up_once_and_comes_back() {
    let full = || stopped(No::Mailbox(MailboxSays::TooMuch), Left::Changed);
    let whole = Ok(Back { restored: 4, present: 0, failed: 0 });
    assert_eq!(back(GoOn::Yes, vec![full(), uploads(Uploads::Many), put(2, 0), put(2, 0), uploads(Uploads::Usual)]).0, whole);
    // also after an error
    let again = back(GoOn::Yes, vec![full(), uploads(Uploads::Many), full(), uploads(Uploads::Usual)]);
    assert_eq!(again.0, Err("azworkspace-back-quota".to_string()));
}

#[test]
fn mail_that_does_not_go_back_says_why() {
    for (says, words) in [(MailboxSays::NoRule, "azworkspace-back-no-rule"), (MailboxSays::Password, "azworkspace-back-password"), (MailboxSays::Down, "azworkspace-sync-code-jmap-down")] {
        assert_eq!(back(GoOn::Yes, vec![stopped(No::Mailbox(says), Left::Changed)]).0, Err(words.to_string()));
    }
    let upgrade = Ended::No(azlin_root::No::Drive(No::Mailbox(MailboxSays::Upgrading)));
    assert_eq!(back(GoOn::Yes, vec![upgrade]).0, Err("azworkspace-mail-program-upgrading".to_string()));
    let stands = done(Done::Back(azlin_root::drive::Back { restored: 2, present: 0, failed: 0, copying: Again::Stands }));
    assert_eq!(back(GoOn::Yes, vec![stands]).0, Err("azworkspace-back-not-started".to_string()));
}
