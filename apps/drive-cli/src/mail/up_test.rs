//! The uploader against a storage in memory: what goes up and in which order, the ack, and what goes wrong.

use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

use azlin_deliver::proof::NewestMap;
use azlin_drop::handover::{err_file, ErrNote};
use azlin_regbase::DropId;

use super::*;
use crate::{
    mail::test_storage::{bytes, Piece, Server, DOWN, SPACE},
    time::FixedClock,
};

const T0: u64 = 1_765_300_000;

struct Sync {
    server: Server,
    clock: FixedClock,
    uploader: Uploader,
}

fn sync() -> Sync {
    let server = Server::new("mail-up");
    let clock = FixedClock::new(T0);
    let uploader = Uploader::new(server.paths.clone(), Box::new(clock.clone()), Box::new(server.storage.clone()));
    Sync { server, clock, uploader }
}

impl Sync {
    fn pass(&mut self) -> PassReport {
        self.uploader.pass()
    }

    fn status(&self) -> Status {
        status::read(&self.server.paths.state).unwrap()
    }

    fn note(&self, name: &str) -> Option<ErrNote> {
        let bytes = fs::read(self.server.paths.spool.join(err_file(name))).ok()?;
        Some(ErrNote::parse(&bytes).unwrap())
    }

    fn asked(&self) -> Vec<String> {
        self.server.storage.with(|s| std::mem::take(&mut s.asked))
    }
}

fn errors(report: &PassReport) -> Vec<&str> {
    report.errors.iter().map(String::as_str).collect()
}

/// The time of the files that a test has just written is the one of this computer.
fn time_of_the_files() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

#[test]
fn a_sealed_file_goes_up_and_the_sealing_side_believes_the_ack() {
    let mut s = sync();
    let sealed = bytes(5000);
    let name = s.server.mail(1, &sealed);
    let report = s.pass();
    assert_eq!((report.acked, report.failed, errors(&report)), (1, 0, vec![]));
    assert!(s.server.file(&name).exists(), "this side never deletes a sealed file");
    let status = s.status();
    assert_eq!((status.state.as_str(), status.pending_files, status.acked), ("running", 0, 1));
    assert_eq!(status.space, SPACE.to_string());

    // The other side reads the ack with its own eyes.
    let paper = s.server.spool().read_ack(&name).unwrap().expect("an ack");
    let place = s.server.storage.place();
    let state = s.server.dir.join("deliver");
    fs::create_dir(&state).unwrap();
    let drop: DropId = name.parse().unwrap();
    let mut newest = NewestMap::open(&state, &place).unwrap();
    assert!(newest.stored(&place, (drop, pack_name(&sealed)), &paper).is_ok());
    assert!(newest.stored(&place, (drop, pack_name(b"another mail")), &paper).is_err());

    assert_eq!(s.pass().acked, 0, "a file with an ack is done");
    assert_eq!(s.asked(), vec![name]);
}

#[test]
fn only_files_with_the_name_of_a_drop_go_up() {
    let mut s = sync();
    let name = s.server.mail(3, b"one one one");
    let spool = &s.server.paths.spool;
    for other in ["notes.txt", "ZZ.azx", &format!("{}.azx", "ab".repeat(15)), &format!("{}.ack", "09".repeat(16))] {
        fs::write(spool.join(other), "x").unwrap();
    }
    assert_eq!(s.pass().acked, 1);
    assert_eq!(s.asked(), vec![name]);
}

/// The storage takes a later piece only when the first one is there. The names are drawn, so the first piece can be the last by its
/// name.
#[test]
fn the_first_piece_of_a_mail_goes_first() {
    let mut s = sync();
    let first = s.server.piece(9, &bytes(900), Piece::First);
    let second = s.server.piece(1, &bytes(901), Piece::Behind(&first));
    let third = s.server.piece(2, &bytes(902), Piece::Behind(&first));
    let report = s.pass();
    assert_eq!((report.acked, errors(&report)), (3, vec![]));
    assert_eq!(s.asked(), vec![first, second, third]);
}

