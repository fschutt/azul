//! The uploader against a bucket in memory: upload, read back, ack, and what goes wrong.

use std::{fs, path::PathBuf, time::SystemTime};

use azlin_drop::handover::{ack_file, err_file, object_key, sha256_hex, Ack, ErrNote};
use azul_storage::{AzlinError, DriveError, ServiceError};
use serde_json::json;

use crate::{
    link::DriveLink,
    mem_drive_tests::{Also, MemOpener},
    status,
    testdir::TestDir,
    time::FixedClock,
    upload::{Opener, PassReport, Paths, S3Opener, Uploader, MAX_FILES_PER_PASS},
};

const T0: u64 = 1_765_300_000;

struct Harness {
    dir: TestDir,
    opener: MemOpener,
    clock: FixedClock,
    uploader: Uploader,
    paths: Paths,
}

fn name(n: u8) -> String {
    format!("{n:02x}").repeat(16)
}

fn link_json(extra: serde_json::Value) -> String {
    let mut link = json!({
        "version": 1, "drive": "d_1234", "endpoint": "https://storage.example.org", "region": "auto", "bucket": "d-1234", "path_style": true,
        "credentials": { "access_key_id": "AKID1", "secret_access_key": "secret" },
        "drop": { "suite": 5, "key_id": "00", "public": "AA" },
    });
    if let (Some(base), Some(more)) = (link.as_object_mut(), extra.as_object()) {
        for (k, v) in more {
            base.insert(k.clone(), v.clone());
        }
    }
    link.to_string()
}

fn harness() -> Harness {
    let dir = TestDir::new("upload");
    let paths = Paths {
        link: dir.join("drive.json"),
        spool: dir.join("spool"),
        state: dir.join("state"),
    };
    fs::write(&paths.link, link_json(json!({}))).unwrap();
    fs::create_dir_all(&paths.spool).unwrap();
    let opener = MemOpener::default();
    let clock = FixedClock::new(T0);
    let uploader = Uploader::new(
        paths.clone(),
        Box::new(clock.clone()),
        Box::new(opener.clone()),
    );
    Harness {
        dir,
        opener,
        clock,
        uploader,
        paths,
    }
}

impl Harness {
    fn sealed(&self, n: u8, bytes: &[u8]) -> String {
        let name = name(n);
        fs::write(self.paths.spool.join(format!("{name}.azx")), bytes).unwrap();
        name
    }

    fn ack(&self, name: &str) -> Option<Ack> {
        fs::read(self.paths.spool.join(ack_file(name)))
            .ok()
            .map(|b| Ack::parse(&b).unwrap())
    }

    fn note(&self, name: &str) -> Option<ErrNote> {
        fs::read(self.paths.spool.join(err_file(name)))
            .ok()
            .map(|b| ErrNote::parse(&b).unwrap())
    }

    fn pass(&mut self) -> PassReport {
        self.uploader.pass()
    }

    fn status(&self) -> status::Status {
        status::read(&self.paths.state).unwrap()
    }
}

fn payload(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + 7) as u8).collect()
}

#[test]
fn a_sealed_file_is_uploaded_read_back_and_acked_and_stays_in_the_spool() {
    let mut h = harness();
    let bytes = payload(5000);
    let name = h.sealed(1, &bytes);
    let report = h.pass();
    assert_eq!(
        (report.uploaded, report.acked, report.failed),
        (1, 1, 0),
        "{report:?}"
    );
    let ack = h.ack(&name).expect("an ack");
    assert_eq!(
        (ack.object.as_str(), ack.size, ack.sha256.as_str()),
        (
            object_key(&name).unwrap().as_str(),
            5000,
            sha256_hex(&bytes).as_str()
        )
    );
    assert_eq!(
        h.opener.drive.with(|s| s.objects.get(&ack.object).cloned()),
        Some(bytes.clone())
    );
    assert!(
        h.paths.spool.join(format!("{name}.azx")).exists(),
        "azdrive never deletes a sealed file"
    );
    let status = h.status();
    assert_eq!(
        (
            status.state.as_str(),
            status.pending_files,
            status.acked,
            status.uploaded
        ),
        ("running", 0, 1, 1)
    );
    assert_eq!(h.pass().uploaded, 0, "a file with an ack is done");
    assert_eq!(h.opener.drive.with(|s| s.puts), 1);
}

