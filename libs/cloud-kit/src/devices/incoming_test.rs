//! Ben sends with the program of a visitor, and Anna's laptop takes in with the key of her request. Only the storage between them is in memory.

use std::sync::{atomic::AtomicBool, Arc, Mutex};

use azlin_client::NotDone;
use azlin_linkkit::{
    request::SendTo,
    testing::{send_to, Packs, Storage},
    visit::{Heard, Question},
    LinkUrl,
};
use azlin_regbase::new_key_suite;
use azlin_requests::{seal, Mail, Sending};
use azlin_seams::{AccountId, ByteCount, MemberId};
use azlin_spaces::{Actor, FileRequest};
use azlin_wire::{
    ids::ObjectName,
    values::{ObjectLength, Setting, Switch},
    verbs::{Audience, Dropped, LinkKind, MayLose, Pieces, RequestUpload},
};
use azul_crypto::{kem::kem_keygen_from_seed, rng::OsRng};
use azul_storage::{ctl::Quiet, testing::TempDir, LocalDrive};

use super::*;
use crate::devices::{
    link_visit::{Carries, Does, LinkVisit},
    links::Share,
    links_memory::LinksInMemory,
};

const BASE: &str = "https://drive.azlin.io";
/// The number of Anna's request, from which its key is made.
const REQUEST: u8 = 1;

/// What lies in Anna's request.
#[derive(Default)]
struct Lying {
    files: Vec<(RequestUpload, Vec<u8>)>,
    /// The storage keeps everything.
    stays: bool,
    /// It lists these and does not give them.
    hides: Vec<DropId>,
}

type Request = Arc<Mutex<Lying>>;

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// The end of Anna, who reads the list of what came.
struct Reads(Request);

impl Inbox for Reads {
    fn files(&self, request: RequestId) -> Result<Vec<Came>, Fault> {
        let lying = self.0.lock().unwrap();
        let listed = |(second, (ask, _)): (usize, &(RequestUpload, Vec<u8>))| Came {
            listed: Listed {
                sent: sent(ask),
                first: match ask.first {
                    Setting::Is(first) => Some(first),
                    Setting::Unset => None,
                },
                at: at(second as u64),
            },
            signatures: None,
        };
        let files = lying.files.iter().enumerate().map(listed);
        Ok(files
            .filter(|came| came.listed.sent.request == request)
            .collect())
    }

    fn read(&self, piece: &Sent) -> Result<Option<Vec<u8>>, Fault> {
        let lying = self.0.lock().unwrap();
        if lying.hides.contains(&piece.drop) {
            return Ok(None);
        }
        let found = lying.files.iter().find(|(ask, _)| ask.drop == piece.drop);
        Ok(found.map(|(_, bytes)| bytes.clone()))
    }

    fn delete(&self, pieces: &[Sent]) -> Result<Vec<Sent>, Fault> {
        let mut lying = self.0.lock().unwrap();
        if lying.stays {
            return Ok(pieces.to_vec());
        }
        lying.files.retain(|(ask, _)| !pieces.contains(&sent(ask)));
        Ok(Vec::new())
    }
}

fn sent(ask: &RequestUpload) -> Sent {
    Sent {
        request: ask.request,
        drop: ask.drop,
        length: ask.length.get(),
        hash: ask.hash,
    }
}

/// The end of Ben, who sees a link.
struct Near {
    storage: Storage,
    request: Request,
}

impl Carries for Near {
    fn ask(&mut self, question: &Question, hear: &mut dyn FnMut(Heard<'_>)) {
        let answer = self.storage.answer(question);
        hear(Heard::read(&question.asks, &answer));
    }

    fn send(&mut self, ask: RequestUpload, sealed: Vec<u8>) -> Result<Dropped, NotDone> {
        self.request.lock().unwrap().files.push((ask, sealed));
        let may_lose = MayLose::OneServer;
        let pieces = Pieces::Home { may_lose };
        Ok(Dropped::Now { pieces })
    }
}

/// Anna's link "Photos of the party", which shows no file and takes some, and the storage as a visitor sees it.
fn asks() -> (LinkUrl, Storage) {
    let (memory, to) = (Arc::new(LinksInMemory::default()), send_to(REQUEST));
    let mut share = Share::new(LinkKind::FolderLive, Audience::Anyone);
    share.title = Some("Photos of the party");
    share.options.upload = Switch::On;
    share.request = Some(&to);
    let made = memory.links().make(share).unwrap();
    let inside = memory.inside();
    let (ask, parts) = inside.created[0].clone();
    let ObjectName::Pack { id } = &ask.manifest else {
        panic!("{:?}", ask.manifest)
    };
    let list = inside.lists[id].clone();
    let storage = Storage::after(ask, &parts, list, Packs::new());
    (made.address(BASE).unwrap(), storage)
}

/// The request in the signed list of Anna's space.
fn row() -> RequestRow {
    let SendTo { request, key } = send_to(REQUEST);
    RequestRow {
        request: FileRequest {
            request,
            key,
            writer: None,
            expires: None,
            most_files: FileRequest::START_FILES,
            most_bytes: FileRequest::START_SIZE,
        },
        made_at: at(0),
        by: Actor {
            account: AccountId::from_bytes([1; 16]),
            member: MemberId::from_bytes([1; 16]),
        },
        set_at: at(0),
        ended_at: None,
    }
}

struct World {
    request: Request,
    anna: Incoming,
    folder: TempDir,
}

impl World {
    fn new() -> World {
        let request = Request::default();
        let (_, secret) = kem_keygen_from_seed(new_key_suite(), &[REQUEST; 32]).unwrap();
        World {
            anna: Incoming {
                inbox: Box::new(Reads(Arc::clone(&request))),
                row: row(),
                secret: Some(secret),
            },
            request,
            folder: TempDir::new("incoming"),
        }
    }