#[test]
fn a_later_piece_waits_until_its_first_one_is_done() {
    let mut s = sync();
    let first = s.server.piece(9, &bytes(900), Piece::First);
    let second = s.server.piece(1, &bytes(901), Piece::Behind(&first));
    s.server.storage.with(|s| s.signs = vec![1]);
    let report = s.pass();
    assert_eq!((report.acked, errors(&report)), (0, vec!["too-few-receipts"]));
    assert_eq!(s.asked(), vec![first.clone()]);
    assert_eq!(s.note(&second), None, "nothing is wrong with it");
    s.server.storage.with(|s| s.signs = vec![1, 2, 3]);
    s.clock.advance(3600);
    assert_eq!(s.pass().acked, 2);
    assert_eq!(s.asked(), vec![first, second]);
}

/// Somebody has deleted the half mail in the storage. After some tries the sealing side hears that it has to seal the mail again.
#[test]
fn a_piece_whose_first_one_is_gone_from_the_storage_is_sealed_again() {
    let mut s = sync();
    let gone = "ee".repeat(16);
    let piece = s.server.piece(1, &bytes(901), Piece::Behind(&gone));
    for _ in 0..TRIES_WITHOUT_FIRST {
        assert_eq!(errors(&s.pass()), vec!["first-missing"]);
        assert_eq!(s.note(&piece).unwrap().code, "first-missing");
        s.clock.advance(MAX_BACKOFF_SECONDS);
    }
    s.pass();
    assert_eq!(s.note(&piece).unwrap().code, OBJECT_TAKEN);
    assert!(!s.server.has_ack(&piece));
}

/// One server has signed, and the map asks for two. The mail stays where it is, and the same question is asked again later.
#[test]
fn too_few_receipts_are_no_ack() {
    let mut s = sync();
    let name = s.server.mail(4, &bytes(300));
    s.server.storage.with(|s| s.signs = vec![2]);
    let report = s.pass();
    assert_eq!((report.acked, report.failed, errors(&report)), (0, 1, vec!["too-few-receipts"]));
    assert!(!s.server.has_ack(&name));
    let note = s.note(&name).unwrap();
    assert_eq!((note.code.as_str(), note.tries, note.at), ("too-few-receipts", 1, T0));
    assert_eq!(s.status().failed_files, 1);
    // not at once: the next try has its time
    s.pass();
    assert_eq!(s.asked().len(), 1);
    s.server.storage.with(|s| s.signs = vec![2, 3]);
    s.clock.advance(11);
    assert_eq!(s.pass().acked, 1);
    assert!(s.server.has_ack(&name));
    assert_eq!(s.note(&name), None, "the note goes with the success");
}

#[test]
fn a_storage_that_does_not_answer_stops_the_pass_and_is_remembered() {
    let mut s = sync();
    let names = [10, 11, 12].map(|n| s.server.mail(n, &bytes(200 + usize::from(n))));
    s.server.storage.with(|s| s.fails = Some(DOWN));
    let report = s.pass();
    assert!(report.down);
    assert_eq!(errors(&report), vec!["storage-down"]);
    assert_eq!(s.asked().len(), 1, "the pass stops at the first file");
    assert_eq!(s.uploader.poll, DOWN_POLL_SECONDS);
    let status = s.status();
    assert_eq!((status.unreachable_since, status.pending_files), (Some(T0), 3));
    assert_eq!(s.note(&names[0]).unwrap().code, "storage-down");
    s.clock.advance(100);
    s.server.storage.with(|s| s.fails = None);
    let report = s.pass();
    assert_eq!((report.acked, report.down), (3, false));
    assert_eq!(s.status().unreachable_since, None);
    assert_eq!(s.uploader.poll, POLL_SECONDS);
    assert!(names.iter().all(|name| s.server.has_ack(name) && s.note(name).is_none()));
}