#[test]
fn a_big_file_is_read_back_in_pieces() {
    let mut h = harness();
    let bytes = payload(8 * 1024 * 1024 + 1000);
    let name = h.sealed(2, &bytes);
    let report = h.pass();
    assert_eq!(report.acked, 1, "{report:?}");
    assert_eq!(h.opener.drive.with(|s| s.range_reads), 2);
    assert_eq!(h.ack(&name).unwrap().sha256, sha256_hex(&bytes));
}

#[test]
fn only_sealed_files_of_the_right_name_are_uploaded() {
    let mut h = harness();
    h.sealed(3, b"one one one");
    fs::write(h.paths.spool.join("notes.txt"), "x").unwrap();
    fs::write(h.paths.spool.join("ZZ.azx"), "x").unwrap();
    fs::write(h.paths.spool.join(format!("{}.azx", "ab".repeat(15))), "x").unwrap();
    fs::write(h.paths.spool.join(format!("{}.ack", name(9))), "{}").unwrap();
    let report = h.pass();
    assert_eq!(report.uploaded, 1, "{report:?}");
    assert_eq!(h.opener.drive.with(|s| s.objects.len()), 1);
}

#[test]
fn a_read_back_that_differs_is_no_ack_and_is_tried_again_later() {
    let mut h = harness();
    let bytes = payload(3000);
    let name = h.sealed(4, &bytes);
    h.opener.drive.with(|s| s.faults.corrupt_reads = true);
    let report = h.pass();
    assert_eq!((report.acked, report.failed), (0, 1));
    assert_eq!(report.errors, vec!["readback-mismatch".to_string()]);
    assert!(h.ack(&name).is_none());
    let note = h.note(&name).unwrap();
    assert_eq!(
        (note.code.as_str(), note.tries, note.at),
        ("readback-mismatch", 1, T0)
    );
    assert_eq!(h.status().failed_files, 1);
    // The backoff holds the next try back.
    h.pass();
    assert_eq!(h.opener.drive.with(|s| s.puts), 1);
    h.opener.drive.with(|s| s.faults.corrupt_reads = false);
    h.clock.advance(11);
    let report = h.pass();
    assert_eq!(report.acked, 1, "{report:?}");
    assert_eq!(h.opener.drive.with(|s| s.puts), 1, "what is there is compared, not written over");
    assert!(h.note(&name).is_none(), "the note goes with the success");
    assert_eq!(h.ack(&name).unwrap().sha256, sha256_hex(&bytes));
}

#[test]
fn an_object_of_another_size_is_no_ack() {
    let mut h = harness();
    let name = h.sealed(5, &payload(100));
    h.opener.drive.with(|s| s.faults.short_head = true);
    let report = h.pass();
    assert_eq!(report.errors, vec!["readback-size".to_string()]);
    assert!(h.ack(&name).is_none());
}

#[test]
fn a_storage_that_does_not_answer_stops_the_pass_and_is_remembered() {
    let mut h = harness();
    let names: Vec<String> = (10..13)
        .map(|n| h.sealed(n, &payload(200 + usize::from(n))))
        .collect();
    h.opener
        .drive
        .with(|s| s.faults.put = Some(DriveError::Transport("connection refused".to_string())));
    let report = h.pass();
    assert!(report.down, "{report:?}");
    assert_eq!(report.errors, vec!["storage-down".to_string()]);
    assert_eq!(
        h.opener.drive.with(|s| s.puts),
        1,
        "the pass stops at the first file"
    );
    assert_eq!(h.uploader.poll, 60);
    let status = h.status();
    assert_eq!(
        (status.unreachable_since, status.pending_files),
        (Some(T0), 3)
    );
    assert_eq!(h.note(&names[0]).unwrap().code, "storage-down");
    h.clock.advance(100);
    h.opener.drive.with(|s| s.faults.put = None);
    let report = h.pass();
    assert_eq!((report.acked, report.down), (3, false), "{report:?}");
    assert_eq!(h.status().unreachable_since, None);
    assert_eq!(h.uploader.poll, 20);
    assert!(names
        .iter()
        .all(|n| h.ack(n).is_some() && h.note(n).is_none()));
}

