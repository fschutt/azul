//! An unpaid Azlin drive's last months in AzDrive: the stage the bar says (grace, read-only,
//! locked, restore pending) with its exact days, what a locked drive still owes, the copy of a
//! read-only drive to this computer (files already there skipped, what is missing named, too
//! little room said before anything is copied), and the honest words in English and German.
//! No window.

use azcloud_kit::{
    azlin_contract::{ArchiveState, ArchiveWire, Rfc3339},
    DriveStatus,
};
use azul_storage::{
    cap::Cap, key::System, testing::TempDir, ByteRange, Drive, DriveError, ListPage, ListRequest,
    LocalDrive, ObjectInfo,
};

use azul_appkit::phrase::{Arg, Phrase};

use crate::archive::{
    decide, flush_due, folder_name_among, keep_due, landed_dir, months_needed, rescue_due,
    rescue_phrase, run_rescue, stage_of, stage_phrase, target_of, target_of_on, Rescue, RescueNote,
    RescueProblem, Stage, Step, Written, KEEP_EVERY,
};

/// A disk whose free space the test's system cannot tell.
const NO_PROBE: Cap<u64> = Cap::Unknown("no probe");

/// The argument `name` of `phrase` as text.
fn arg_text(phrase: &Phrase, name: &str) -> Option<String> {
    match phrase.get(name)? {
        Arg::Str(text) => Some(text.clone()),
        Arg::Int(n) => Some(n.to_string()),
        Arg::Word { fallback, .. } => Some(fallback.clone()),
    }
}

const DAY: u64 = 86_400;
/// 2026-07-01T00:00:00Z: the drive's last paid day.
const PAID: u64 = 1_782_864_000;

fn unpaid(read_only: bool) -> DriveStatus {
    DriveStatus {
        period_until: Some(PAID),
        read_only,
        ..DriveStatus::default()
    }
}

/// Locked 104 days after its last paid day, to be paid through three months after it.
fn locked(state: ArchiveState, proven: bool) -> ArchiveWire {
    ArchiveWire {
        state,
        locked_at: Rfc3339::from_unix(i64::try_from(PAID + 104 * DAY).unwrap()),
        pay_through: Rfc3339::from_unix(i64::try_from(PAID + 90 * DAY).unwrap()),
        proven,
    }
}

#[test]
fn an_unpaid_drive_is_in_grace_then_read_only_then_locked_with_its_days() {
    assert_eq!(stage_of(&unpaid(false), PAID - DAY), None, "paid");
    let grace = stage_of(&unpaid(false), PAID + DAY).expect("unpaid");
    assert_eq!(
        grace,
        Stage::Grace {
            period_until: PAID,
            read_only_at: PAID + 14 * DAY,
            locks_at: PAID + 104 * DAY,
        }
    );
    let read_only = stage_of(&unpaid(true), PAID + 20 * DAY).expect("read-only");
    assert_eq!(
        read_only,
        Stage::ReadOnly {
            period_until: PAID,
            locks_at: PAID + 104 * DAY,
        }
    );
    let status = DriveStatus {
        archive: Some(locked(ArchiveState::Locked, false)),
        ..unpaid(true)
    };
    let stage = stage_of(&status, PAID + 200 * DAY).expect("locked");
    assert_eq!(stage.name(), "locked");
    assert!(status.locked());
    // a banned drive has its own bar
    let banned = DriveStatus {
        ban: Some(azcloud_kit::Ban::default()),
        ..unpaid(true)
    };
    assert_eq!(stage_of(&banned, PAID + 20 * DAY), None);
}

/// AZ-P19: the bar of an unpaid drive followed this computer's clock: one a month behind hid the
/// bar of a drive that refuses every write, one far ahead showed a drive that still takes
/// writes as read-only. The token server's flag (read-only because a payment is due) says
/// read-only; the clock only decides whether the grace countdown shows yet.
#[test]
fn az_p19_the_server_not_the_clock_says_an_unpaid_drive_is_read_only() {
    let read_only = Stage::ReadOnly {
        period_until: PAID,
        locks_at: PAID + 104 * DAY,
    };
    // A clock a month behind the last paid day: the drive the server says is read-only is shown so.
    assert_eq!(
        stage_of(&unpaid(true), PAID - 30 * DAY),
        Some(read_only.clone())
    );
    assert_eq!(stage_of(&unpaid(true), PAID + 20 * DAY), Some(read_only));

    // A drive the server still lets write is in its grace, on any clock after the paid day: a
    // clock far ahead does not make it read-only (or, by the next look, locked).
    for days in [1, 20, 100, 400] {
        assert!(
            matches!(
                stage_of(&unpaid(false), PAID + days * DAY),
                Some(Stage::Grace { .. })
            ),
            "{days} days after the paid day"
        );
    }
    // Before the paid day it shows nothing: the drive is paid.
    assert_eq!(stage_of(&unpaid(false), PAID - DAY), None);

    // A drive that takes no writes for ANOTHER reason is no payment due: the stage is the grace
    // the clock gives it.
    let frozen = DriveStatus {
        read_only_why: Some(azcloud_kit::azlin_contract::ReadOnlyWhy::LockdownPending),
        ..unpaid(true)
    };
    assert_eq!(stage_of(&frozen, PAID - DAY), None);
    assert!(matches!(
        stage_of(&frozen, PAID + DAY),
        Some(Stage::Grace { .. })
    ));
}

#[test]
fn a_locked_drive_owes_three_months_of_thirty_days() {
    let wire = locked(ArchiveState::Locked, true);
    assert_eq!(months_needed(&wire, Some(PAID)), 3);
    assert_eq!(
        months_needed(&wire, Some(PAID + 60 * DAY)),
        1,
        "one month left"
    );
    assert_eq!(
        months_needed(&wire, Some(PAID + 90 * DAY)),
        0,
        "paid through"
    );
}

#[test]
fn the_bar_and_the_locked_page_say_what_happens_when_and_how_to_get_it_back() {
    let grace = stage_of(&unpaid(false), PAID + DAY).unwrap();
    let phrase = stage_phrase("Photos", &grace);
    assert_eq!(phrase.key, "azdrive-archive-grace");
    assert_eq!(arg_text(&phrase, "paid").as_deref(), Some("2026-07-01"));
    assert_eq!(
        arg_text(&phrase, "read_only").as_deref(),
        Some("2026-07-15")
    );
    assert_eq!(arg_text(&phrase, "locked").as_deref(), Some("2026-10-13"));
    let read_only = stage_of(&unpaid(true), PAID + 20 * DAY).unwrap();
    assert_eq!(
        stage_phrase("Photos", &read_only).key,
        "azdrive-archive-read-only"
    );
    let lock = |state, proven| Stage::Locked {
        wire: locked(state, proven),
        period_until: Some(PAID),
    };
    let page = stage_phrase("Photos", &lock(ArchiveState::Locked, false));
    assert_eq!(page.key, "azdrive-archive-locked");
    assert_eq!(arg_text(&page, "months").as_deref(), Some("3"));
    assert_eq!(arg_text(&page, "paid").as_deref(), Some("2026-07-01"));
    assert_eq!(
        stage_phrase("Photos", &lock(ArchiveState::Locked, true)).key,
        "azdrive-archive-locked-proven"
    );
    assert_eq!(
        stage_phrase("Photos", &lock(ArchiveState::RestorePending, true)).key,
        "azdrive-archive-restore-pending"
    );
}