/// The storage has the file, and its answer got lost. The same question once more brings the receipts.
#[test]
fn a_lost_answer_is_asked_for_again() {
    let mut s = sync();
    let name = s.server.mail(72, &bytes(300));
    s.server.storage.with(|s| s.loses_the_answer = true);
    assert!(s.pass().down);
    assert!(!s.server.has_ack(&name));
    assert_eq!(s.pass().acked, 1);
    assert_eq!(s.server.storage.with(|s| s.has.len()), 1);
}

/// A storage that refuses this server is opened anew at the next pass, with the key that lies there then.
#[test]
fn a_refusal_stops_the_pass_and_the_key_is_read_again() {
    let mut s = sync();
    s.server.mail(20, &bytes(300));
    s.server.mail(21, &bytes(301));
    let denied = Failure::new(Reach::Refused, "storage-denied");
    s.server.storage.with(|s| s.fails = Some(denied));
    let report = s.pass();
    assert_eq!((errors(&report), report.down), (vec!["storage-denied"], false));
    assert_eq!(s.asked().len(), 1);
    s.server.storage.with(|s| s.fails = None);
    assert_eq!(s.pass().acked, 2);
    assert_eq!(s.pass().acked, 0);
    assert_eq!(s.server.storage.with(|s| s.keys.len()), 2, "once at the start and once after the refusal");
}

#[test]
fn a_storage_without_room_stops_the_pass() {
    let mut s = sync();
    s.server.mail(20, &bytes(300));
    s.server.mail(21, &bytes(301));
    s.server.storage.with(|s| s.fails = Some(Failure::new(Reach::Full, "storage-full")));
    let report = s.pass();
    assert_eq!((errors(&report), report.down, s.asked().len()), (vec!["storage-full"], false, 1));
}

/// What the request itself says is no fault of one file, so the pass ends. Nothing is sealed again because of it.
#[test]
fn a_request_that_is_over_or_full_or_of_another_sender_is_named() {
    for (answer, code) in [
        (Handed::Over, "request-over"),
        (Handed::OtherSender, "other-sender"),
        (Handed::TooManyFiles, "request-full"),
        (Handed::TooManyBytes, "request-full"),
    ] {
        let mut s = sync();
        let names = [1, 2].map(|n| s.server.mail(n, &bytes(300)));
        s.server.storage.with(|s| s.answers = Some(answer.clone()));
        let report = s.pass();
        assert_eq!((errors(&report), report.acked), (vec![code], 0), "{answer:?}");
        assert_eq!(s.asked().len(), 1);
        assert!(names.iter().all(|name| !s.server.has_ack(name)));
    }
}

/// Somebody put another file under this name. The file goes up under a new name, which the sealing side gives it.
#[test]
fn a_name_that_somebody_else_has_is_no_ack() {
    let mut s = sync();
    let name = s.server.mail(74, &bytes(300));
    let behind = s.server.mail(75, &bytes(301));
    let other = pack_name(b"something else");
    s.server.storage.with(|s| s.has.insert(name.clone(), other));
    let report = s.pass();
    assert_eq!((report.acked, report.failed, errors(&report)), (1, 1, vec![OBJECT_TAKEN]));
    assert!(!s.server.has_ack(&name) && s.server.has_ack(&behind));
    assert_eq!(s.server.storage.with(|s| s.has[&name]), other);
}

/// The storage took the mail, the answer got lost, and the phone of the reader has filed the mail before it was sent again. The word of the storage is
/// no proof, so nothing is deleted. The mail gets a new name at once, and with it receipts.
#[test]
fn a_mail_that_a_device_took_out_before_it_was_proved_gets_a_new_name() {
    let mut s = sync();
    let name = s.server.mail(76, &bytes(300));
    s.server.storage.with(|s| s.loses_the_answer = true);
    assert!(s.pass().down);
    s.server.storage.with(|s| s.answers = Some(Handed::TakenOut));
    s.clock.advance(DOWN_POLL_SECONDS);
    let report = s.pass();
    assert_eq!((report.acked, report.failed, errors(&report)), (0, 1, vec![OBJECT_TAKEN]));
    assert!(!s.server.has_ack(&name));
    assert_eq!(s.note(&name).unwrap().code, OBJECT_TAKEN);
    assert_eq!(s.asked(), vec![name.clone(), name]);
}