#[test]
fn a_refusal_and_a_full_drive_stop_the_pass_with_their_codes() {
    let mut h = harness();
    h.sealed(20, &payload(300));
    h.sealed(21, &payload(301));
    let denied = ServiceError {
        status: 403,
        code: "AccessDenied".to_string(),
        ..ServiceError::default()
    };
    h.opener
        .drive
        .with(|s| s.faults.put = Some(DriveError::service(denied)));
    let report = h.pass();
    assert_eq!(
        (report.errors.clone(), report.down),
        (vec!["storage-denied".to_string()], false)
    );
    assert_eq!(h.opener.drive.with(|s| s.puts), 1);
    let full = ServiceError {
        status: 403,
        azlin_error: Some(AzlinError::QuotaExceeded),
        ..ServiceError::default()
    };
    h.opener
        .drive
        .with(|s| s.faults.put = Some(DriveError::service(full)));
    assert_eq!(h.pass().errors, vec!["storage-full".to_string()]);
    let unavailable = ServiceError {
        status: 503,
        ..ServiceError::default()
    };
    h.opener
        .drive
        .with(|s| s.faults.put = Some(DriveError::service(unavailable)));
    let report = h.pass();
    assert_eq!(
        (report.errors, report.down),
        (vec!["storage-down".to_string()], true)
    );
}

#[test]
fn a_file_that_is_too_small_or_too_big_gets_a_note_and_the_next_file_goes_on() {
    let mut h = harness();
    let empty = h.sealed(30, b"");
    let big = name(31);
    let file = fs::File::create(h.paths.spool.join(format!("{big}.azx"))).unwrap();
    file.set_len(azlin_drop::seal::MAX_SEALED as u64 + 1)
        .unwrap();
    drop(file);
    let fine = h.sealed(32, &payload(400));
    let report = h.pass();
    assert_eq!((report.acked, report.failed), (1, 2), "{report:?}");
    assert_eq!(h.note(&empty).unwrap().code, "file-empty");
    assert_eq!(h.note(&big).unwrap().code, "file-too-large");
    assert!(h.ack(&fine).is_some());
    assert_eq!(h.opener.drive.with(|s| s.puts), 1);
}

#[test]
fn a_link_that_is_missing_or_wrong_makes_the_program_wait_and_it_goes_on_with_a_good_one() {
    let mut h = harness();
    let name = h.sealed(40, &payload(250));
    let good = fs::read(&h.paths.link).unwrap();
    fs::remove_file(&h.paths.link).unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("link-missing"));
    assert_eq!(h.status().state, "waiting");
    for (text, code) in [
        ("{", "link-bad:json"),
        (
            r#"{"version":2,"endpoint":"https://x.example","bucket":"b","credentials":{"access_key_id":"a","secret_access_key":"b"}}"#,
            "link-bad:version",
        ),
        (
            r#"{"version":1,"endpoint":"http://example.org","bucket":"b","credentials":{"access_key_id":"a","secret_access_key":"b"}}"#,
            "link-bad:endpoint",
        ),
        // example.org is the host of this one, and `localhost` a user name
        (
            r#"{"version":1,"endpoint":"http://localhost:9000@example.org","bucket":"b","credentials":{"access_key_id":"a","secret_access_key":"b"}}"#,
            "link-bad:endpoint",
        ),
        (
            r#"{"version":1,"endpoint":"https://x.example","bucket":"","credentials":{"access_key_id":"a","secret_access_key":"b"}}"#,
            "link-bad:bucket",
        ),
        (
            r#"{"version":1,"endpoint":"https://x.example","bucket":"b"}"#,
            "link-bad:credentials",
        ),
    ] {
        fs::write(&h.paths.link, text).unwrap();
        assert_eq!(h.pass().waiting.as_deref(), Some(code), "{text}");
    }
    assert_eq!(h.opener.drive.with(|s| s.puts), 0);
    fs::write(&h.paths.link, good).unwrap();
    let report = h.pass();
    assert_eq!((report.waiting, report.acked), (None, 1));
    assert!(h.ack(&name).is_some());
    assert_eq!(h.status().state, "running");
}