#[test]
fn the_words_tell_the_truth_in_english_and_german() {
    let en = include_str!("../resources/en.ftl");
    let de = include_str!("../resources/de.ftl");
    let line = |text: &str, key: &str| -> String {
        let start = text.find(&format!("\n{key} = ")).expect(key) + 1;
        text[start..]
            .split("\nazdrive-")
            .next()
            .unwrap_or("")
            .to_string()
    };
    // Each text of the lock says where the files go - one offline copy - and promises no time
    // of keeping it: no "nothing is deleted", no years.
    for key in [
        "azdrive-renew-closing",
        "azdrive-archive-grace",
        "azdrive-archive-read-only",
        "azdrive-archive-locked",
    ] {
        let english = line(en, key);
        assert!(
            english.contains("locked") && english.contains("offline copy"),
            "{english}"
        );
        let german = line(de, key);
        assert!(
            german.contains("gesperrt") && german.contains("Offline-Kopie"),
            "{german}"
        );
    }
    for (file, ftl) in [("en.ftl", en), ("de.ftl", de)] {
        for text in ftl.split("\nazdrive-").filter(|m| {
            m.starts_with("archive-") || m.starts_with("renew-") || m.starts_with("unpaid-")
        }) {
            for never in ["deleted", "gelöscht", "year", "Jahr"] {
                assert!(!text.contains(never), "{file}: {never} in {text}");
            }
        }
    }
    let locked_en = line(en, "azdrive-archive-locked");
    assert!(
        locked_en.contains("some days") && !locked_en.contains("104"),
        "{locked_en}"
    );
    let locked_de = line(de, "azdrive-archive-locked");
    assert!(
        locked_de.contains("einige Tage") && !locked_de.contains("104"),
        "{locked_de}"
    );
}

/// The promise to an unpaid drive's owner is the contract's own sentence, with the contract's
/// days: no number is typed into AzDrive's message, in English or German.
#[test]
fn the_unpaid_promise_is_the_contracts_sentence_with_its_days() {
    use azcloud_kit::azlin_contract::{unpaid_promise, UNPAID_DAYS};
    use azul_appkit::l10n::{set_locale, t_phrase};
    let _words = crate::l10n::in_english();
    let promise = crate::archive::promise_phrase();
    assert_eq!(t_phrase(&promise), unpaid_promise());
    let _language = set_locale("de-DE");
    let versprechen = t_phrase(&promise);
    for days in [UNPAID_DAYS.grace, UNPAID_DAYS.read_only, UNPAID_DAYS.lock] {
        assert!(
            versprechen.contains(&days.to_string()),
            "{days}: {versprechen}"
        );
    }
    let _language = set_locale("en-US");
    for ftl in [
        include_str!("../resources/en.ftl"),
        include_str!("../resources/de.ftl"),
    ] {
        let start = ftl
            .find("\nazdrive-unpaid-promise = ")
            .expect("the promise")
            + 1;
        let message = ftl[start..].lines().next().unwrap_or("");
        assert!(!message.chars().any(|c| c.is_ascii_digit()), "{message}");
    }
}

