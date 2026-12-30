use std::{
    cell::{Cell, RefCell},
    num::NonZeroU32,
};

use azlin_regbase::{new_key_suite, sign_sender, DocumentKey, RequestId};
use azlin_requests::{seal, Rest, Sending, PIECE_MOST};
use azlin_seams::{AccountId, ByteCount, Entropy, EntropyError, MemberId};
use azlin_spaces::{Actor, FileRequest};
use azul_crypto::{kem::kem_keygen_from_seed, Rng, RngError};
use azul_storage::{testing::TempDir, LocalDrive};

use super::*;

/// Random bytes that are 1, 2, 3 and so on.
struct Counting(u8);

impl Counting {
    fn next(&mut self, out: &mut [u8]) {
        for byte in out {
            self.0 = self.0.wrapping_add(1);
            *byte = self.0;
        }
    }
}

impl Rng for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.next(out);
        Ok(())
    }
}

impl Entropy for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.next(out);
        Ok(())
    }
}

const REQUEST: RequestId = RequestId::from_bytes([7; 16]);

fn drop_id(n: u8) -> DropId {
    DropId::from_bytes([n; 16])
}

fn sender(n: u8) -> DocumentKey {
    DocumentKey::generate(&mut Counting(n)).unwrap()
}

/// The two halves of the key number `n` of the request.
fn key(n: u8) -> (SealPublic, KemSecret) {
    let (public, secret) = kem_keygen_from_seed(new_key_suite(), &[n; 32]).unwrap();
    (SealPublic::new(public.suite, public.bytes).unwrap(), secret)
}

/// When all pieces of the tests have come.
const CAME: LeaderTime = LeaderTime::from_secs(6 * 3600);
/// So late that no other piece of a mail is on its way.
const LATER: LeaderTime = LeaderTime::from_secs(CAME.as_secs() + PIECES_COME_WITHIN.as_secs());

/// The request of Anna's mailbox. Only the mail server, which has the key `sender(1)`, may put something there.
fn request() -> RequestRow {
    RequestRow {
        request: FileRequest {
            request: REQUEST,
            key: key(1).0,
            writer: Some(sender(1).public().clone()),
            expires: None,
            most_files: NonZeroU32::new(1_000).unwrap(),
            most_bytes: ByteCount::new(1 << 40),
        },
        made_at: LeaderTime::from_secs(1),
        by: Actor {
            account: AccountId::from_bytes([1; 16]),
            member: MemberId::from_bytes([1; 16]),
        },
        set_at: LeaderTime::from_secs(1),
        ended_at: None,
    }
}

/// A mail at 5 o'clock, unread, in the inbox.
fn plain() -> Mail {
    Mail::new(LeaderTime::from_secs(5 * 3600), Folder::Inbox, &[], None)
}

/// The request in the storage. It can also do what a bad storage does.
#[derive(Default)]
struct InMemory {
    there: RefCell<Vec<(Lying, Vec<u8>)>>,
    reads: Cell<usize>,
    /// The next deletion gets no answer.
    fails: Cell<bool>,
    /// The storage lists this piece and does not give it.
    hides: Cell<Option<DropId>>,
    /// A court has put the space on hold.
    keeps: Cell<bool>,
}

impl InMemory {
    /// What the mail server sends: one sealed piece with its signature.
    fn put(&self, drop: u8, first: Option<u8>, by: &DocumentKey, to: &SealPublic, head: &Head, contents: &[u8]) {
        let drop = drop_id(drop);
        let sealed = seal(&Policy::strongest(), to, (&REQUEST, &drop), head, contents, &mut Counting(3)).unwrap();
        let sent = Sent {
            request: REQUEST,
            drop,
            length: sealed.len() as u64,
            hash: pack_name(&sealed),
        };
        let lying = Lying {
            listed: Listed {
                sent,
                first: first.map(drop_id),
                at: CAME,
            },
            signatures: Some(sign_sender(&sent, by, &mut Counting(9)).unwrap()),
            noted: Noted::No,
        };
        self.there.borrow_mut().push((lying, sealed));
    }