#[test]
fn credentials_that_ran_out_wait_and_a_new_credentials_file_is_read_before_every_pass() {
    let mut h = harness();
    let name = h.sealed(50, &payload(260));
    fs::write(
        &h.paths.link,
        link_json(json!({ "credentials": null, "credentials_expire": T0 })),
    )
    .unwrap();
    assert_eq!(
        h.pass().waiting.as_deref(),
        Some("link-bad:credentials"),
        "no credentials at all"
    );
    let creds_path: PathBuf = h.dir.join("drive.credentials.json");
    fs::write(
        &h.paths.link,
        link_json(json!({ "credentials": null, "credentials_file": creds_path.to_string_lossy() })),
    )
    .unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("credentials-missing"));
    fs::write(
        &creds_path,
        json!({ "access_key_id": "OLD", "secret_access_key": "s", "expire": T0 }).to_string(),
    )
    .unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("credentials-expired"));
    assert_eq!(h.opener.drive.with(|s| s.puts), 0);
    fs::write(&creds_path, json!({ "access_key_id": "NEW1", "secret_access_key": "s", "session_token": "t", "expire": T0 + 43_200 }).to_string()).unwrap();
    let report = h.pass();
    assert_eq!((report.waiting, report.acked), (None, 1));
    assert_eq!(h.status().credentials_expire, Some(T0 + 43_200));
    let next = h.sealed(51, &payload(270));
    fs::write(
        &creds_path,
        json!({ "access_key_id": "NEW2", "secret_access_key": "s", "expire": T0 + 86_400 })
            .to_string(),
    )
    .unwrap();
    h.pass();
    assert!(h.ack(&next).is_some() && h.ack(&name).is_some());
    assert_eq!(
        h.opener.keys.lock().unwrap().clone(),
        vec!["NEW1".to_string(), "NEW2".to_string()]
    );
    // The time the link says (`credentials_expire`) counts when the file does not say one.
    fs::write(
        &h.paths.link,
        link_json(json!({ "credentials_expire": T0 - 1 })),
    )
    .unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("credentials-expired"));
}

#[test]
fn the_status_says_what_waits_and_for_how_long() {
    let mut h = harness();
    h.opener
        .drive
        .with(|s| s.faults.put = Some(DriveError::Transport("down".to_string())));
    h.sealed(60, &payload(1000));
    h.sealed(61, &payload(500));
    h.pass();
    let real_now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    h.clock.set(real_now + 90);
    h.pass();
    let status = h.status();
    assert_eq!(
        (
            status.pending_files,
            status.pending_bytes,
            status.drive.as_str()
        ),
        (2, 1500, "d_1234")
    );
    assert!(
        status
            .oldest_pending_age
            .is_some_and(|age| (89..=120).contains(&age)),
        "{status:?}"
    );
    assert_eq!(status.last_error.as_deref(), Some("storage-down"));
}

#[test]
fn temp_files_of_a_crash_are_swept_when_a_day_old_and_a_pass_looks_at_most_so_many_files() {
    let mut h = harness();
    let temp = h.paths.spool.join(".tmp-leftover");
    fs::write(&temp, "x").unwrap();
    h.pass();
    assert!(temp.exists(), "young");
    let real_now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    h.clock.set(real_now + 2 * 86_400);
    h.pass();
    assert!(!temp.exists(), "a day old");
    // the limit is a constant: the compiler checks it
    const { assert!(MAX_FILES_PER_PASS >= 100) };
}

/// A key that can only add: nothing is read, and the ETag of the answer proves the bytes.
#[test]
fn a_key_that_can_only_add_is_enough() {
    let mut h = harness();
    h.opener.drive.with(|s| s.faults.add_only = true);
    let bytes = payload(5000);
    let name = h.sealed(70, &bytes);
    let report = h.pass();
    assert_eq!((report.acked, report.errors.len()), (1, 0), "{report:?}");
    assert_eq!(h.opener.drive.with(|s| s.range_reads), 0);
    assert_eq!(h.ack(&name).unwrap().sha256, sha256_hex(&bytes));
}