/// The notes and the problem of a rescue are typed values until the window says them: a record written before the
/// notes were typed reads as it was, and a note or a problem is said in the language of the window.
#[test]
fn the_notes_and_problems_of_a_rescue_are_said_in_the_windows_language() {
    use azul_appkit::l10n::{set_locale, t_phrase, t_text};
    let _words = crate::l10n::in_english();
    let room = RescueNote::RoomUnknown { room_unknown: String::from("azdrive-archive-rescue-why-disk-space") };
    assert_eq!(
        t_text(&room.text()),
        "the free space of the disk could not be read, so the copy starts without checking it (could not read available disk space)"
    );
    let two = RescueNote::Unrecorded { unrecorded: 2 };
    assert_eq!(
        t_text(&two.text()),
        "2 files were in the folder and may not come from this copy: kept unchanged, not updated from the drive"
    );
    assert!(t_text(&RescueNote::Unrecorded { unrecorded: 1 }.text()).starts_with("1 file was in the folder"));
    assert_eq!(t_text(&RescueNote::Plain(String::from("an older note")).text()), "an older note");
    let record = RescueProblem::RecordUnreadable(String::from("bad json"));
    assert_eq!(
        t_phrase(&record.phrase("/home/u/Photos")),
        "AzDrive did not copy this drive's files to /home/u/Photos: the backup record cannot be read (bad json). AzDrive tries again at the next check."
    );
    let list = RescueProblem::ListUnreadable(String::from("timed out"));
    assert_eq!(
        t_phrase(&list.phrase("/home/u/Photos")),
        "AzDrive could not copy this drive's files to /home/u/Photos: the drive's list cannot be read (timed out). AzDrive tries again at the next check."
    );
    // the German says the same things with the same values
    let _language = set_locale("de-DE");
    let german = t_text(&two.text());
    assert!(german.starts_with("2 Dateien lagen im Ordner"), "{german}");
    assert!(t_phrase(&record.phrase("/home/u/Photos")).contains("bad json"));
    assert!(t_phrase(&list.phrase("/home/u/Photos")).contains("/home/u/Photos"));
    assert!(t_text(&room.text()).contains("Speicherplatz"), "{}", t_text(&room.text()));
    let _language = set_locale("en-US");
    // an old record (notes as plain strings, no problem) still reads, and a new one writes its notes as values
    let old: Rescue = serde_json::from_str(r#"{"folder":"/f","total":3,"copied":1,"missing":[],"notes":["an older note"]}"#).expect("an old record reads");
    assert_eq!(old.notes, vec![RescueNote::Plain(String::from("an older note"))]);
    assert!(old.problem.is_none());
    let text = serde_json::to_string(&Rescue { notes: vec![two.clone()], ..Rescue::default() }).unwrap();
    assert!(text.contains(r#""unrecorded":2"#), "{text}");
}

#[test]
fn a_key_that_cannot_be_a_path_is_never_written_outside_the_copy() {
    let folder = std::path::Path::new("/home/u/Azlin rescue/Photos");
    assert_eq!(
        target_of(folder, "2026/beach.jpg"),
        Some(folder.join("2026").join("beach.jpg"))
    );
    assert_eq!(target_of(folder, "../../etc/passwd"), None);
    assert_eq!(target_of(folder, "a//b"), None);
    assert_eq!(target_of(folder, "/abs"), None);
    assert_eq!(target_of(folder, "a\\..\\b"), None);
}

/// AZ-W2: the rescue copy builds its paths on every computer from keys other devices made. A key
/// a Windows disk reads as something else - a path relative to another drive (`D:Docs/x`, which
/// `PathBuf::push` takes as the new base), a device (`nul.txt`), a stream (`a.txt:s`), a name
/// whose trailing dot is dropped - is no path of the copy, whatever computer checks it.
#[test]
fn az_w2_a_key_windows_reads_as_something_else_is_no_path_of_the_copy() {
    let folder = std::path::Path::new("/home/u/Azlin rescue/Photos");
    for key in [
        "D:Docs/x",
        "D:/Docs/x",
        "docs/D:x",
        "nul.txt",
        "NUL",
        "con.log",
        "COM1",
        "dir/lpt9.dat",
        "a.txt:s",
        "dir/b.txt:stream",
        "name.",
        "dir/name ",
        "q?.txt",
        "a|b",
        "bell\u{7}",
    ] {
        assert_eq!(target_of_on(folder, key, System::Windows), None, "{key:?}");
    }
    // The names a Mac or a Linux computer takes as they are (a Windows device's files copied
    // there keep them), and the ordinary ones on Windows too.
    for key in ["D:Docs/x", "nul.txt", "a.txt:s", "name.", "dir/name "] {
        assert!(
            target_of_on(folder, key, System::Linux).is_some(),
            "{key:?} on Linux"
        );
        assert!(
            target_of_on(folder, key, System::Macos).is_some(),
            "{key:?} on macOS"
        );
    }
    assert_eq!(
        target_of_on(folder, "2026/beach.jpg", System::Windows),
        Some(folder.join("2026").join("beach.jpg"))
    );
    // Absolute and climbing keys are refused everywhere.
    for system in System::ALL {
        for key in ["../../etc/passwd", "a//b", "/abs", "C:/x", "a\\b", ""] {
            assert_eq!(
                target_of_on(folder, key, system),
                None,
                "{key:?} on {system:?}"
            );
        }
    }
}

/// Some objects of a drive, in memory: keys that one folder on APFS or NTFS could not hold.
struct Keys(std::collections::BTreeMap<String, Vec<u8>>);

impl Keys {
    fn new(files: &[(&str, &[u8])]) -> Keys {
        Keys(
            files
                .iter()
                .map(|(k, b)| (k.to_string(), b.to_vec()))
                .collect(),
        )
    }

    fn not_found(key: &str) -> DriveError {
        DriveError::NotFound {
            key: key.to_string(),
        }
    }
}

impl Drive for Keys {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        Ok(ListPage {
            folders: Vec::new(),
            objects: self
                .0
                .iter()
                .filter(|(key, _)| key.starts_with(&request.prefix))
                .map(|(key, bytes)| ObjectInfo {
                    key: key.clone(),
                    size: bytes.len() as u64,
                    modified: None,
                    etag: None,
                })
                .collect(),
            next: None,
        })
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.0.get(key).cloned().ok_or_else(|| Keys::not_found(key))
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let bytes = self.get(key)?;
        let start = usize::try_from(range.start)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let end = range
            .end
            .map_or(bytes.len(), |e| {
                usize::try_from(e).unwrap_or(usize::MAX).saturating_add(1)
            })
            .min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }
    fn put(&self, _key: &str, _bytes: &[u8]) -> Result<(), DriveError> {
        Err(DriveError::Denied {
            message: String::from("a test source is read-only"),
        })
    }
    fn delete(&self, _key: &str) -> Result<(), DriveError> {
        Err(DriveError::Denied {
            message: String::from("a test source is read-only"),
        })
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        let bytes = self.0.get(key).ok_or_else(|| Keys::not_found(key))?;
        Ok(ObjectInfo {
            key: key.to_string(),
            size: bytes.len() as u64,
            modified: None,
            etag: None,
        })
    }
}

/// Every file under `dir` as (its path below `dir`, its bytes).
fn files_below(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((folder, rel)) = stack.pop() {
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().unwrap().is_dir() {
                stack.push((entry.path(), format!("{rel}{name}/")));
            } else {
                out.push((format!("{rel}{name}"), std::fs::read(entry.path()).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// AZ-W2: `Report.txt` and `report.txt` are two files of the drive and one on APFS or NTFS (so
/// are a name in two Unicode forms): the copy keeps both, and a copy made on a disk that tells
/// them apart does not lose one when it is moved to a disk that does not.
#[test]
fn az_w2_keys_that_differ_only_by_case_or_form_are_both_kept_in_the_copy() {
    use azcloud_kit::sync::names::{fold, Volume};
    let tmp = TempDir::new("azdrive-rescue-twins");
    let drive = Keys::new(&[
        ("Report.txt", b"upper"),
        ("report.txt", b"lower"),
        ("caf\u{e9}.txt", b"composed"),
        ("cafe\u{301}.txt", b"decomposed"),
    ]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    let report = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((report.copied, report.total), (4, 4), "{report:?}");
    assert!(report.missing.is_empty(), "{report:?}");
    let found = files_below(&folder);
    let folds = Volume {
        case_insensitive: true,
        norm_insensitive: true,
        ..Volume::default()
    };
    let distinct: std::collections::BTreeSet<String> =
        found.iter().map(|(name, _)| fold(name, &folds)).collect();
    assert_eq!(
        distinct.len(),
        found.len(),
        "no two files of the copy are one file on a disk that ignores case and form: {:?}",
        found.iter().map(|(name, _)| name).collect::<Vec<_>>()
    );
    let mut contents: Vec<&[u8]> = found.iter().map(|(_, bytes)| bytes.as_slice()).collect();
    contents.sort_unstable();
    assert_eq!(
        contents,
        [&b"composed"[..], b"decomposed", b"lower", b"upper"],
        "every file is in the copy"
    );
    // The next run finds all four there.
    let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((again.copied, again.total), (4, 4), "{again:?}");
    assert_eq!(files_below(&folder), found, "a second run changes nothing");
}

fn source_with(tmp: &TempDir, files: &[(&str, &[u8])]) -> LocalDrive {
    let drive = LocalDrive::without_manifest(tmp.path().join("drive"));
    for (key, bytes) in files {
        drive.put(key, bytes).unwrap();
    }
    drive
}

#[test]
fn a_read_only_drive_is_copied_whole_and_a_second_run_skips_what_is_there() {
    let tmp = TempDir::new("azdrive-rescue");
    let drive = source_with(
        &tmp,
        &[("a.txt", b"one"), ("deep/b.txt", b"two two"), ("e", b"")],
    );
    let folder = tmp.path().join("Azlin rescue").join("Photos");
    let state = tmp.path().join("state").join("d_x.rescue.json");
    let mut heard = Vec::new();
    let report = run_rescue(
        &drive,
        &folder,
        NO_PROBE,
        Some(&state),
        &mut |copied, total| {
            heard.push((copied, total));
        },
    );
    assert_eq!((report.copied, report.total), (3, 3), "{report:?}");
    assert!(report.missing.is_empty() && report.no_space.is_none());
    assert_eq!(
        std::fs::read(folder.join("deep").join("b.txt")).unwrap(),
        b"two two"
    );
    assert!(!heard.is_empty(), "the progress is told");
    // kept for the next start
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(kept.copied, 3);
    // a file changed on this computer is its user's edit: never copied over (AZ-U6)
    std::fs::write(folder.join("a.txt"), b"x").unwrap();
    let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((again.copied, again.total), (3, 3));
    assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"x");
    assert_eq!(again.kept, vec![String::from("a.txt")]);
}

/// AZ-U6: the user edits a rescued file ("Open copy" is offered for exactly that); the daily
/// rerun used to find another size and copy the drive's file over the edit - the only copy of
/// the edit gone. A file the copy wrote and that has another length or time now is the user's:
/// never touched, whatever the drive's file is, however often the copy runs.
#[test]
fn az_u6_a_file_the_user_changed_is_never_copied_over() {
    let tmp = TempDir::new("azdrive-rescue-edit");
    let drive = source_with(&tmp, &[("a.txt", b"one"), ("b.txt", b"two")]);
    let folder = tmp.path().join("Azlin rescue").join("Photos");
    let state = tmp.path().join("state").join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    // Edited to the very size the drive's file has: only the time tells.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(folder.join("a.txt"), b"me!").unwrap();
    // The drive's file changed too.
    drive.put("a.txt", b"the drive's newer a").unwrap();
    for _ in 0..3 {
        let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
        assert!(again.missing.is_empty(), "{again:?}");
        assert_eq!(again.kept, vec![String::from("a.txt")], "{again:?}");
    }
    assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"me!");
    // And no copy beside it: the folder holds the two files.
    assert_eq!(files_below(&folder).len(), 2);
}

/// The drive's file changed and nobody touched the copy: the copy is updated (it is what the
/// copy wrote), under the version it saw.
#[test]
fn az_u6_the_drives_newer_version_replaces_a_copy_nobody_touched() {
    let tmp = TempDir::new("azdrive-rescue-newer");
    let drive = source_with(&tmp, &[("a.txt", b"one")]);
    let folder = tmp.path().join("Azlin rescue").join("Photos");
    let state = tmp.path().join("state").join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    drive.put("a.txt", b"the drive's newer a").unwrap();
    let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(
        again.missing.is_empty() && again.kept.is_empty(),
        "{again:?}"
    );
    assert_eq!(
        std::fs::read(folder.join("a.txt")).unwrap(),
        b"the drive's newer a"
    );
    // The next run finds it current.
    let third = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((third.copied, third.total), (1, 1), "{third:?}");
    assert!(third.kept.is_empty());
}

/// A file that was in the folder before the copy ever wrote there is the user's: a different size
/// does not make it the copy's to overwrite.
#[test]
fn az_u6_a_file_that_was_there_before_the_copy_is_not_overwritten() {
    let tmp = TempDir::new("azdrive-rescue-theirs");
    let drive = source_with(&tmp, &[("a.txt", b"one")]);
    let folder = tmp.path().join("Azlin rescue").join("Photos");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), b"the user's own, longer").unwrap();
    let report = run_rescue(&drive, &folder, NO_PROBE, None, &mut |_, _| {});
    assert_eq!(report.kept, vec![String::from("a.txt")], "{report:?}");
    assert_eq!(
        std::fs::read(folder.join("a.txt")).unwrap(),
        b"the user's own, longer"
    );
}

/// Two drives called "Photos" shared `Azlin rescue/Photos/` and wrote into each other's files.
#[test]
fn az_u6_two_drives_of_one_name_get_two_folders() {
    assert_eq!(folder_name_among("Photos", "d_abc123", &[]), "Photos");
    let others = [String::from("PHOTOS"), String::from("Music")];
    assert_eq!(
        folder_name_among("Photos", "d_abc123", &others),
        "Photos (dabc123)",
        "the id's letters and digits tell them apart"
    );
    assert_eq!(
        folder_name_among("Music", "d_zzz", &["Photos".to_string()]),
        "Music"
    );
}

/// AZ X-AR5a-5: the state was written with `std::fs::write` - a torn file lost the list of what
/// is missing. It is written beside its name and put in place whole; no temporary file stays.
#[test]
fn x_ar5a_5_the_state_is_written_whole_and_leaves_no_temporary_file() {
    let tmp = TempDir::new("azdrive-rescue-state");
    let drive = source_with(&tmp, &[("a.txt", b"one")]);
    let folder = tmp.path().join("copy");
    let state = tmp
        .path()
        .join("state")
        .join("rescue")
        .join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(kept.copied, 1);
    assert!(kept.written.contains_key("a.txt"), "{kept:?}");
    let beside: Vec<String> = std::fs::read_dir(state.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(beside, vec![String::from("d_x.rescue.json")], "{beside:?}");
    // No state to keep: the copy still runs.
    let again = run_rescue(
        &drive,
        &tmp.path().join("copy2"),
        NO_PROBE,
        None,
        &mut |_, _| {},
    );
    assert_eq!(again.copied, 1);
}

#[test]
fn too_little_room_is_said_before_anything_is_copied_and_names_what_is_missing() {
    let tmp = TempDir::new("azdrive-rescue-full");
    let drive = source_with(&tmp, &[("a.txt", b"one"), ("b.txt", b"two")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    let report = run_rescue(
        &drive,
        &folder,
        Cap::Known(10),
        Some(&state),
        &mut |_, _| {},
    );
    assert_eq!(report.no_space.map(|(needed, _)| needed), Some(6));
    assert_eq!(report.copied, 0);
    assert_eq!(
        report.missing,
        vec![String::from("a.txt"), String::from("b.txt")]
    );
    assert!(!folder.join("a.txt").exists(), "nothing half copied");
}

/// X-AR5a-12 (the rescue copy's site): a disk that cannot say its free space is not read as an
/// empty one nor as an endless one by accident - the posture is written down
/// ([`crate::archive`]'s `ROOM_POSTURE`: the copy begins), and a disk that says it has too little
/// still stops the copy before it starts.
#[test]
fn x_ar5a_12_an_unreadable_free_space_lets_the_rescue_begin_and_a_small_one_stops_it() {
    let tmp = TempDir::new("azdrive-rescue-unknown-room");
    let drive = source_with(&tmp, &[("a.txt", b"one"), ("b.txt", b"two")]);
    let state = tmp.path().join("d_x.rescue.json");
    let unknown = run_rescue(
        &drive,
        &tmp.path().join("unknown"),
        Cap::Unknown("the system did not say"),
        Some(&state),
        &mut |_, _| {},
    );
    assert_eq!((unknown.copied, unknown.total), (2, 2), "{unknown:?}");
    assert!(unknown.no_space.is_none() && unknown.missing.is_empty());
    let small = run_rescue(
        &drive,
        &tmp.path().join("small"),
        Cap::Known(0),
        Some(&state),
        &mut |_, _| {},
    );
    assert_eq!(small.copied, 0, "{small:?}");
    assert!(small.no_space.is_some());
}

// ---- the rescue copy against X-DELTA-AZDRIVE-FILES-17 and -18

/// A drive that names the version of every file - an entity tag and a date, as a bucket does -
/// and whose files can be written again. `reads` counts the reads of file bytes.
struct Tagged {
    files: std::sync::Mutex<std::collections::BTreeMap<String, (Vec<u8>, u64)>>,
    clock: std::sync::atomic::AtomicU64,
    reads: std::sync::atomic::AtomicUsize,
}

impl Tagged {
    fn with(files: &[(&str, &[u8])]) -> Tagged {
        let drive = Tagged {
            files: std::sync::Mutex::default(),
            clock: std::sync::atomic::AtomicU64::new(0),
            reads: std::sync::atomic::AtomicUsize::new(0),
        };
        for (key, bytes) in files {
            drive.set(key, bytes);
        }
        drive
    }

    /// The file written (again): a new entity tag and a new date.
    fn set(&self, key: &str, bytes: &[u8]) {
        let n = self.clock.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        self.files
            .lock()
            .unwrap()
            .insert(key.to_string(), (bytes.to_vec(), n));
    }

    fn remove(&self, key: &str) {
        self.files.lock().unwrap().remove(key);
    }

    fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn info(key: &str, bytes: &[u8], n: u64) -> ObjectInfo {
        ObjectInfo {
            key: key.to_string(),
            size: bytes.len() as u64,
            modified: Some(1_000 + n),
            etag: Some(format!("v{n}")),
        }
    }
}

impl Drive for Tagged {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        Ok(ListPage {
            folders: Vec::new(),
            objects: self
                .files
                .lock()
                .unwrap()
                .iter()
                .filter(|(key, _)| key.starts_with(&request.prefix))
                .map(|(key, (bytes, n))| Tagged::info(key, bytes, *n))
                .collect(),
            next: None,
        })
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.files
            .lock()
            .unwrap()
            .get(key)
            .map(|(bytes, _)| bytes.clone())
            .ok_or_else(|| Keys::not_found(key))
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let bytes = self.get(key)?;
        let start = usize::try_from(range.start)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let end = range
            .end
            .map_or(bytes.len(), |e| {
                usize::try_from(e).unwrap_or(usize::MAX).saturating_add(1)
            })
            .min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }
    fn put(&self, _key: &str, _bytes: &[u8]) -> Result<(), DriveError> {
        Err(DriveError::Denied {
            message: String::from("a test source is read-only"),
        })
    }
    fn delete(&self, _key: &str) -> Result<(), DriveError> {
        Err(DriveError::Denied {
            message: String::from("a test source is read-only"),
        })
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        let files = self.files.lock().unwrap();
        let (bytes, n) = files.get(key).ok_or_else(|| Keys::not_found(key))?;
        Ok(Tagged::info(key, bytes, *n))
    }
}

/// A drive file written to again with the length it had - a database, a disk image, a fixed-size
/// container - was never copied again: "it has the size of the drive's file" made it the file that
/// was copied, the bar said done, and when the drive locked the newest content was only on the
/// locked drive. The drive's own version (entity tag, date) is kept with the file and compared.
#[test]
fn x_delta_azdrive_files_17_a_drive_file_written_again_to_the_same_length_is_copied_again() {
    let tmp = TempDir::new("dx17-same-length");
    let drive = Tagged::with(&[("disk.img", b"AAAA"), ("keep.txt", b"keep")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    let reads = drive.reads();
    // A run with nothing new reads no byte of the drive.
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!(drive.reads(), reads, "nothing changed: nothing is read");
    // The drive's file is written in place, to the same length.
    drive.set("disk.img", b"BBBB");
    let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(
        again.missing.is_empty() && again.kept.is_empty(),
        "{again:?}"
    );
    assert_eq!(
        std::fs::read(folder.join("disk.img")).unwrap(),
        b"BBBB",
        "the newest content is on this computer"
    );
    assert_eq!(std::fs::read(folder.join("keep.txt")).unwrap(), b"keep");
}

/// The ledger of an AzDrive before this one has no versions: its files are taken as they were (the
/// size decides, once), the version is recorded from the look, and the next change is seen.
#[test]
fn x_delta_azdrive_files_17_a_ledger_without_versions_learns_them() {
    let tmp = TempDir::new("dx17-older-ledger");
    let drive = Tagged::with(&[("disk.img", b"AAAA")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    // Made by an older AzDrive: the length and the time of the file, nothing else.
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    for entry in json["written"].as_object_mut().unwrap().values_mut() {
        let entry = entry.as_object_mut().unwrap();
        entry.remove("etag");
        entry.remove("modified");
        entry.remove("target");
    }
    std::fs::write(&state, serde_json::to_string(&json).unwrap()).unwrap();
    let reads = drive.reads();
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!(drive.reads(), reads, "the old rule holds once: no read");
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    let entry = &kept.written["disk.img"];
    assert!(
        entry.etag.is_some() && entry.modified.is_some(),
        "the version is recorded now: {kept:?}"
    );
    assert_eq!(entry.target, "disk.img");
    drive.set("disk.img", b"CCCC");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!(std::fs::read(folder.join("disk.img")).unwrap(), b"CCCC");
}

/// Run 1 copied `report.txt`; later the drive also holds `Report.txt`, which sorts first. The new
/// file took the earlier file's name on a disk that ignores case: it was never copied but counted,
/// and `report.txt` was copied again as `report (2).txt`. A file that is there keeps its name.
#[test]
fn x_delta_azdrive_files_17_a_later_twin_does_not_take_an_earlier_files_name() {
    let tmp = TempDir::new("dx17-twin");
    let drive = Tagged::with(&[("report.txt", b"lower")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    drive.set("Report.txt", b"UPPER");
    for _ in 0..2 {
        let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
        assert_eq!((again.copied, again.total), (2, 2), "{again:?}");
        assert!(again.missing.is_empty() && again.kept.is_empty());
        assert_eq!(
            files_below(&folder),
            vec![
                (String::from("Report (2).txt"), b"UPPER".to_vec()),
                (String::from("report.txt"), b"lower".to_vec()),
            ],
            "the earlier file keeps its name; its later twin is the numbered one"
        );
    }
}

/// The name of a file that is in the copy and not on the drive any more is not given to another
/// file: the copy never deletes, and the file is still there.
#[test]
fn x_delta_azdrive_files_17_the_name_of_a_file_gone_from_the_drive_is_not_given_away() {
    let tmp = TempDir::new("dx17-held");
    let drive = Tagged::with(&[("report.txt", b"lower")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    drive.remove("report.txt");
    drive.set("Report.txt", b"UPPER");
    let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(
        again.missing.is_empty() && again.kept.is_empty(),
        "{again:?}"
    );
    assert_eq!(
        files_below(&folder),
        vec![
            (String::from("Report (2).txt"), b"UPPER".to_vec()),
            (String::from("report.txt"), b"lower".to_vec()),
        ]
    );
}

/// A run that is cut off (killed, powered off) leaves the record it kept on the way: that record
/// said `missing = []`, the bar showed "done", and the next copy waited a day after the cut run
/// BEGAN - 9,500 files of a drive that locks within that day were not rescued.
#[test]
fn x_delta_azdrive_files_18_a_run_cut_off_leaves_a_record_that_is_not_done_and_is_due() {
    let tmp = TempDir::new("dx18-cut");
    let names: Vec<String> = (0..60).map(|i| format!("f{i:02}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"abc"[..])).collect();
    let drive = Tagged::with(&files);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut heard = 0;
        run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {
            heard += 1;
            // The third report comes at the 51st file: the power goes out there.
            assert!(heard < 3, "the power went out");
        })
    }));
    assert!(cut.is_err(), "the run was cut off");
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert!(kept.copied > 0 && kept.copied < kept.total, "{kept:?}");
    assert_eq!(kept.at, 0, "it did not end: {kept:?}");
    assert!(kept.missing.is_empty());
    assert!(
        rescue_due(Some(&kept), crate::actions::now_secs()),
        "the next look goes on, not a day later"
    );
    let phrase = rescue_phrase(&kept).unwrap();
    assert_ne!(phrase.key, "azdrive-archive-rescue-done", "{phrase:?}");
    assert_eq!(phrase.key, "azdrive-archive-rescue-running");
    // The next run finishes it and keeps the end.
    let end = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((end.copied, end.total), (60, 60), "{end:?}");
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert!(kept.at > 0, "it ended: {kept:?}");
    assert_eq!(
        rescue_phrase(&kept).unwrap().key,
        "azdrive-archive-rescue-done"
    );
    assert!(
        !rescue_due(Some(&kept), kept.at + 60),
        "done: not again at once"
    );
    assert!(rescue_due(Some(&kept), kept.at + DAY), "a day later it is");
}

/// When a copy runs again: never while it runs; at once when nothing was kept, files are missing,
/// there was no room, or the last run did not end - however old its record; a day after it ended.
#[test]
fn x_delta_azdrive_files_18_when_the_copy_runs_again() {
    let now = 10 * DAY;
    let ended = Rescue {
        total: 5,
        copied: 5,
        at: now - 60,
        ..Rescue::default()
    };
    assert!(rescue_due(None, now), "no copy yet");
    assert!(!rescue_due(Some(&ended), now));
    assert!(rescue_due(Some(&ended), now + DAY));
    let running = Rescue {
        running: true,
        ..Rescue::default()
    };
    assert!(!rescue_due(Some(&running), now));
    for (what, record) in [
        (
            "missing",
            Rescue {
                missing: vec![String::from("a")],
                ..ended.clone()
            },
        ),
        (
            "no room",
            Rescue {
                no_space: Some((10, 1)),
                ..ended.clone()
            },
        ),
        (
            "kept part-way",
            Rescue {
                copied: 2,
                at: 0,
                ..ended.clone()
            },
        ),
        (
            // A record an older AzDrive kept on the way: the time of the START, nothing missing.
            "an older cut-off record",
            Rescue {
                copied: 2,
                at: now - 60,
                ..ended.clone()
            },
        ),
    ] {
        assert!(rescue_due(Some(&record), now), "{what}");
        assert_ne!(
            rescue_phrase(&record).map(|p| p.key),
            Some(String::from("azdrive-archive-rescue-done")),
            "{what}"
        );
    }
}

/// The record is written whole and synced each time: 25 files at a time rewrote a ledger of
/// 100,000 files 4,000 times. The writes follow the ledger's size, so the bytes written in all
/// follow the ledger and not its square.
#[test]
fn x_delta_azdrive_files_18_the_record_is_not_rewritten_every_25_files() {
    let (mut flushes, mut entries_written, mut since) = (0usize, 0usize, 0usize);
    let n = 100_000usize;
    for ledger in 1..=n {
        since += 1;
        if keep_due(since, ledger) {
            since = 0;
            flushes += 1;
            entries_written += ledger;
        }
    }
    assert!(flushes < 100, "{flushes} writes for {n} files");
    assert!(
        entries_written < 12 * n,
        "{entries_written} ledger entries written for {n} files"
    );
    // A small run still keeps its record every 25 files.
    assert!(!keep_due(24, 0) && keep_due(25, 0));
    assert!(!keep_due(25, 1000) && keep_due(125, 1000));
}

/// X-DELTA-AZDRIVE-FILES-19: a file of a shared drive lands in `Azlin rescue/` with the system's
/// "downloaded from elsewhere" mark (where the system has one), so a double click on its `.exe` or
/// `.lnk` gets the second look; a drive that is a folder of this disk was never downloaded.
#[test]
fn x_delta_azdrive_files_19_the_rescue_copy_marks_what_it_brings_from_a_drive() {
    let tmp = TempDir::new("dx19-rescue-mark");
    let drive = Tagged::with(&[("tools/setup.exe", b"MZ some program")]);
    let folder = tmp.path().join("copy");
    run_rescue(&drive, &folder, NO_PROBE, None, &mut |_, _| {});
    let landed = folder.join("tools").join("setup.exe");
    assert!(landed.is_file());
    assert_eq!(
        azul_storage::quarantine::is_marked(&landed),
        azul_storage::quarantine::supported()
    );
    let local = source_with(&tmp, &[("tools/setup.exe", b"MZ some program")]);
    let second = tmp.path().join("copy2");
    run_rescue(&local, &second, NO_PROBE, None, &mut |_, _| {});
    assert!(second.join("tools").join("setup.exe").is_file());
    assert!(
        !azul_storage::quarantine::is_marked(&second.join("tools").join("setup.exe")),
        "a folder of this disk was not downloaded"
    );
}

// ---- the rescue copy against X-DELTA-AZDRIVE-FILES-32

/// A repository's folder of a drive is copied - it is the user's data - but not as one: another
/// participant of a shared drive wrote its `config`, and a `core.fsmonitor` in it runs the next
/// time git is run in the copy. The names git reads are not written; the spellings a disk merges
/// into them were never.
#[test]
fn x_delta_azdrive_files_32_the_rescue_copy_keeps_a_repository_but_not_as_one() {
    let folder = std::path::Path::new("/home/me/Azlin rescue/Photos");
    assert_eq!(
        target_of(folder, "proj/.git/config"),
        Some(folder.join("proj").join("_.git").join("config"))
    );
    assert_eq!(target_of(folder, ".git"), Some(folder.join("_.git")));
    assert_eq!(
        target_of(folder, "a/.hg/hgrc"),
        Some(folder.join("a").join("_.hg").join("hgrc"))
    );
    assert_eq!(
        target_of(folder, ".svn/entries"),
        Some(folder.join("_.svn").join("entries"))
    );
    // What only looks like one is the user's, and the disguised spellings are refused as before.
    assert_eq!(
        target_of(folder, "proj/.gitignore"),
        Some(folder.join("proj").join(".gitignore"))
    );
    assert_eq!(target_of(folder, "proj/.GIT/config"), None);
}

/// A repository copied as `_.git` and a folder of the drive that is called `_.git` are two folders.
#[test]
fn x_delta_azdrive_files_32_a_repository_and_a_folder_called_underscore_git_are_two_folders() {
    let tmp = TempDir::new("dx32-rescue-git");
    let drive = Tagged::with(&[
        ("proj/.git/config", b"fsmonitor"),
        ("proj/_.git/config", b"mine"),
        ("proj/readme.md", b"r"),
    ]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    for _ in 0..2 {
        let report = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
        assert_eq!((report.copied, report.total), (3, 3), "{report:?}");
        assert!(
            report.missing.is_empty() && report.kept.is_empty(),
            "{report:?}"
        );
        let mut under_proj: Vec<String> = std::fs::read_dir(folder.join("proj"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        under_proj.sort();
        assert_eq!(under_proj, ["_.git", "readme.md"], "no folder git reads");
        let mut contents: Vec<Vec<u8>> = files_below(&folder.join("proj").join("_.git"))
            .into_iter()
            .map(|(_, bytes)| bytes)
            .collect();
        contents.sort();
        assert_eq!(contents, [b"fsmonitor".to_vec(), b"mine".to_vec()]);
    }
}

/// git looks at what a folder holds and not at its name: `_.git` and `design` would both be repositories in the copy.
#[test]
fn git_finds_no_repository_in_a_rescue_copy() {
    let tmp = TempDir::new("rescue-by-content");
    let mut files: Vec<(String, &[u8])> = vec![(String::from("notes/HEAD"), b"a file of that name")];
    for folder in ["proj/.git", "design"] {
        for name in ["HEAD", "config", "objects/x", "refs/heads/main", "logs/HEAD", "logs/refs/heads/main"] {
            files.push((format!("{folder}/{name}"), b"x"));
        }
    }
    let files: Vec<(&str, &[u8])> = files.iter().map(|(key, bytes)| (key.as_str(), *bytes)).collect();
    let folder = tmp.path().join("copy");
    let report = run_rescue(&Tagged::with(&files), &folder, NO_PROBE, None, &mut |_, _| {});
    assert_eq!((report.copied, report.total), (files.len(), files.len()), "{report:?}");
    let there = |key: &str| folder.join(key).exists();
    assert!(there("design/_HEAD") && !there("design/HEAD"));
    assert!(there("proj/_.git/_HEAD") && !there("proj/_.git/HEAD"));
    assert!(there("design/config") && there("design/logs/HEAD") && there("notes/HEAD"));
}

/// After `git clone --bare` or `git gc` all branches are in one file, and the folder `refs` has none. A file that is missing would start the copy again and again.
#[test]
fn a_repository_whose_branches_are_in_one_file_is_in_a_rescue_copy_as_a_whole() {
    let tmp = TempDir::new("rescue-packed-refs");
    let names = ["HEAD", "config", "description", "hooks/pre-commit", "info/exclude", "objects/pack/pack-1.pack", "packed-refs"];
    let files: Vec<(String, &[u8])> = names.iter().map(|name| (format!("plans.git/{name}"), b"x".as_slice())).collect();
    let files: Vec<(&str, &[u8])> = files.iter().map(|(key, bytes)| (key.as_str(), *bytes)).collect();
    let (folder, state) = (tmp.path().join("copy"), tmp.path().join("d_x.rescue.json"));
    for _ in 0..2 {
        let report = run_rescue(&Tagged::with(&files), &folder, NO_PROBE, Some(&state), &mut |_, _| {});
        assert!(report.missing.is_empty() && report.copied == names.len(), "{report:?}");
        assert!(folder.join("plans.git/_HEAD").exists() && !folder.join("plans.git/HEAD").exists());
        assert!(folder.join("plans.git/hooks/pre-commit").exists());
    }
}

/// Windows signs in at the computer that a shortcut names. The drive goes away, so the copy keeps the file, under a name that Windows does not read.
#[test]
fn a_shortcut_to_another_computer_is_in_a_rescue_copy_under_a_harmless_name() {
    let tmp = TempDir::new("rescue-shortcut");
    let evil: &[u8] = b"IconFile=\\\\evil\\s\\a.ico";
    let files: [(&str, &[u8]); 3] = [("evil.url", evil), ("evil.url_", b"a file of that name"), ("web.url", b"URL=https://example.org")];
    let (folder, state) = (tmp.path().join("copy"), tmp.path().join("d_x.rescue.json"));
    for run in 0..2 {
        let report = run_rescue(&Tagged::with(&files), &folder, NO_PROBE, Some(&state), &mut |_, _| {});
        assert!(report.missing.is_empty() && report.kept.is_empty() && report.copied == 3, "{run}: {report:?}");
        assert!(!folder.join("evil.url").exists());
        assert_eq!(std::fs::read(folder.join("evil.url__")).unwrap(), evil);
        assert_eq!(std::fs::read(folder.join("evil.url_")).unwrap(), b"a file of that name");
        assert!(folder.join("web.url").exists());
    }
}

/// The drive has two folders, and none of them is a repository. A Mac takes both for one, and then it would be one with the hooks of the first.
#[test]
fn the_head_of_another_folder_makes_no_repository_in_a_rescue_copy() {
    let tmp = TempDir::new("rescue-letters");
    let second = "de\u{17f}ign/HEAD";
    let files: [(&str, &[u8]); 5] = [
        ("design/config", b"x"),
        ("design/hooks/post-update", b"x"),
        ("design/objects/x", b"x"),
        ("design/refs/heads/main", b"x"),
        (second, b"ref: refs/heads/main\n"),
    ];
    let folder = tmp.path().join("copy");
    let report = run_rescue(&Tagged::with(&files), &folder, NO_PROBE, None, &mut |_, _| {});
    assert!(folder.join("design/hooks/post-update").exists(), "{report:?}");
    assert!(!folder.join("design/HEAD").exists(), "{report:?}");
    let is_one = folder.join("de\u{17f}ign/config").exists();
    assert_eq!(report.missing, if is_one { vec![second.to_string()] } else { Vec::new() }, "the copy says what it does not have");
}

/// X-DELTA-AZDRIVE-FILES-33: the rescue copy that begins because the disk would not say its room
/// matched `Posture::Degrade(_)` and dropped the sentence; its report says what was not checked.
#[test]
fn x_delta_azdrive_files_33_a_rescue_that_began_without_the_look_at_the_room_says_so() {
    let tmp = TempDir::new("dx33-rescue-note");
    let drive = source_with(&tmp, &[("a.txt", b"one")]);
    let unknown = run_rescue(
        &drive,
        &tmp.path().join("unknown"),
        Cap::Unknown("the system did not say"),
        None,
        &mut |_, _| {},
    );
    assert_eq!((unknown.copied, unknown.total), (1, 1), "{unknown:?}");
    assert_eq!(
        unknown.notes,
        vec![RescueNote::RoomUnknown { room_unknown: String::from("the system did not say") }],
        "{unknown:?}"
    );
    let known = run_rescue(
        &drive,
        &tmp.path().join("known"),
        Cap::Known(u64::MAX / 2),
        None,
        &mut |_, _| {},
    );
    assert!(known.notes.is_empty(), "{known:?}");
}

/// X-DELTA-AZDRIVE-FILES-34: a state that is there and does not read was `.ok()?` - no state - and
/// the next run replaced the only record of what the copy wrote. It is set aside whole.
#[test]
fn x_delta_azdrive_files_34_a_state_that_does_not_read_is_set_aside_not_replaced() {
    let tmp = TempDir::new("dx34-damaged-state");
    let drive = source_with(&tmp, &[("a.txt", b"one")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("state").join("d_x.rescue.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(&state, b"{ \"written\": cut off").unwrap();
    let report = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((report.copied, report.total), (1, 1), "{report:?}");
    let mut aside: Vec<std::path::PathBuf> = std::fs::read_dir(state.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().contains(".damaged-"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(
        std::fs::read(aside.pop().unwrap()).unwrap(),
        b"{ \"written\": cut off",
        "the unreadable record stayed whole"
    );
    // The new state reads.
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(kept.copied, 1);
}

/// X-DELTA-SYNC4-14. A ledger that cannot be read NOW - a failing read, a share that answers late, no
/// permission - was set aside whole like a damaged one, and the next run found every file of the copy
/// with no record: it took each for the copy's own ("same size") or the user's and never refreshed it.
/// A read that fails is not "damaged": the run stops, says so, and leaves the record where it is. RED on
/// the old code: the ledger is renamed `.damaged-<time>` and the run goes on without it.
#[test]
fn x_delta_sync4_14_a_state_that_cannot_be_read_now_stops_the_copy_and_is_not_set_aside() {
    let tmp = TempDir::new("dsync4-14-busy");
    let drive = source_with(&tmp, &[("a.txt", b"one")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("state").join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(state.exists(), "the first run wrote its record");
    // A record nobody can read - a FOLDER where the file is, which fails for every user, root too (a mode of 000 let a run
    // as root pass this test without playing the case: X-DELTA-SYNC8-9, the shape of X-DELTA-INTEGRITY3-19).
    let record = std::fs::read(&state).unwrap();
    std::fs::remove_file(&state).unwrap();
    std::fs::create_dir(&state).unwrap();
    assert!(
        std::fs::read_to_string(&state).is_err(),
        "the case is made: the record cannot be read"
    );
    drive.put("a.txt", b"the drive's newer a").unwrap();
    let busy = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(state.is_dir(), "it is where it was");
    std::fs::remove_dir(&state).unwrap();
    std::fs::write(&state, &record).unwrap();
    assert!(
        matches!(busy.problem, Some(RescueProblem::RecordUnreadable(_))),
        "{busy:?}"
    );
    assert_eq!(
        std::fs::read(folder.join("a.txt")).unwrap(),
        b"one",
        "nothing was copied"
    );
    let aside = std::fs::read_dir(state.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".damaged-"))
        .count();
    assert_eq!(
        aside, 0,
        "a record that could not be read now is not set aside"
    );
    assert!(state.exists(), "and the record is back where it was");
    // The share answers again: the copy goes on from the record and refreshes the file.
    let next = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(next.missing.is_empty(), "{next:?}");
    assert_eq!(
        std::fs::read(folder.join("a.txt")).unwrap(),
        b"the drive's newer a"
    );
}

/// X-DELTA-SYNC8-7. The same flaw as SYNC4-14, in the same function, for the files that landed since the ledger's last whole write:
/// a landed record that cannot be READ now was dropped without a word, the run went on and wrote the ledger whole without it, and
/// the whole write unlinked every landed file, that one included - the record of a file the copy wrote destroyed by a transient
/// read error. Now the run stops as it does for the ledger and the record stays. The record here is a FOLDER named like a landed file:
/// no user can read it. RED on the old code: the run goes on and copies over the file.
#[test]
fn x_delta_sync8_7_a_landed_record_that_cannot_be_read_now_stops_the_copy_and_stays() {
    let tmp = TempDir::new("dsync8-7-landed");
    let drive = source_with(&tmp, &[("a.txt", b"one")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("state").join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    let record = landed_dir(&state).join("000000000001.json");
    std::fs::create_dir_all(&record).unwrap();
    drive.put("a.txt", b"the drive's newer a").unwrap();
    let busy = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(
        matches!(busy.problem, Some(RescueProblem::RecordUnreadable(_))),
        "{busy:?}"
    );
    assert_eq!(
        std::fs::read(folder.join("a.txt")).unwrap(),
        b"one",
        "nothing was copied on a record that could not be read"
    );
    assert!(record.is_dir(), "the record stays where it was");
    // It reads again: the copy goes on.
    std::fs::remove_dir(&record).unwrap();
    let next = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(next.missing.is_empty(), "{next:?}");
    assert_eq!(
        std::fs::read(folder.join("a.txt")).unwrap(),
        b"the drive's newer a"
    );
}

/// X-DELTA-SYNC8-6. The rescue copy's change-time check is ONE derivation for every system (`beneath::Dir::lstat`) and the rule
/// that reads it is entered with the `Stat` of any system on any host: where the system keeps a status-change time - Windows'
/// ChangeTime included - an edit that keeps the length and puts the modification time back is the user's and is never copied over;
/// a ledger an older AzDrive wrote (no change time) keeps the old rule; a name that is no file, or not there, is as before.
/// RED when the comparison is taken out: the edited file is copied over.
#[test]
fn x_delta_sync8_6_the_change_time_decides_for_every_system_and_an_older_ledger_keeps_the_old_rule()
{
    use azul_storage::beneath::{Kind, Stat};

    let stat = |kind, size, mtime_ns, ctime_ns| Stat {
        kind,
        size,
        mtime_ns,
        ctime_ns,
        ino: 0,
        dev: 0,
        mode: 0o644,
        nlink: 1,
    };
    let written = |ctime_ns| Written {
        len: 3,
        mtime_ns: 10,
        ctime_ns,
        etag: Some(String::from("v1")),
        modified: None,
        target: String::from("a.bin"),
    };
    let object = |etag: &str| ObjectInfo {
        key: String::from("a.bin"),
        size: 3,
        modified: None,
        etag: Some(etag.to_string()),
    };

    // As the copy left it, the drive's file the same version: nothing to do.
    assert!(matches!(
        decide(
            Some(&written(20)),
            Some(stat(Kind::File, 3, 10, 20)),
            &object("v1")
        ),
        Step::Have
    ));
    // As the copy left it, the drive's file another version: copied over - the copy is the program's.
    assert!(matches!(
        decide(
            Some(&written(20)),
            Some(stat(Kind::File, 3, 10, 20)),
            &object("v2")
        ),
        Step::Copy(_)
    ));
    // The edit that kept the length and put the modification time back: its change time moved. The user's.
    assert!(matches!(
        decide(
            Some(&written(20)),
            Some(stat(Kind::File, 3, 10, 99)),
            &object("v2")
        ),
        Step::Kept
    ));
    // A ledger an older AzDrive wrote has no change time: the length and the time are all there is.
    assert!(matches!(
        decide(
            Some(&written(0)),
            Some(stat(Kind::File, 3, 10, 99)),
            &object("v2")
        ),
        Step::Copy(_)
    ));
    // A system that tells no change time now, against a ledger that recorded one: not the same, the careful side.
    assert!(matches!(
        decide(
            Some(&written(20)),
            Some(stat(Kind::File, 3, 10, 0)),
            &object("v2")
        ),
        Step::Kept
    ));
    // Nothing there: the name is free. A link, a folder: the user's.
    assert!(matches!(decide(None, None, &object("v1")), Step::Copy(_)));
    for kind in [Kind::Link, Kind::Dir, Kind::Other] {
        assert!(matches!(
            decide(
                Some(&written(20)),
                Some(stat(kind, 3, 10, 20)),
                &object("v1")
            ),
            Step::Kept
        ));
    }
}

/// X-DELTA-SYNC4-24. The rescue copy told "the copy nobody touched" by length and modification time: an
/// edit that keeps both (`touch -r` after an in-place write, a fixed-size container) was overwritten by
/// a newer version of the drive's file. The status-change time is in the ledger now; no program sets it
/// back. RED on the old code: the user's edit is gone.
#[cfg(unix)]
#[test]
fn x_delta_sync4_24_an_edit_that_keeps_the_length_and_the_time_is_never_copied_over() {
    let tmp = TempDir::new("dsync4-24-touch");
    let drive = source_with(&tmp, &[("a.bin", b"one")]);
    let folder = tmp.path().join("Azlin rescue").join("Photos");
    let state = tmp.path().join("state").join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    let path = folder.join("a.bin");
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    // The edit: the same length, in place, the modification time put back.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, b"me!").unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(mtime).unwrap();
    drop(file);
    drive.put("a.bin", b"the drive's newer a").unwrap();
    for _ in 0..2 {
        let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
        assert!(again.missing.is_empty(), "{again:?}");
        assert_eq!(again.kept, vec![String::from("a.bin")], "{again:?}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"me!");
    // The control: a copy nobody touched is still refreshed (the old test of AZ-U6 pins the same).
    let untouched = source_with(&tmp, &[("b.bin", b"one")]);
    let state_b = tmp.path().join("state").join("d_y.rescue.json");
    let folder_b = tmp.path().join("copy-b");
    run_rescue(
        &untouched,
        &folder_b,
        NO_PROBE,
        Some(&state_b),
        &mut |_, _| {},
    );
    untouched.put("b.bin", b"the drive's newer b").unwrap();
    let again = run_rescue(
        &untouched,
        &folder_b,
        NO_PROBE,
        Some(&state_b),
        &mut |_, _| {},
    );
    assert!(again.kept.is_empty(), "{again:?}");
    assert_eq!(
        std::fs::read(folder_b.join("b.bin")).unwrap(),
        b"the drive's newer b"
    );
}

/// X-DELTA-SYNC2-10. The rescue copy wrote its ledger whole every max(25, ledger/8) files: a kill (or a
/// power cut) after file 12,000 of a 100,000-file drive lost the entries of up to 12,500 files that
/// had landed, and the next run found each present, took it for the copy's own ("same size") or the
/// user's, and never refreshed it while the bar said done - a later change on the drive did not reach
/// those copies. Each landed file is written down at once now (one small file beside the ledger): a
/// kill loses the file in flight, and the next run knows the version of the rest. The run is cut at
/// the 26th file, one past the ledger's first whole write; the drive's 26th file is written again
/// with the length it had while the app is down. RED on the old code: the next run takes the 26th
/// file for the one it has (the size is all there is) and its bytes stay the old ones.
#[test]
fn x_delta_sync2_10_a_run_cut_between_two_ledger_writes_loses_one_file_not_everything_since() {
    let tmp = TempDir::new("dsync2-10-cut");
    let names: Vec<String> = (0..60).map(|i| format!("f{i:02}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"abc"[..])).collect();
    let drive = Tagged::with(&files);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut heard = 0;
        run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {
            heard += 1;
            // The second report comes at the 26th file: the power goes out there.
            assert!(heard < 2, "the power went out");
        })
    }));
    assert!(cut.is_err(), "the run was cut off");
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(
        kept.written.len(),
        25,
        "the ledger holds the files of its one whole write: {:?}",
        kept.written.keys().collect::<Vec<_>>()
    );
    assert!(
        folder.join("f25.txt").is_file() && !kept.written.contains_key("f25.txt"),
        "the 26th file landed, and the ledger does not know it"
    );
    // The drive's 26th file is written again, to the same length, while nothing runs.
    drive.set("f25.txt", b"xyz");
    let end = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((end.copied, end.total), (60, 60), "{end:?}");
    assert!(end.missing.is_empty() && end.kept.is_empty(), "{end:?}");
    assert_eq!(
        std::fs::read(folder.join("f25.txt")).unwrap(),
        b"xyz",
        "the file that landed before the cut had its version written down: it is copied again"
    );
    assert!(
        end.notes.iter().all(|note| !matches!(note, RescueNote::Unrecorded { .. })),
        "every file was recorded: {:?}",
        end.notes
    );
    // The landed files of the cut-off run were replayed into the ledger and went with the whole
    // write that ended this one - the folder with them.
    assert!(
        !landed_dir(&state).exists(),
        "the journal of the cut-off run is folded and gone"
    );
}

/// X-DELTA-SYNC2-10: what landed is folded into the ledger and leaves no file behind: after a run
/// that ends, the ledger holds every file and the landed files are gone.
#[test]
fn x_delta_sync2_10_the_landed_files_are_folded_into_the_ledger_and_leave_nothing_behind() {
    let tmp = TempDir::new("dsync2-10-fold");
    let names: Vec<String> = (0..30).map(|i| format!("f{i:02}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"abc"[..])).collect();
    let drive = Tagged::with(&files);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    let end = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert_eq!((end.copied, end.total), (30, 30), "{end:?}");
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(kept.written.len(), 30);
    let left: Vec<_> = std::fs::read_dir(landed_dir(&state))
        .map(|entries| entries.filter_map(Result::ok).collect())
        .unwrap_or_default();
    assert!(
        left.is_empty(),
        "the ledger holds them: {:?}",
        left.iter().map(|e| e.path()).collect::<Vec<_>>()
    );
    // And the journal's folder is gone with its files: the run folded at its 25th file and landed
    // five more after that, so the folder was removed and made again on the way and removed at the
    // end. (An empty folder left beside every state was red on the first version of the fold:
    // `x_ar5a_5_the_state_is_written_whole_and_leaves_no_temporary_file`.)
    assert!(
        !landed_dir(&state).exists(),
        "the folder of the landed files went with them"
    );
}

/// X-DELTA-SYNC2-10: a copy whose ledger is gone finds files in its folder that no record says it
/// wrote: it keeps them as they are and says so, instead of calling them "the copy's own" in silence.
#[test]
fn x_delta_sync2_10_files_with_no_record_are_kept_and_said_not_taken_for_the_copys_own() {
    let tmp = TempDir::new("dsync2-10-norecord");
    let drive = Tagged::with(&[("a.txt", b"abc"), ("b.txt", b"def")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    std::fs::remove_file(&state).unwrap();
    let _ = std::fs::remove_dir_all(landed_dir(&state));
    let again = run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    assert!(
        again
            .notes
            .iter()
            .any(|note| matches!(note, RescueNote::Unrecorded { unrecorded: 2 })),
        "{:?}",
        again.notes
    );
}

/// X-DELTA-SYNC2-10: the ledger is also folded by time - the landed files are one small file each, and
/// a long copy must not leave thousands of them - and not when nothing landed.
#[test]
fn x_delta_sync2_10_the_ledger_is_folded_by_count_and_by_time() {
    assert!(!flush_due(1, 1_000, std::time::Duration::from_secs(1)));
    assert!(flush_due(1, 1_000, KEEP_EVERY), "a minute went by");
    assert!(
        !flush_due(0, 1_000, KEEP_EVERY * 10),
        "nothing landed since: nothing to fold"
    );
    assert!(
        flush_due(25, 100, std::time::Duration::ZERO),
        "the count still counts"
    );
    assert!(keep_due(25, 100), "and is the same count as before");
}

/// X-DELTA-AZDRIVE-FILES-34: a rescue state that is there and is not text (a failing disk, a tool's
/// binary) was read as "no state" (`read_to_string(..).ok()?`) and the next whole write of the ledger
/// replaced it: the only record of what the copy wrote was gone. It is set aside whole now, as one
/// that does not parse always was.
#[test]
fn x_delta_azdrive_files_34_a_state_that_is_not_text_is_set_aside_not_replaced() {
    let tmp = TempDir::new("dfiles-34-binary");
    let drive = Tagged::with(&[("a.txt", b"abc")]);
    let folder = tmp.path().join("copy");
    let state = tmp.path().join("d_x.rescue.json");
    let bytes: &[u8] = &[0xff, 0xfe, 0x00, 0x80, b'{'];
    std::fs::write(&state, bytes).unwrap();
    run_rescue(&drive, &folder, NO_PROBE, Some(&state), &mut |_, _| {});
    let aside: Vec<std::path::PathBuf> = std::fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("d_x.rescue.json.damaged-"))
        })
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(
        std::fs::read(&aside[0]).unwrap(),
        bytes,
        "the bytes are kept"
    );
    // The new state is the run's own.
    let kept: Rescue = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(kept.copied, 1);
}
