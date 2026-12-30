use azlin_client::Claimed;
use azlin_linkkit::testing::{Storage, TurnedAround, DEVICE, PIECE};
use azlin_wire::{
    refuse::{Forbidden, WhyForbidden},
    verbs::HowMuch,
};

use super::*;

const BASE: &str = "https://drive.azlin.io";

/// The storage of the test in place of the connections.
struct Near {
    storage: Storage,
    /// The credential runs out before the question with this number for a part of a file.
    ends_before: Option<usize>,
    parts: usize,
    /// From here on no answer comes.
    silent_after: Option<usize>,
}

impl Carries for Near {
    fn ask(&mut self, question: &Question, hear: &mut dyn FnMut(Heard<'_>)) {
        // The list of the files is read to its end, and a file part by part.
        if matches!(&question.asks, Asks::Read(asked) if asked.much != HowMuch::ToTheEnd) {
            self.parts += 1;
            if self.ends_before == Some(self.parts) {
                self.storage.credentials += 1;
            }
            if self.silent_after.is_some_and(|after| self.parts > after) {
                return hear(Heard::Lost);
            }
        }
        let answer = self.storage.answer(question);
        hear(Heard::read(&question.asks, &answer));
    }

    fn send(&mut self, ask: RequestUpload, _sealed: Vec<u8>) -> Result<Dropped, NotDone> {
        panic!("these visits send no file: {ask:?}")
    }
}

fn near(storage: Storage) -> Near {
    Near {
        storage,
        ends_before: None,
        parts: 0,
        silent_after: None,
    }
}

fn storage(files: &[(&str, &[u8])], password: Option<&str>) -> Storage {
    Storage::new(files, password, None, PIECE, &mut OsEntropy)
}

fn visit(near: Near) -> LinkVisit {
    LinkVisit::over(Box::new(near), Storage::link(BASE), None, Arc::default())
}

fn long() -> Vec<u8> {
    (0..PIECE * 3 + 7).map(|n| (n % 251) as u8).collect()
}

#[test]
fn a_link_with_a_password_is_opened_and_its_files_are_read() {
    let film = long();
    let files: [(&str, &[u8]); 2] = [("a.txt", b"hello"), ("film.mp4", &film)];
    let mut visit = visit(near(storage(&files, Some("apple tree"))));
    let shown = visit.go(Does::Look).unwrap();
    let Shown::Front(front) = shown else {
        panic!("{shown:?}")
    };
    assert_eq!(front.title, None, "the title comes with the files");
    assert!(matches!(
        visit.go(Does::Open),
        Ok(Shown::Password { wrong: None })
    ));
    assert!(matches!(
        visit.go(Does::Password(Zeroizing::new("pear tree".into()))),
        Ok(Shown::Password { wrong: Some(_) })
    ));
    assert!(visit.files().is_none());
    assert!(matches!(
        visit.go(Does::Password(Zeroizing::new("apple tree".into()))),
        Ok(Shown::Files(_))
    ));

    for (at, (name, bytes)) in files.iter().enumerate() {
        assert_eq!(visit.files().unwrap().list.files[at].name, *name);
        let mut out = Vec::new();
        visit.read(at, &mut out, &TurnedAround).unwrap();
        assert!(out == *bytes, "{name}");
    }
    let why = visit.read(2, &mut Vec::new(), &TurnedAround).unwrap_err();
    assert!(matches!(why, NoFile::NotThere), "{why}");
}

/// A film takes longer than the credential is good for.
#[test]
fn a_file_is_read_on_when_the_credential_runs_out_in_the_middle() {
    let film = long();
    let mut near = near(storage(&[("film.mp4", &film)], None));
    near.ends_before = Some(3);
    let mut visit = visit(near);
    visit.go(Does::Look).unwrap();
    visit.go(Does::Open).unwrap();
    let mut out = Vec::new();
    visit.read(0, &mut out, &TurnedAround).unwrap();
    assert!(out == film);
}

#[test]
fn a_file_that_does_not_come_whole_is_no_file() {
    let film = long();
    let opened = |near: Near| {
        let mut visit = visit(near);
        visit.go(Does::Look).unwrap();
        visit.go(Does::Open).unwrap();
        visit
    };
    // The storage gives other bytes for one of the pieces.
    let mut other = storage(&[("film.mp4", &film)], None);
    for pack in other.packs.values_mut() {
        let middle = pack.len() / 2;
        pack[middle] ^= 1;
    }
    let why = opened(near(other))
        .read(0, &mut Vec::new(), &TurnedAround)
        .unwrap_err();
    assert!(
        matches!(why, NoFile::Unreadable(Unreadable::Changed)),
        "{why}"
    );

    let mut silent = near(storage(&[("film.mp4", &film)], None));
    silent.silent_after = Some(2);
    let why = opened(silent)
        .read(0, &mut Vec::new(), &TurnedAround)
        .unwrap_err();
    assert!(matches!(why, NoFile::Stopped(Stop::NoConnection)), "{why}");

    let mut closed = opened(near(storage(&[("film.mp4", &film)], None)));
    closed.stop.store(true, Ordering::SeqCst);
    let why = closed.read(0, &mut Vec::new(), &TurnedAround).unwrap_err();
    assert!(matches!(why, NoFile::Cancelled), "{why}");
}

/// Without the number of before, each visit would count as another device.
#[test]
fn a_device_has_one_number_for_a_link() {
    let counts = || {
        let mut storage = storage(&[("a.txt", b"hello")], None);
        storage.counts_devices = true;
        storage
    };
    let mut first = visit(near(counts()));
    first.go(Does::Look).unwrap();
    assert_eq!(first.number(), None);
    assert!(matches!(first.go(Does::Open), Ok(Shown::Files(_))));
    let number = first.number().unwrap();
    assert_ne!(number, DEVICE);

    let mut again = LinkVisit::over(
        Box::new(near(counts())),
        Storage::link(BASE),
        Some(number),
        Arc::default(),
    );
    again.go(Does::Look).unwrap();
    assert!(matches!(again.go(Does::Open), Ok(Shown::Files(_))));
    assert_eq!(again.number(), Some(number));
}

#[test]
fn an_envelope_says_that_the_program_is_too_old() {
    let storage = Storage::new(
        &[("a.txt", b"hello")],
        None,
        Some(&[4; 32]),
        PIECE,
        &mut OsEntropy,
    );
    let mut visit = visit(near(storage));
    visit.go(Does::Look).unwrap();
    let shown = visit.go(Does::Open).unwrap();
    assert!(matches!(shown, Shown::Stopped(Stop::Newer)), "{shown:?}");
}

/// A server that ends the connection says less than one that refuses, and the person reads another sentence.
#[test]
fn what_stands_in_the_way_of_a_connection_is_heard() {
    let look = Asks::Resolve(match Visit::new(Storage::link(BASE), Program::App).next() {
        Next::Ask(Question {
            asks: Asks::Resolve(asks),
            ..
        }) => asks,
        other => panic!("{other:?}"),
    });
    assert_eq!(silence(&look, NotDone::NoAnswer(Lost::Late)), Heard::Lost);
    assert_eq!(silence(&look, NotDone::NoNode(NoLink::Silent)), Heard::Lost);
    assert_eq!(silence(&look, NotDone::NoAnswer(Lost::Odd)), Heard::Odd);
    let why = WhyForbidden::Expired;
    let why = Refusal::from(Forbidden { why });
    let refused = NotDone::NoNode(NoLink::Refused(Claimed::of(why.clone())));
    assert_eq!(
        silence(&look, refused),
        Heard::Resolved(Answered::Refused(why), &[])
    );
}