/// A storage that names objects by something else proves nothing: no ack, so nothing is deleted from the
/// mail server.
#[test]
fn an_answer_that_proves_nothing_is_no_ack_when_the_key_cannot_read() {
    let mut h = harness();
    h.opener.drive.with(|s| {
        s.faults.add_only = true;
        s.faults.other_etag = true;
    });
    let name = h.sealed(71, &payload(300));
    let report = h.pass();
    assert_eq!(report.errors, vec!["readback-denied".to_string()]);
    assert!(h.ack(&name).is_none());
    // with the right to read it is compared
    h.opener.drive.with(|s| s.faults.add_only = false);
    let report = h.pass();
    assert_eq!(report.acked, 1, "{report:?}");
}

/// The upload went through and its answer was lost. With a key that reads, the object is compared. With one
/// that only adds it cannot be: the deliver side is told to seal the message again under a new name.
#[test]
fn a_lost_answer_ends_in_an_ack_or_in_a_new_name() {
    let mut h = harness();
    let name = h.sealed(72, &payload(300));
    h.opener.drive.with(|s| s.faults.lose_answer = true);
    assert!(h.pass().down);
    assert_eq!(h.pass().acked, 1);
    assert!(h.ack(&name).is_some());

    let other = h.sealed(73, &payload(301));
    h.opener.drive.with(|s| {
        s.faults.lose_answer = true;
        s.faults.add_only = true;
    });
    assert!(h.pass().down);
    let report = h.pass();
    assert_eq!((report.acked, report.failed), (0, 1), "{report:?}");
    assert_eq!(h.note(&other).unwrap().code, "object-taken");
}

/// Somebody put another object under the name first: it is not written over and not taken for ours.
#[test]
fn an_object_of_somebody_else_is_never_acked_or_written_over() {
    let mut h = harness();
    let name = h.sealed(74, &payload(300));
    let key = object_key(&name).unwrap();
    let foreign = payload(299);
    h.opener.drive.with(|s| s.objects.insert(key.clone(), foreign.clone()));
    let report = h.pass();
    assert_eq!((report.acked, report.errors), (0, vec!["object-taken".to_string()]));
    assert_eq!(h.opener.drive.with(|s| s.objects.get(&key).cloned()), Some(foreign));
}

#[test]
fn the_check_says_how_far_the_key_reaches() {
    let h = harness();
    let online = |h: &Harness| crate::check::check(&h.paths, None, T0, Some(&h.opener));
    let report = online(&h);
    assert_eq!(report.info.last().map(String::as_str), Some("KEY_REACH=wide"), "{report:?}");
    h.opener.drive.with(|s| s.faults.narrow = true);
    let report = online(&h);
    assert_eq!(report.info.last().map(String::as_str), Some("KEY_REACH=drop"), "{report:?}");
    h.opener.drive.with(|s| s.faults.add_only = true);
    let report = online(&h);
    assert_eq!((report.info.last().map(String::as_str), report.exit_code()), (Some("KEY_REACH=drop"), 0));
    // a key that is no key at all: it may neither look nor add
    h.opener.drive.with(|s| {
        s.faults.put = Some(DriveError::service(ServiceError { status: 403, code: "InvalidAccessKeyId".to_string(), ..ServiceError::default() }));
    });
    let report = online(&h);
    assert_eq!((report.drift.clone(), report.exit_code()), (vec!["storage-denied".to_string()], 2), "{report:?}");
}

