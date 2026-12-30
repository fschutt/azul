use std::{
    collections::VecDeque,
    sync::{atomic::AtomicBool, Arc, Mutex},
};

use azlin_linkkit::{
    testing::{send_to, Storage, PIECE},
    visit::{Heard, Question, Shown, Stop},
};
use azlin_regbase::{new_key_suite, RequestId};
use azlin_requests::{open, FileState, Joining, Opened};
use azlin_wire::verbs::{LinkOpened, MayLose, Pieces};
use azul_crypto::kem::{kem_keygen_from_seed, KemSecret};

use super::*;
use crate::devices::link_visit::{Carries, Does};

const BASE: &str = "https://drive.azlin.io";

/// What came into the request of Anna's link.
#[derive(Default)]
struct Inbox {
    came: Vec<(RequestUpload, Vec<u8>)>,
    /// What the storage says to the next pieces in place of taking them.
    says: VecDeque<Result<Dropped, NotDone>>,
}

struct Near {
    storage: Storage,
    inbox: Arc<Mutex<Inbox>>,
}

impl Carries for Near {
    fn ask(&mut self, question: &Question, hear: &mut dyn FnMut(Heard<'_>)) {
        let answer = self.storage.answer(question);
        hear(Heard::read(&question.asks, &answer));
    }

    fn send(&mut self, ask: RequestUpload, sealed: Vec<u8>) -> Result<Dropped, NotDone> {
        assert_eq!(ask.length.get(), sealed.len() as u64);
        assert!(ask.hash == pack_name(&sealed) && ask.sender == Setting::Unset);
        let mut inbox = self.inbox.lock().unwrap();
        if let Some(said) = inbox.says.pop_front() {
            return said;
        }
        inbox.came.push((ask, sealed));
        let may_lose = MayLose::OneServer;
        let pieces = Pieces::Home { may_lose };
        Ok(Dropped::Now { pieces })
    }
}

/// Ben has opened a link that takes files.
fn opened(change: impl FnOnce(&mut Storage)) -> (LinkVisit, Arc<Mutex<Inbox>>, Arc<AtomicBool>) {
    let mut storage = Storage::new(
        &[("offer.pdf", b"12 EUR")],
        None,
        None,
        PIECE,
        &mut OsEntropy,
    );
    storage.takes_files(&send_to(1), &mut OsEntropy);
    change(&mut storage);
    let (inbox, stop) = (Arc::<Mutex<Inbox>>::default(), Arc::<AtomicBool>::default());
    let near = Near {
        storage,
        inbox: Arc::clone(&inbox),
    };
    let mut visit = LinkVisit::over(Box::new(near), Storage::link(BASE), None, Arc::clone(&stop));
    visit.go(Does::Look).unwrap();
    visit.go(Does::Open).unwrap();
    (visit, inbox, stop)
}

/// The secret half of the key in [`send_to`]`(1)`, which Anna's device has.
fn secret() -> KemSecret {
    kem_keygen_from_seed(new_key_suite(), &[1; 32]).unwrap().1
}

fn unsealed((ask, sealed): &(RequestUpload, Vec<u8>)) -> Opened {
    open(
        &Policy::strongest(),
        &secret(),
        (&ask.request, &ask.drop),
        sealed,
    )
    .unwrap()
}

fn bytes(length: usize) -> Vec<u8> {
    (0..length).map(|n| (n % 251) as u8).collect()
}

/// What Anna's device makes of the pieces.
fn joined(inbox: &Mutex<Inbox>) -> (String, Vec<u8>) {
    let inbox = inbox.lock().unwrap();
    let (first, others) = inbox.came.split_first().unwrap();
    let head = unsealed(first);
    let Head::First {
        what: What::File { name },
        ..
    } = &head.head
    else {
        panic!("{head:?}")
    };
    assert_eq!(first.0.first, Setting::Unset);
    let mut joining = Joining::begin(first.0.drop, &head.head, head.contents()).unwrap();
    let mut file = head.contents().to_vec();
    for other in others {
        assert_eq!(
            other.0.first,
            Setting::Is(first.0.drop),
            "it counts as one file"
        );
        let piece = unsealed(other);
        assert_eq!(
            joining.piece(&piece.head, piece.contents()),
            Ok(file.len() as u64)
        );
        file.extend_from_slice(piece.contents());
    }
    assert_eq!(joining.state(), FileState::Whole);
    (String::from_utf8(name.as_sent().to_vec()).unwrap(), file)
}

#[test]
fn a_file_of_any_length_arrives_whole() {
    // The last two end where a piece ends, and one byte behind it.
    for (length, pieces) in [
        (0, 1),
        (5, 1),
        (PIECE_MOST, 1),
        (PIECE_MOST * 2, 2),
        (PIECE_MOST * 2 + 1, 3),
    ] {
        let (mut visit, inbox, _) = opened(|_| {});
        let file = bytes(length);
        visit
            .send("offer, signed.pdf", &mut file.as_slice())
            .unwrap();
        assert_eq!(inbox.lock().unwrap().came.len(), pieces, "{length} bytes");
        let (name, came) = joined(&inbox);
        assert_eq!(name, "offer, signed.pdf");
        assert!(came == file, "{length} bytes");
    }
}

/// The later pieces name the first one. When its id is taken they name the one that was drawn after it.
#[test]
fn a_piece_whose_id_is_taken_gets_another_one() {
    let (mut visit, inbox, _) = opened(|_| {});
    inbox.lock().unwrap().says.push_back(Ok(Dropped::IdTaken));
    let file = bytes(PIECE_MOST + 1);
    visit.send("film.mp4", &mut file.as_slice()).unwrap();
    assert!(joined(&inbox).1 == file);
}

/// Before he has let Ben in, Anna's link shows no files, and there is a place for his question.
#[test]
fn whoever_has_to_ask_first_can_send_something() {
    let (mut visit, inbox, _) = opened(|storage| {
        // Once when he looks at the link, and once when he presses the button.
        let request = storage.open.request.clone();
        let ask_first = LinkOpened::AskFirst { request };
        storage.says.extend([ask_first.clone(), ask_first]);
    });
    assert!(visit.files().is_none());
    visit
        .send("who I am.txt", &mut b"Ben Mueller".as_slice())
        .unwrap();
    assert_eq!(joined(&inbox).1, b"Ben Mueller");
}

/// A storage that puts its own request there could read what Ben sends.
#[test]
fn a_file_goes_only_to_whoever_made_the_link() {
    let (mut visit, inbox, _) = opened(|storage| {
        let Setting::Is(request) = &mut storage.open.request else {
            panic!("the link takes files")
        };
        request.id = RequestId::from_bytes([9; 16]);
    });
    let why = visit.send("a.txt", &mut b"hello".as_slice()).unwrap_err();
    assert!(matches!(why, NotSent::WrongKey), "{why}");
    let (mut takes_none, _, _) = opened(|storage| storage.open.request = Setting::Unset);
    let why = takes_none
        .send("a.txt", &mut b"hello".as_slice())
        .unwrap_err();
    assert!(matches!(why, NotSent::TakesNone), "{why}");
    assert!(inbox.lock().unwrap().came.is_empty());
}

#[test]
fn a_file_that_is_not_taken_says_why() {
    let said = [
        (Dropped::Over, "takes no files any more"),
        (Dropped::TooManyFiles, "as many files"),
        (Dropped::TooManyBytes, "as many files"),
        (Dropped::OtherSender, "somebody else"),
        (Dropped::NoFirst, "send it again"),
    ];
    for (said, why) in said {
        let (mut visit, inbox, _) = opened(|_| {});
        inbox.lock().unwrap().says.push_back(Ok(said));
        let told = visit
            .send("a.txt", &mut b"hello".as_slice())
            .unwrap_err()
            .to_string();
        assert!(told.contains(why), "{said:?}: {told}");
    }
    let (mut visit, _, _) = opened(|_| {});
    let why = visit
        .send(&"x".repeat(256), &mut b"hello".as_slice())
        .unwrap_err();
    assert!(matches!(why, NotSent::TooLong), "{why}");
}

#[test]
fn a_transfer_that_the_person_stops_goes_no_further() {
    let (mut visit, inbox, stop) = opened(|_| {});
    /// The person presses Cancel while the third piece is read.
    struct Presses(usize, Arc<AtomicBool>);
    impl Read for Presses {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.0 += out.len();
            self.1.store(self.0 > PIECE_MOST * 2, Ordering::SeqCst);
            out.fill(1);
            Ok(out.len())
        }
    }
    let why = visit.send("endless", &mut Presses(0, stop)).unwrap_err();
    assert!(matches!(why, NotSent::Cancelled), "{why}");
    assert!(inbox.lock().unwrap().came.len() <= 2);
}