/// Neither goes to the storage: the bytes are not those of the question, or there is no question.
#[test]
fn a_file_that_is_not_the_one_of_its_question_does_not_leave() {
    let mut s = sync();
    let changed = s.server.mail(30, &bytes(300));
    fs::write(s.server.file(&changed), bytes(301)).unwrap();
    let same_length = s.server.mail(31, &bytes(300));
    fs::write(s.server.file(&same_length), vec![1; 300]).unwrap();
    let no_question = s.server.mail(32, &bytes(300));
    fs::remove_file(s.server.ask(&no_question)).unwrap();
    let other_question = s.server.mail(33, &bytes(300));
    fs::copy(s.server.ask(&changed), s.server.ask(&other_question)).unwrap();
    let broken = s.server.mail(34, &bytes(300));
    fs::write(s.server.ask(&broken), "no question").unwrap();
    let too_long = s.server.mail(35, &bytes(300));
    fs::File::create(s.server.file(&too_long)).unwrap().set_len(ObjectLength::MOST + 1).unwrap();
    let fine = s.server.mail(36, &bytes(400));
    let report = s.pass();
    assert_eq!((report.acked, report.failed), (1, 6));
    assert_eq!(s.asked(), vec![fine]);
    for name in [changed, same_length, no_question, other_question, broken, too_long] {
        assert_eq!(s.note(&name).unwrap().code, FILE_CHANGED);
        assert!(!s.server.has_ack(&name));
    }
}

#[test]
fn a_link_that_is_missing_or_wrong_makes_the_program_wait_and_it_goes_on_with_a_good_one() {
    let mut s = sync();
    let name = s.server.mail(40, &bytes(250));
    let link = s.server.paths.link.clone();
    let good = fs::read(&link).unwrap();
    fs::remove_file(&link).unwrap();
    assert_eq!(s.pass().waiting.as_deref(), Some("link-missing"));
    fs::write(&link, "{").unwrap();
    assert_eq!(s.pass().waiting.as_deref(), Some("link-bad:json"));
    let status = s.status();
    assert_eq!((status.state.as_str(), status.pending_files, status.space.as_str()), ("waiting", 1, ""));
    assert!(s.asked().is_empty());
    fs::write(&link, good).unwrap();
    let report = s.pass();
    assert_eq!((report.waiting, report.acked), (None, 1));
    assert!(s.server.has_ack(&name));
    assert_eq!(s.status().state, "running");
}

#[test]
fn a_storage_that_cannot_be_opened_makes_the_program_wait() {
    let mut s = sync();
    s.server.mail(41, &bytes(250));
    s.server.storage.with(|s| s.shut = Some(Failure::new(Reach::Refused, "key-missing")));
    let report = s.pass();
    assert_eq!((report.waiting.as_deref(), report.down), (Some("key-missing"), false));
    s.server.storage.with(|s| s.shut = Some(DOWN));
    let report = s.pass();
    assert_eq!((report.waiting.as_deref(), report.down), (Some("storage-down"), true));
    assert_eq!(s.status().unreachable_since, Some(T0));
    s.server.storage.with(|s| s.shut = None);
    assert_eq!(s.pass().acked, 1);
    assert_eq!(s.status().unreachable_since, None);
}

/// Another link is another storage or another key. The one that is open is closed for it.
#[test]
fn another_link_opens_the_storage_anew() {
    let mut s = sync();
    s.pass();
    s.pass();
    let other = s.server.dir.join("other-key");
    fs::write(&s.server.paths.link, s.server.storage.link(&other).to_string()).unwrap();
    s.pass();
    let keys = s.server.storage.with(|s| s.keys.clone());
    assert_eq!(keys, vec![s.server.dir.join("key"), other]);
}