    /// Ben opens the link and sends a file.
    fn ben_sends(&self, name: &str, file: &[u8]) {
        let (link, storage) = asks();
        let near = Near {
            storage,
            request: Arc::clone(&self.request),
        };
        let mut visit = LinkVisit::over(Box::new(near), link, None, Arc::<AtomicBool>::default());
        visit.go(Does::Look).unwrap();
        visit.go(Does::Open).unwrap();
        let files = visit.files().unwrap();
        assert_eq!(files.title.as_deref(), Some("Photos of the party"));
        assert!(files.list.files.is_empty(), "he sees no file of Anna's");
        visit.send(name, &mut { file }).unwrap();
    }

    /// Something that no program of ours sends.
    fn somebody_sends(
        &self,
        number: u8,
        first: Option<DropId>,
        head: &Head,
        contents: &[u8],
    ) -> DropId {
        let (to, drop) = (send_to(REQUEST), DropId::from_bytes([number; 16]));
        let about = (&to.request, &drop);
        let sealed = seal(
            &Policy::strongest(),
            &to.key,
            about,
            head,
            contents,
            &mut OsRng,
        )
        .unwrap();
        let ask = RequestUpload {
            request: to.request,
            drop,
            length: ObjectLength::new(sealed.len() as u64).unwrap(),
            hash: pack_name(&sealed),
            sender: Setting::Unset,
            first: first.map_or(Setting::Unset, Setting::Is),
        };
        self.request.lock().unwrap().files.push((ask, sealed));
        drop
    }

    fn drive(&self) -> LocalDrive {
        LocalDrive::without_manifest(self.folder.path())
    }

    fn only(&self) -> SentFile {
        let files = self.anna.files().unwrap();
        assert_eq!(files.len(), 1, "{files:?}");
        files.into_iter().next().unwrap()
    }

    fn keeps(&self, file: &SentFile) -> Result<Kept, NotKept> {
        let name = match self.anna.called(file).unwrap() {
            SentAs::By(name) | SentAs::Instead { name, .. } => name,
            SentAs::Closed(_) => SharedName::new("unknown").unwrap(),
        };
        self.anna.keep(file, &self.drive(), "", &name, &Quiet)
    }