    /// A mail of one piece.
    fn mail(&self, drop: u8, mail: Mail, raw: &[u8]) {
        let head = Head::First {
            what: What::Mail(mail),
            more: None,
        };
        self.put(drop, None, &sender(1), &key(1).0, &head, raw);
    }

    /// Takes a piece out and gives it back.
    fn take(&self, drop: u8) -> (Lying, Vec<u8>) {
        let mut there = self.there.borrow_mut();
        let at = there.iter().position(|(lying, _)| lying.listed.sent.drop == drop_id(drop)).unwrap();
        there.remove(at)
    }

    fn drops(&self) -> Vec<DropId> {
        self.there.borrow().iter().map(|(lying, _)| lying.listed.sent.drop).collect()
    }
}

impl Inbox for InMemory {
    fn list(&self) -> Result<Vec<Lying>, DriveError> {
        Ok(self.there.borrow().iter().map(|(lying, _)| lying.clone()).collect())
    }

    fn read(&self, piece: &Sent) -> Result<Option<Vec<u8>>, DriveError> {
        self.reads.set(self.reads.get() + 1);
        if self.hides.get() == Some(piece.drop) {
            return Ok(None);
        }
        let there = self.there.borrow();
        let found = there.iter().find(|(lying, _)| lying.listed.sent.drop == piece.drop);
        Ok(found.map(|(_, sealed)| sealed.clone()))
    }

    fn delete(&self, pieces: &[Sent]) -> Result<Vec<Sent>, DriveError> {
        if self.fails.take() {
            return Err(DriveError::Transport(String::from("no answer")));
        }
        if self.keeps.get() {
            return Ok(pieces.to_vec());
        }
        self.there.borrow_mut().retain(|(lying, _)| !pieces.contains(&lying.listed.sent));
        Ok(Vec::new())
    }
}

/// Anna's drive, in a folder.
struct Anna {
    folder: TempDir,
    drive: LocalDrive,
    program: MailIn,
}

impl Anna {
    fn new(test: &str) -> Anna {
        let folder = TempDir::new(test);
        let drive = LocalDrive::new(folder.path());
        Anna {
            folder,
            drive,
            program: MailIn::default(),
        }
    }

    fn pass(&mut self, inbox: &InMemory) -> Result<TakenIn, DriveError> {
        self.pass_at(inbox, LATER)
    }

    fn pass_at(&mut self, inbox: &InMemory, now: LeaderTime) -> Result<TakenIn, DriveError> {
        self.program.pass(inbox, &request(), Some(&key(1).1), now, &self.drive)
    }

    /// The mails in a folder.
    fn mails(&self, folder: &str) -> Vec<Vec<u8>> {
        let Ok(entries) = std::fs::read_dir(self.folder.path().join("mail").join(folder)) else {
            return Vec::new();
        };
        let mut mails: Vec<Vec<u8>> = entries
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "eml"))
            .map(|path| std::fs::read(path).unwrap())
            .collect();
        mails.sort();
        mails
    }
}

/// Why the things in the request stay, in the order of the answer.
fn whys(taken: &TakenIn) -> Vec<Stays> {
    taken.stay.iter().map(|stay| stay.why).collect()
}

