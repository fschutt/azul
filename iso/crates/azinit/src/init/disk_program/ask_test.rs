use std::io::Write as _;

use azlin_proto::{
    disklife::health::{Protocol, SelfTests, TestEntry, TestOutcome},
    inventory::SmartSummary,
};

use super::*;

fn read(xfs: &str, fat: &str) -> Start {
    Start::Read {
        xfs: Some(super::super::Volume {
            label: xfs.into(),
            id: [7; 16],
        }),
        fat: Some(fat.into()),
        holds: super::super::Holds::Something,
    }
}

#[test]
fn a_label_that_no_disk_has_room_for_is_no_answer() {
    let longest = read("azlin-data12", "ELEVEN-LONG");
    assert_eq!(looked_at(longest.clone()).unwrap(), longest);
    assert_eq!(looked_at(Start::Unreadable).unwrap(), Start::Unreadable);
    for wrong in [read("azlin-data123", ""), read("", "TWELVE-LONG-")] {
        assert!(looked_at(wrong.clone()).is_err(), "{wrong:?}");
    }
}

/// A disk that took its program over says that it is another one, that it was read tomorrow, and writes into the terminal of whoever reads the log.
#[test]
fn a_disk_speaks_only_about_itself() {
    let known = DiskHealth {
        label: "azlin-data1".into(),
        dev: "sdb".into(),
        at: 1_000,
        protocol: Protocol::Scsi,
        ..DiskHealth::default()
    };
    let test = TestEntry {
        kind: Some(TestKind::Long),
        outcome: TestOutcome::Passed,
        power_on_hours: 7,
        failing_lba: None,
    };
    let said = DiskHealth {
        label: "azlin-data0".into(),
        dev: "sda".into(),
        at: 2_000_000_000,
        protocol: Protocol::None,
        smart: SmartSummary {
            readable: true,
            reallocated: Some(5),
            ..SmartSummary::default()
        },
        identity: Some(Identity {
            model: "\u{1b}[2J".to_string() + &"m".repeat(1_000),
            firmware: "SN04".into(),
            trim: true,
            rpm: Some(7_200),
            zoned: "none".into(),
        }),
        tests: SelfTests {
            running: true,
            remaining_pct: Some(90),
            log: vec![test.clone(); 1_000],
        },
        predicts_failure: true,
        error: Some("one\ntwo".into()),
    };
    let is = as_known(known.clone(), said.clone());
    assert_eq!(
        (is.label, is.dev, is.at, is.protocol),
        (known.label, known.dev, known.at, known.protocol)
    );
    assert_eq!((is.smart, is.predicts_failure), (said.smart, true));
    let model = " [2J".to_string() + &"m".repeat(NAME_MOST - 4);
    let identity = is.identity.unwrap();
    assert_eq!((identity.model, identity.rpm), (model, Some(7_200)));
    assert_eq!(is.tests.log, vec![test; TESTS_MOST]);
    assert_eq!(is.error.as_deref(), Some("one two"));
}

#[test]
fn an_answer_ends_with_its_line_and_not_before() {
    let (line, mut theirs) = UnixStream::pair().unwrap();
    let program = std::thread::spawn(move || {
        theirs.write_all(b"one").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        theirs.write_all(b" two").unwrap();
    });
    assert_eq!(up_to_the_end(line, LONGEST).unwrap(), b"one two");
    program.join().unwrap();
}

/// A program that says a word now and then would hold init up for good, if each word began the time again.
#[test]
fn a_line_that_does_not_end_is_given_up() {
    let (line, mut theirs) = UnixStream::pair().unwrap();
    let program = std::thread::spawn(move || {
        while theirs.write_all(b".").is_ok() {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let since = Instant::now();
    let error = up_to_the_end(line, Duration::from_millis(200)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(
        since.elapsed() < Duration::from_secs(20),
        "{:?}",
        since.elapsed()
    );
    program.join().unwrap();
}

#[test]
fn more_than_an_answer_is_not_kept() {
    let (line, mut theirs) = UnixStream::pair().unwrap();
    let program = std::thread::spawn(move || while theirs.write_all(&[b'x'; 4096]).is_ok() {});
    let error = up_to_the_end(line, LONGEST).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    program.join().unwrap();
}

#[test]
fn a_disk_is_opened_by_its_name_and_never_by_a_path() {
    for name in ["", "../etc/passwd", "disk/by-id/x", ".."] {
        let error = open(name, OFlags::empty()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}");
    }
    // a name that no device has is an answer, and no fault of the node
    assert_eq!(start_of("no-such-disk").unwrap(), Start::Unreadable);
}

/// init's main loop takes the exit of every child. A program that is done in a few milliseconds can be gone before this thread gets a handle for it. Its
/// answer counts all the same: without it, a data disk would not be mounted at the start of the server.
#[cfg(target_os = "linux")]
#[test]
fn a_program_that_has_ended_already_is_gone_and_no_fault() {
    let mut child = Command::new("/proc/self/exe")
        .arg("--list")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let number = child.id();
    assert!(matches!(process_of(number), Ok(Process::Runs(_))));
    child.wait().unwrap();
    assert!(matches!(process_of(number), Ok(Process::IsGone)));
}