    fn lying(&self) -> usize {
        self.request.lock().unwrap().files.len()
    }
}

fn bytes(length: usize) -> Vec<u8> {
    (0..length).map(|n| (n % 251) as u8).collect()
}

fn file(name: &str) -> What {
    What::File {
        name: SentName::new(name).unwrap(),
    }
}

/// From the button "Send files" of the visitor to the file in Anna's folder.
#[test]
fn a_visitor_sends_a_file_and_the_owner_keeps_it() {
    let world = World::new();
    world.ben_sends("IMG 1.jpg", b"the party");
    let sent = world.only();
    assert_eq!((sent.doubt, sent.at), (None, at(0)));
    let name = SharedName::new("IMG 1.jpg").unwrap();
    assert_eq!(world.anna.called(&sent), Ok(SentAs::By(name)));
    assert!(
        world.drive().get("IMG 1.jpg").is_err(),
        "nothing comes into the drive by itself"
    );

    let kept = world.keeps(&sent).unwrap();
    let expected = Kept {
        key: String::from("IMG 1.jpg"),
        size: 9,
        sent: Cleared::Gone,
    };
    assert_eq!(kept, expected);
    assert_eq!(world.drive().get("IMG 1.jpg").unwrap(), b"the party");
    assert_eq!(world.anna.files(), Ok(Vec::new()));
}

#[test]
fn a_file_that_nobody_wants_is_deleted_without_a_trace_in_the_drive() {
    let world = World::new();
    world.ben_sends("a.exe", &bytes(PIECE_MOST + 1));
    assert_eq!(world.lying(), 2);
    assert_eq!(world.anna.delete(&world.only()), Ok(Cleared::Gone));
    assert_eq!(world.lying(), 0);
    assert!(world.drive().get("a.exe").is_err());
}

/// The storage lists the pieces of a film in any order it likes. The first one is known, and the others say their number when they are open.
#[test]
fn a_long_file_is_whole_in_whatever_order_its_pieces_are_listed() {
    let film = bytes(PIECE_MOST * 6 + 5);
    let orders: [fn(&mut Vec<(RequestUpload, Vec<u8>)>); 3] = [
        |_| {},
        |pieces| pieces.reverse(),
        |pieces| pieces.swap(1, 6),
    ];
    for (n, order) in orders.into_iter().enumerate() {
        let world = World::new();
        world.ben_sends("film.mp4", &film);
        order(&mut world.request.lock().unwrap().files);
        let kept = world.keeps(&world.only()).unwrap();
        assert_eq!(kept.size, film.len() as u64, "order {n}");
        assert!(world.drive().get("film.mp4").unwrap() == film, "order {n}");
        assert_eq!(world.lying(), 0, "order {n}");
    }
}

/// Anna has a file with this name already, and it is another one.
#[test]
fn a_file_never_takes_the_place_of_another_one() {
    let world = World::new();
    world.drive().put("offer.pdf", b"Anna's").unwrap();
    for (sent, key) in [("one", "offer (2).pdf"), ("two", "offer (3).pdf")] {
        world.ben_sends("offer.pdf", sent.as_bytes());
        assert_eq!(world.keeps(&world.only()).unwrap().key, key);
        assert_eq!(world.drive().get(key).unwrap(), sent.as_bytes());
    }
    assert_eq!(world.drive().get("offer.pdf").unwrap(), b"Anna's");
}

/// The person reads what the sender wrote, and the file gets a name that is safe on each of her computers.
#[test]
fn a_name_that_does_harm_goes_nowhere() {
    let names = [
        ("..\\..\\start.bat", "..\\..\\start.bat", "_start.bat"),
        (
            "../../.ssh/authorized_keys",
            "../../.ssh/authorized_keys",
            "_.ssh_authorized_keys",
        ),
        // A sign that is not seen and turns the letters after it around.
        (
            "invoice\u{202e}fdp.exe",
            "invoice<U+202E>fdp.exe",
            "invoicefdp.exe",
        ),
        // A file `.git` tells git where to look for programs that it starts.
        (".git", ".git", "_.git"),
        ("a\nb.txt", "a<U+000A>b.txt", "a_b.txt"),
    ];
    for (n, (sent, shown, safe)) in names.into_iter().enumerate() {
        let world = World::new();
        let head = Head::First {
            what: file(sent),
            more: None,
        };
        world.somebody_sends(n as u8 + 1, None, &head, b"x");
        let SentAs::Instead { sent, name } = world.anna.called(&world.only()).unwrap() else {
            panic!("{shown} is taken as it is")
        };
        assert_eq!(sent, shown);
        assert!(name.as_str().ends_with(safe), "{name:?}");
        assert!(
            !name.as_str().contains(['/', '\\', '\u{202e}', '\n']) && name.as_str() != ".git",
            "{name:?}"
        );
        let kept = world.keeps(&world.only()).unwrap();
        assert_eq!(kept.key, name.as_str());
        assert!(world.folder.path().join(&kept.key).is_file());
    }
}

/// Nothing half comes into the drive, and what is there stays for the pieces that may still come.
#[test]
fn a_file_without_all_its_pieces_waits() {
    let world = World::new();
    world.ben_sends("film.mp4", &bytes(PIECE_MOST * 2 + 5));
    let last = world.request.lock().unwrap().files.pop().unwrap();
    let why = NotKept::NotComplete { there: 2, of: None };
    assert_eq!(world.keeps(&world.only()), Err(why));
    assert_eq!(world.lying(), 2);
    assert!(world.drive().get("film.mp4").is_err());

    let middle = world.request.lock().unwrap().files.pop().unwrap();
    world.request.lock().unwrap().files.push(last);
    let why = NotKept::NotComplete {
        there: 2,
        of: Some(3),
    };
    assert_eq!(world.keeps(&world.only()), Err(why));

    world.request.lock().unwrap().files.push(middle);
    assert_eq!(world.keeps(&world.only()).unwrap().key, "film.mp4");
}

/// Somebody who does not know the secret of Ben's film puts a piece beside it. The film is made of Ben's.
#[test]
fn a_piece_of_somebody_else_changes_nothing() {
    let world = World::new();
    let film = bytes(PIECE_MOST + 5);
    world.ben_sends("film.mp4", &film);
    let id = world.only().id;
    let (_, other) = Sending::begin(id, file("film.mp4"), &mut OsRng).unwrap();
    let (head, _) = other.piece(Rest::Last).unwrap();
    world.somebody_sends(9, Some(id), &head, b"evil");
    world.request.lock().unwrap().files.swap(1, 2);
    world.keeps(&world.only()).unwrap();
    assert!(world.drive().get("film.mp4").unwrap() == film);
    assert_eq!(world.lying(), 0, "the piece beside it goes too");
}

#[test]
fn what_does_not_open_says_why_and_stays() {
    let world = World::new();
    world.ben_sends("a.txt", b"hello");
    let sent = world.only();
    fn closed(why: Unopened) -> (Result<SentAs, Fault>, Result<Kept, NotKept>) {
        (Ok(SentAs::Closed(why)), Err(NotKept::Unopened(why)))
    }
    let says = |anna: &Incoming| {
        let name = SharedName::new("a.txt").unwrap();
        (
            anna.called(&sent),
            anna.keep(&sent, &world.drive(), "", &name, &Quiet),
        )
    };

    world.request.lock().unwrap().hides.push(sent.id);
    assert_eq!(says(&world.anna), closed(Unopened::NotGiven));
    world.request.lock().unwrap().hides.clear();

    // The storage gives other bytes than it lists.
    world.request.lock().unwrap().files[0].1.push(0);
    assert_eq!(says(&world.anna), closed(Unopened::Changed));
    world.request.lock().unwrap().files[0].1.pop();

    let with = |secret| Incoming {
        inbox: Box::new(Reads(Arc::clone(&world.request))),
        row: row(),
        secret,
    };
    assert_eq!(says(&with(None)), closed(Unopened::NoKey));
    let (_, of_another) = kem_keygen_from_seed(new_key_suite(), &[2; 32]).unwrap();
    assert_eq!(says(&with(Some(of_another))), closed(Unopened::NotForThis));
    assert_eq!(world.lying(), 1);

    let world = World::new();
    let what = What::Mail(Mail::new(at(0), azlin_requests::Folder::Inbox, &[], None));
    let id = world.somebody_sends(1, None, &Head::First { what, more: None }, b"a mail");
    assert_eq!(
        world.anna.called(&world.only()),
        Ok(SentAs::Closed(Unopened::NoFile))
    );
    // A piece whose beginning never came.
    world.request.lock().unwrap().files.clear();
    let (_, sending) = Sending::begin(id, file("b.txt"), &mut OsRng).unwrap();
    world.somebody_sends(2, Some(id), &sending.piece(Rest::Last).unwrap().0, b"end");
    assert_eq!(
        world.anna.called(&world.only()),
        Ok(SentAs::Closed(Unopened::NoBeginning))
    );
}

/// The servers should not have taken these. They are not lost, and the person hears why before she keeps one.
#[test]
fn a_file_that_does_not_fit_the_request_is_shown_with_the_reason() {
    let mut world = World::new();
    world.ben_sends("a.txt", b"hello");
    assert_eq!(world.only().doubt, None);
    world.anna.row.request.expires = Some(at(0));
    assert_eq!(world.only().doubt, Some(WhyByHand::TooLate));
    world.anna.row.request.expires = None;
    world.anna.row.request.most_bytes = ByteCount::new(1);
    let full = WhyByHand::Full(azlin_requests::Full::Bytes);
    assert_eq!(world.only().doubt, Some(full));
    world.anna.row.ended_at = Some(at(0));
    assert_eq!(world.only().doubt, Some(WhyByHand::Ended));
    assert_eq!(world.keeps(&world.only()).unwrap().key, "a.txt");
}

/// The file is in the drive, and the storage keeps the sealed one. Whoever is told "it did not work" would keep it a second time.
#[test]
fn a_file_that_the_storage_keeps_is_kept_all_the_same() {
    let world = World::new();
    world.request.lock().unwrap().stays = true;
    world.ben_sends("a.txt", b"hello");
    let kept = world.keeps(&world.only()).unwrap();
    assert_eq!(kept.sent, Cleared::Stays);
    assert_eq!(world.drive().get("a.txt").unwrap(), b"hello");
}

#[test]
fn a_person_who_presses_cancel_has_no_half_file() {
    struct Stops;
    impl Ctl for Stops {
        fn bytes(&self, _done: u64) {}
        fn cancelled(&self) -> bool {
            true
        }
    }
    let world = World::new();
    world.ben_sends("a.txt", b"hello");
    let name = SharedName::new("a.txt").unwrap();
    let kept = world
        .anna
        .keep(&world.only(), &world.drive(), "", &name, &Stops);
    assert_eq!(kept, Err(NotKept::Drive(DriveError::Cancelled)));
    assert!(world.drive().get("a.txt").is_err());
    assert_eq!(world.lying(), 1);
}