#[test]
fn the_status_says_what_waits_and_for_how_long() {
    let mut s = sync();
    s.server.storage.with(|s| s.fails = Some(DOWN));
    s.server.mail(60, &bytes(1000));
    s.server.mail(61, &bytes(500));
    s.clock.set(time_of_the_files() + 90);
    s.pass();
    let status = s.status();
    assert_eq!((status.pending_files, status.pending_bytes), (2, 1500));
    assert!(status.oldest_pending_age.is_some_and(|age| (89..=120).contains(&age)), "{status:?}");
    assert_eq!(status.last_error.as_deref(), Some("storage-down"));
}

#[test]
fn temp_files_of_a_crash_go_when_they_are_a_day_old() {
    let mut s = sync();
    let temp = s.server.paths.spool.join(".tmp-leftover");
    fs::write(&temp, "x").unwrap();
    s.pass();
    assert!(temp.exists(), "young");
    s.clock.set(time_of_the_files() + 2 * 86_400);
    s.pass();
    assert!(!temp.exists(), "a day old");
}

/// What the sealing side can put into the folder, once somebody took it over. The two sides are two users: a file beside the spool stands
/// for one that only this side may read or write, for example the key of the storage.
#[cfg(unix)]
mod planted {
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    use azlin_drop::handover::{ack_file, err_file, FILE_CHANGED};

    use super::{bytes, sync, Sync};

    const OWN: &str = "only for the program that uploads";

    fn own(s: &Sync) -> PathBuf {
        let own = s.server.dir.join("own");
        fs::write(&own, OWN).unwrap();
        own
    }

    #[test]
    fn a_link_in_the_place_of_a_file_is_not_read() {
        let mut s = sync();
        let own = own(&s);
        let sealed = s.server.mail(1, &bytes(300));
        fs::remove_file(s.server.file(&sealed)).unwrap();
        symlink(&own, s.server.file(&sealed)).unwrap();
        let question = s.server.mail(2, &bytes(300));
        fs::remove_file(s.server.ask(&question)).unwrap();
        symlink(&own, s.server.ask(&question)).unwrap();
        let good = s.server.mail(3, &bytes(300));
        let report = s.pass();
        assert_eq!((report.acked, report.failed), (1, 2));
        assert_eq!(s.asked(), vec![good], "the file behind the link went to the storage");
        for bad in [sealed, question] {
            assert_eq!(s.note(&bad).unwrap().code, FILE_CHANGED);
            assert!(!s.server.has_ack(&bad));
        }
        assert_eq!(s.status().pending_bytes, 300, "the size of the file behind the link is not told");
    }

    #[test]
    fn no_note_and_no_ack_is_written_through_a_link() {
        let mut s = sync();
        let own = own(&s);
        let spool = s.server.paths.spool.clone();
        let bad = s.server.mail(1, &bytes(300));
        fs::write(s.server.file(&bad), "changed").unwrap();
        symlink(&own, spool.join(err_file(&bad))).unwrap();
        let fine = s.server.mail(2, &bytes(300));
        symlink(&own, spool.join(format!(".tmp-{}", ack_file(&fine)))).unwrap();
        let report = s.pass();
        assert_eq!((report.acked, report.failed), (1, 1));
        assert_eq!(fs::read_to_string(&own).unwrap(), OWN, "written through a link");
        for file in [err_file(&bad), ack_file(&fine)] {
            assert!(fs::symlink_metadata(spool.join(&file)).unwrap().is_file(), "{file}");
        }
    }

    #[test]
    fn a_pipe_in_the_place_of_a_file_does_not_stop_the_pass() {
        let mut s = sync();
        let sealed = s.server.mail(1, &bytes(300));
        fs::remove_file(s.server.file(&sealed)).unwrap();
        azul_testroom::named_pipe(&s.server.file(&sealed));
        let question = s.server.mail(2, &bytes(300));
        fs::remove_file(s.server.ask(&question)).unwrap();
        azul_testroom::named_pipe(&s.server.ask(&question));
        let good = s.server.mail(3, &bytes(300));
        assert_eq!(s.pass().acked, 1);
        assert!(s.server.has_ack(&good));
    }
}