#[test]
fn a_mail_goes_into_its_folder_and_out_of_the_request() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-folder"));
    let seen = [String::from("$seen")];
    let at = LeaderTime::from_secs(5);
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    inbox.mail(2, Mail::new(at, Folder::Junk, &[], None), b"Subject: junk\r\n\r\n");
    let work = Folder::Other(String::from("Work/2026"));
    inbox.mail(3, Mail::new(at, work, &seen, Some("anna@example.org")), b"Subject: work\r\n\r\n");

    let taken = anna.pass(&inbox).unwrap();

    assert_eq!(taken, TakenIn { delivered: 3, stay: Vec::new() });
    assert_eq!(anna.mails("Inbox"), [b"Subject: one\r\n\r\n".to_vec()]);
    assert_eq!(anna.mails("Spam"), [b"Subject: junk\r\n\r\n".to_vec()]);
    assert_eq!(anna.mails("Work/2026"), [b"Subject: work\r\n\r\n".to_vec()]);
    let name = crate::azlin::object_name(b"Subject: work\r\n\r\n", 5);
    let id = name.strip_suffix(".eml").unwrap();
    anna.drive.head(&crate::azlin::marker_key(id, crate::azlin::SEEN)).unwrap();
    anna.drive.head(&crate::azlin::box_marker_key(id, "anna@example.org")).unwrap();
    assert_eq!(inbox.drops(), []);
}

/// The disk of the computer is full, or the storage did not take the file: the request has the only copy.
#[test]
fn a_mail_that_the_drive_did_not_take_stays_in_the_request() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-no-drive"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    // A file is in the way of the folder.
    std::fs::write(anna.folder.path().join("mail"), b"").unwrap();

    assert!(anna.pass(&inbox).is_err());

    assert_eq!(inbox.drops(), [drop_id(1)]);
}

/// The mail server sends a mail of 9 MiB, and its second piece comes a minute later.
#[test]
fn a_mail_with_one_piece_missing_is_in_no_folder_and_is_not_deleted() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-pieces"));
    let raw: Vec<u8> = (0..2 * PIECE_MOST + 10).map(|at| (at % 251) as u8).collect();
    let (head, sending) = Sending::begin(drop_id(5), What::Mail(plain()), &mut Counting(1)).unwrap();
    let (second, sending) = sending.piece(Rest::More).unwrap();
    let (third, end) = sending.unwrap().piece(Rest::Last).unwrap();
    assert!(end.is_none());
    let server = sender(1);
    let to = key(1).0;
    // The ids are drawn, so the list does not have the pieces in their order.
    inbox.put(2, Some(5), &server, &to, &third, &raw[2 * PIECE_MOST..]);
    inbox.put(3, Some(5), &server, &to, &second, &raw[PIECE_MOST..2 * PIECE_MOST]);
    inbox.put(5, None, &server, &to, &head, &raw[..PIECE_MOST]);
    let late = inbox.take(3);

    let taken = anna.pass(&inbox).unwrap();

    assert_eq!(whys(&taken), [Stays::NotComplete { there: 2, of: Some(3) }]);
    assert_eq!(taken.delivered, 0);
    assert_eq!(anna.mails("Inbox"), Vec::<Vec<u8>>::new());
    assert_eq!(inbox.drops(), [drop_id(2), drop_id(5)]);

    // It is not fetched again each minute.
    let reads = inbox.reads.get();
    assert_eq!(anna.pass(&inbox).unwrap(), taken);
    assert_eq!(inbox.reads.get(), reads);

    inbox.there.borrow_mut().push(late);
    assert_eq!(anna.pass(&inbox).unwrap(), TakenIn { delivered: 1, stay: Vec::new() });
    assert!(anna.mails("Inbox") == [raw], "the pieces are joined in another order");
    assert_eq!(inbox.drops(), []);
}