/// A key that somebody gave one right too many by hand: each of them is found, also where the storage hides
/// what is not there from a key that may not list.
#[test]
fn one_right_too_many_is_found() {
    let h = harness();
    h.opener.drive.with(|s| {
        s.objects.insert(".azlin/keys/_drop-hybrid.key".to_string(), vec![1]);
        s.faults.add_only = true;
    });
    let reach = |h: &Harness| crate::check::check(&h.paths, None, T0, Some(&h.opener)).info.last().cloned().unwrap_or_default();
    assert_eq!(reach(&h), "KEY_REACH=drop");
    for also in [Also::ReadsUnlisted, Also::WritesEverywhere, Also::Deletes(""), Also::Deletes(".azlin/drop/"), Also::Deletes("mail/"), Also::Lists(""), Also::Lists("mail/"), Also::Lists(".azlin/")] {
        h.opener.drive.with(|s| s.faults.also = Some(also));
        assert_eq!(reach(&h), "KEY_REACH=wide", "{also:?}");
    }
}

/// A bucket whose answers prove nothing (S3 with SSE-KMS): the check says so before the first copy, and a file
/// that went up all the same is not sealed and sent again and again.
#[test]
fn a_storage_without_a_proof_is_named_and_does_not_fill_up() {
    let mut h = harness();
    h.opener.drive.with(|s| {
        s.faults.add_only = true;
        s.faults.other_etag = true;
    });
    let report = crate::check::check(&h.paths, None, T0, Some(&h.opener));
    assert_eq!((report.drift.clone(), report.exit_code()), (vec!["etag-unproven".to_string()], 2), "{report:?}");
    let name = h.sealed(81, &payload(300));
    for turn in 1..=4u64 {
        let report = h.pass();
        assert_eq!((report.acked, report.errors), (0, vec!["readback-denied".to_string()]));
        assert_eq!(h.note(&name).unwrap().code, "readback-denied", "never `object-taken`: that would seal it again");
        h.clock.set(T0 + turn * 4000);
    }
    assert_eq!(h.opener.drive.with(|s| s.objects.len()), 1);
    // a key that may read its own copies back proves them by itself
    h.opener.drive.with(|s| {
        s.faults.add_only = false;
        s.faults.narrow = true;
    });
    assert_eq!(crate::check::check(&h.paths, None, T0, Some(&h.opener)).info.last().map(String::as_str), Some("KEY_REACH=drop"));
    assert_eq!(h.pass().acked, 1);
}