/// A mail program that runs only for some minutes each day hears of it too: the servers say when the pieces came.
#[test]
fn missing_pieces_are_on_their_way_for_an_hour_after_the_newest_one() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-on-its-way"));
    let (head, sending) = Sending::begin(drop_id(5), What::Mail(plain()), &mut Counting(1)).unwrap();
    let (second, _) = sending.piece(Rest::More).unwrap();
    let raw = vec![1; PIECE_MOST];
    inbox.put(5, None, &sender(1), &key(1).0, &head, &raw);
    // The first piece of this mail is not there.
    let (_, other) = Sending::begin(drop_id(6), What::Mail(plain()), &mut Counting(70)).unwrap();
    let (end, _) = other.piece(Rest::Last).unwrap();
    inbox.put(7, Some(6), &sender(1), &key(1).0, &end, b"more");

    let nearly = LeaderTime::from_secs(LATER.as_secs() - 1);
    // The servers do not have the same second: a piece can seem to come from the future.
    let before = LeaderTime::from_secs(CAME.as_secs() - 1);
    for early in [before, CAME, nearly] {
        assert_eq!(whys(&anna.pass_at(&inbox, early).unwrap()), [Stays::OnItsWay; 2]);
    }
    let missing = [Stays::NotComplete { there: 1, of: None }, Stays::NoFirst];
    assert_eq!(whys(&anna.pass(&inbox).unwrap()), missing);

    // The mail server goes on, and the hour begins anew for this mail alone.
    inbox.put(8, Some(5), &sender(1), &key(1).0, &second, &raw);
    inbox.there.borrow_mut().last_mut().unwrap().0.listed.at = nearly;
    assert_eq!(whys(&anna.pass(&inbox).unwrap()), [Stays::OnItsWay, Stays::NoFirst]);
}

/// Somebody has taken over the storage and puts a mail of his own into the list.
#[test]
fn a_mail_that_the_mail_server_did_not_sign_is_in_no_folder() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-forged"));
    let head = Head::First {
        what: What::Mail(plain()),
        more: None,
    };
    inbox.put(1, None, &sender(2), &key(1).0, &head, b"Subject: pay now\r\n\r\n");
    inbox.put(2, None, &sender(1), &key(1).0, &head, b"Subject: pay now\r\n\r\n");
    inbox.there.borrow_mut()[1].0.signatures = None;

    let taken = anna.pass(&inbox).unwrap();

    let by_hand = [WhyByHand::SignedByAnother, WhyByHand::NotSigned].map(Stays::ByHand);
    assert_eq!((taken.delivered, whys(&taken)), (0, by_hand.to_vec()));
    assert_eq!(anna.mails("Inbox"), Vec::<Vec<u8>>::new());
    assert_eq!(inbox.drops().len(), 2);

    // A request for everybody is for files. Whoever knows its address could write mails in anybody's name.
    let mut open_to_all = request();
    open_to_all.request.writer = None;
    let taken = anna.program.pass(&inbox, &open_to_all, Some(&key(1).1), LATER, &anna.drive).unwrap();
    assert_eq!((taken.delivered, whys(&taken)), (0, vec![Stays::NoSender; 2]));
}

/// The piece of a stranger beside the pieces of a mail: the mail comes, and his piece stays.
#[test]
fn a_piece_that_is_none_of_the_mail_does_not_stop_it() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-other-piece"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    let (_, other) = Sending::begin(drop_id(1), What::Mail(plain()), &mut Counting(50)).unwrap();
    let (later, _) = other.piece(Rest::Last).unwrap();
    inbox.put(4, Some(1), &sender(1), &key(1).0, &later, b"more");

    let taken = anna.pass(&inbox).unwrap();

    assert_eq!((taken.delivered, whys(&taken)), (1, vec![Stays::DoesNotFit]));
    assert_eq!(anna.mails("Inbox"), [b"Subject: one\r\n\r\n".to_vec()]);
    assert_eq!(inbox.drops(), [drop_id(4)]);
    assert_eq!(whys(&anna.pass(&inbox).unwrap()), [Stays::NoFirst]);
}

/// The computer loses its network between writing and deleting.
#[test]
fn a_mail_comes_once_when_its_deletion_got_no_answer() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-once"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    inbox.fails.set(true);

    assert!(anna.pass(&inbox).is_err());
    assert_eq!(inbox.drops(), [drop_id(1)]);

    assert_eq!(anna.pass(&inbox).unwrap().delivered, 1);
    assert_eq!(anna.mails("Inbox").len(), 1);
    assert_eq!(inbox.drops(), []);
}

/// During a lawsuit nothing in the space is deleted. The mail is there all the same, once, and it is not fetched each minute.
#[test]
fn a_mail_whose_pieces_the_storage_keeps_comes_once() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-kept"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    inbox.keeps.set(true);

    let taken = anna.pass(&inbox).unwrap();
    assert_eq!((taken.delivered, whys(&taken)), (1, vec![Stays::Kept]));
    let reads = inbox.reads.get();

    let taken = anna.pass(&inbox).unwrap();
    assert_eq!((taken.delivered, whys(&taken)), (0, vec![Stays::Kept]));
    assert_eq!(inbox.reads.get(), reads);
    assert_eq!(anna.mails("Inbox").len(), 1);
}

/// The storage was set back to a copy of last week, and a mail that Anna has deleted since then lies there again.
#[test]
fn a_mail_that_was_seen_to_and_came_back_is_deleted_again() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-back"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    inbox.there.borrow_mut()[0].0.noted = Noted::Done;

    assert_eq!(anna.pass(&inbox).unwrap(), TakenIn::default());
    assert_eq!(anna.mails("Inbox"), Vec::<Vec<u8>>::new());
    assert_eq!(inbox.drops(), []);
}

#[test]
fn other_bytes_than_the_signed_ones_are_no_mail() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-changed"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    inbox.there.borrow_mut()[0].1[40] ^= 1;

    assert_eq!(whys(&anna.pass(&inbox).unwrap()), [Stays::Changed]);
    assert_eq!(inbox.drops(), [drop_id(1)]);

    // Another server has the right ones, so it is read again.
    inbox.there.borrow_mut()[0].1[40] ^= 1;
    assert_eq!(anna.pass(&inbox).unwrap().delivered, 1);
}

/// A new phone gets the key of the space a moment after it comes in. Until then the mails wait.
#[test]
fn without_the_key_of_the_request_everything_stays_until_it_comes() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-no-key"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");

    let taken = anna.program.pass(&inbox, &request(), None, LATER, &anna.drive).unwrap();
    assert_eq!(whys(&taken), [Stays::NotOpened]);
    assert_eq!(inbox.drops(), [drop_id(1)]);

    assert_eq!(anna.pass(&inbox).unwrap().delivered, 1);
}

/// Somebody has given the mail server a key of his own. Anna does not hear of a broken file: she hears that this server was given a false key.
#[test]
fn a_file_for_a_false_key_is_an_alarm() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-false-key"));
    let head = Head::First {
        what: What::Mail(plain()),
        more: None,
    };
    inbox.put(1, None, &sender(1), &key(2).0, &head, b"Subject: one\r\n\r\n");

    // each pass says it again, and nothing is thrown away
    for _ in 0..2 {
        let taken = anna.pass(&inbox).unwrap();
        assert_eq!(taken.delivered, 0);
        assert_eq!(whys(&taken), [Stays::FalseKey]);
        assert_eq!(taken.stay[0].sender, Some(sender(1).public().id()));
    }
    assert_eq!(inbox.drops(), [drop_id(1)]);
}

/// Anna's phone takes a mail in while her computer does the same.
#[test]
fn a_mail_that_another_device_has_just_taken_is_no_trouble() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-two-devices"));
    inbox.mail(1, plain(), b"Subject: one\r\n\r\n");
    inbox.hides.set(Some(drop_id(1)));

    assert_eq!(anna.pass(&inbox).unwrap(), TakenIn::default());

    // The list still has it one pass later: this storage hides a mail.
    assert_eq!(whys(&anna.pass(&inbox).unwrap()), [Stays::NotGiven]);
}

#[test]
fn a_file_is_no_mail() {
    let (inbox, mut anna) = (InMemory::default(), Anna::new("mail-in-file"));
    let head = Head::First {
        what: What::File {
            name: azlin_requests::SentName::new("meter.jpg").unwrap(),
        },
        more: None,
    };
    inbox.put(1, None, &sender(1), &key(1).0, &head, b"a picture");

    assert_eq!(whys(&anna.pass(&inbox).unwrap()), [Stays::NoMail]);
    assert_eq!(inbox.drops(), [drop_id(1)]);
}