/// A new key is tried from its own file. The one in use is not looked at.
#[test]
fn a_key_is_tried_from_its_own_file() {
    let h = harness();
    let file = h.paths.state.with_file_name("new-key");
    let look = |h: &Harness| crate::check::check(&h.paths, Some(&file), T0, Some(&h.opener));
    assert_eq!(look(&h).drift, vec!["credentials-missing".to_string()], "not the key of the link");
    std::fs::write(&file, r#"{"access_key_id":"AZKNEW","secret_access_key":"s"}"#).unwrap();
    assert_eq!(look(&h).exit_code(), 0);
    assert_eq!(h.opener.keys.lock().unwrap().last().map(String::as_str), Some("AZKNEW"));
}

/// The bucket proved nothing for a while and does again. The file from that time gets a new name, and it did not
/// hold up the ones behind it.
#[test]
fn a_file_without_a_proof_stops_no_other_and_is_sealed_again_when_the_storage_proves() {
    let mut h = harness();
    h.opener.drive.with(|s| {
        s.faults.add_only = true;
        s.faults.other_etag = true;
    });
    let first = h.sealed(1, &payload(300));
    assert_eq!(h.pass().errors, vec!["readback-denied".to_string()]);
    let second = h.sealed(2, &payload(301));
    h.opener.drive.with(|s| s.faults.other_etag = false);
    let report = h.pass();
    assert_eq!((report.acked, report.errors), (1, vec!["readback-denied".to_string()]));
    assert!(h.ack(&second).is_some());
    h.clock.set(T0 + 4000);
    h.pass();
    assert_eq!(h.note(&first).unwrap().code, "object-taken");
}

/// A storage without conditional writes says so; it is not "unreachable".
#[test]
fn a_storage_that_does_not_know_the_condition_is_named() {
    let mut h = harness();
    h.sealed(1, &payload(300));
    h.opener.drive.with(|s| s.faults.put = Some(DriveError::service(ServiceError { status: 501, code: "NotImplemented".to_string(), ..ServiceError::default() })));
    let report = h.pass();
    assert_eq!((report.errors, report.down), (vec!["storage-unsupported".to_string()], false));
}

/// While the person's list of blocked authorities cannot be read every connection is refused here: the storage is not down.
#[test]
fn a_list_that_cannot_be_read_has_its_own_code() {
    azlin_trust::testing::follows_the_shared_config(module_path!(), "a_list_that_cannot_be_read_has_its_own_code", || {
        let dir = TestDir::new("upload-trust");
        let open = |endpoint: &str| {
            let link = DriveLink::parse(link_json(json!({ "endpoint": endpoint })).as_bytes()).unwrap();
            let (credentials, _) = link.credentials(T0).unwrap();
            S3Opener::default().open(&link, credentials, &dir.join("resume")).err()
        };
        assert_eq!(open("http://127.0.0.1:9000"), None, "without TLS nobody has to be believed");
        match open("https://storage.example.org") {
            None => true,
            Some(code) => {
                assert_eq!(code, "trust-unreadable");
                false
            }
        }
    });
}

/// What the deliver side can put into the folder, once somebody took it over. The two sides are two users: a file beside the
/// spool stands for one that only the sync side may read or write, for example the key of the storage.
#[cfg(unix)]
mod planted {
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    use azlin_drop::handover::{ack_file, err_file};

    use super::{harness, name, payload, Harness};

    const OWN: &str = "only for the sync side";

    fn own(h: &Harness) -> PathBuf {
        let own = h.dir.join("own");
        fs::write(&own, OWN).unwrap();
        own
    }

    fn is_plain(h: &Harness, file: &str) -> bool {
        fs::symlink_metadata(h.paths.spool.join(file)).is_ok_and(|meta| meta.is_file())
    }

    #[test]
    fn a_link_in_the_place_of_a_sealed_file_is_not_uploaded() {
        let mut h = harness();
        let own = own(&h);
        let bad = name(1);
        symlink(&own, h.paths.spool.join(format!("{bad}.azx"))).unwrap();
        let good = h.sealed(2, &payload(300));
        let report = h.pass();
        assert_eq!((report.uploaded, report.failed), (1, 1), "{report:?}");
        let sent = h.opener.drive.with(|s| s.objects.values().cloned().collect::<Vec<_>>());
        assert_eq!(sent, vec![payload(300)], "the file behind the link went to the drive");
        assert_eq!(h.note(&bad).unwrap().code, "spool-read");
        assert!(h.ack(&bad).is_none() && h.ack(&good).is_some());
        let status = h.status();
        assert_eq!((status.pending_files, status.pending_bytes), (1, 0), "the size of the file behind the link is not told");
    }

    /// The note of a file that cannot go up (it is empty) and the ack of one that can. Before, the names of both were known
    /// to the other side, which could put a link there first.
    #[test]
    fn no_note_and_no_ack_is_written_through_a_link() {
        let mut h = harness();
        let own = own(&h);
        let empty = h.sealed(1, b"");
        let fine = h.sealed(2, &payload(300));
        symlink(&own, h.paths.spool.join(err_file(&empty))).unwrap();
        symlink(&own, h.paths.spool.join(format!(".tmp-{}", ack_file(&fine)))).unwrap();
        let report = h.pass();
        assert_eq!((report.uploaded, report.failed), (1, 1), "{report:?}");
        assert_eq!(fs::read_to_string(&own).unwrap(), OWN, "written through a link");
        assert!(is_plain(&h, &err_file(&empty)), "the note took the place of the link");
        assert!(is_plain(&h, &ack_file(&fine)));
        assert_eq!(h.note(&empty).unwrap().code, "file-empty");
        assert_eq!(h.ack(&fine).unwrap().size, 300);
    }

    #[test]
    fn a_pipe_in_the_place_of_a_sealed_file_does_not_stop_the_pass() {
        let mut h = harness();
        let pipe = h.paths.spool.join(format!("{}.azx", name(1)));
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let good = h.sealed(2, &payload(300));
        assert_eq!(h.pass().uploaded, 1);
        assert!(h.ack(&good).is_some());
    }
}
