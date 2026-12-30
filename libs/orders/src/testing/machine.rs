//! A machine that is a folder of the test. The clock, the connection and the user are what the test says, and the files are real.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    fs::{self, DirBuilder},
    io,
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use azlin_known::{Read, Why};
use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_testroom::Room;
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

use super::keys;
use crate::{
    frame::{self, Facts, Looked, Undo},
    seal,
    server::{
        claim,
        kernel::{self, Limit, Moment, Right},
        order, put_back, Answer, Attachment, Boot, CameBy, Content, Fails, Home, Machine, NoTimer, Place, Work,
    },
    prove, Act, Claim, ClaimEnded, Claimed, Digest, Ended, Entry, Line, Number, OrderSet, Proof, PublicKey, Refusal, Role, ServerId,
};

/// A server that is a folder. The clock and the connection are what the test says.
pub struct Bed {
    /// The folder goes when this value goes.
    _room: Room,
    pub home: Home,
    pub machine: Fake,
}

pub struct Fake {
    pub user: Cell<u32>,
    pub boot: RefCell<Read<Boot>>,
    pub now: Cell<Read<Moment>>,
    pub connected: Cell<Read<Moment>>,
    pub way_in: RefCell<Read<BTreeSet<u16>>>,
    pub came_by: Cell<Read<CameBy>>,
    pub file: RefCell<Vec<u8>>,
    pub timer: Cell<Result<(), NoTimer>>,
    /// What the check of a new program says.
    pub says: RefCell<Result<Facts, Fails>>,
    /// What was asked of the machine, in order.
    pub calls: RefCell<Vec<String>>,
}

impl Bed {
    /// `name` is the name of the test, and `program` the one of the program.
    #[must_use]
    pub fn new(name: &str, program: &'static str) -> Bed {
        let room = Room::new(name);
        // the mode is named, because a umask of 002 makes folders that a group can write in
        for folder in ["etc", "usr", "usr/local", "usr/local/bin", "var", "var/lib"] {
            DirBuilder::new().mode(0o755).create(room.join(folder)).unwrap();
        }
        let home = Home::new(Place::below(room.path(), kernel::user()), program);
        let machine = Fake {
            user: Cell::new(kernel::user()),
            boot: RefCell::new(Read::Known(Boot("first".into()))),
            now: Cell::new(Read::Known(Moment(1_000_000))),
            connected: Cell::new(Read::Known(Moment(999_000))),
            way_in: RefCell::new(Read::Known(BTreeSet::from([22]))),
            came_by: Cell::new(Read::Known(CameBy { process: 4711, user: 0 })),
            file: RefCell::new(b"the program".to_vec()),
            timer: Cell::new(Ok(())),
            says: RefCell::new(Err(Fails::NotStarted)),
            calls: RefCell::new(Vec::new()),
        };
        Bed { _room: room, home, machine }
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.home.place().at(Path::new(path))
    }

    pub fn text(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap()
    }

    /// Makes this folder with the ones above it. The mode is named, because a umask of 002 makes folders that a group can write in, and a [`Place`] refuses
    /// what is in them.
    pub fn folder(&self, path: &str) {
        DirBuilder::new().recursive(true).mode(0o755).create(self.at(path)).unwrap();
    }

    pub fn put(&self, path: &str, text: &str) {
        self.home.place().put(Path::new(path), &content(text)).unwrap();
    }

    /// Time goes on, and the app connects anew.
    pub fn later(&self, time: Duration) {
        let Read::Known(Moment(now)) = self.machine.now.get() else { panic!("no clock") };
        let now = now + u64::try_from(time.as_millis()).unwrap();
        self.machine.now.set(Read::Known(Moment(now)));
        self.machine.connected.set(Read::Known(Moment(now)));
    }
}

pub fn content(text: &str) -> Content {
    Content { bytes: Zeroizing::new(text.as_bytes().to_vec()), mode: 0o640 }
}

impl Machine for Fake {
    fn user(&self) -> u32 {
        self.user.get()
    }

    fn boot(&self) -> Read<Boot> {
        self.boot.borrow().clone()
    }

    fn now(&self) -> Read<Moment> {
        self.now.get()
    }

    fn connected(&self) -> Read<Moment> {
        self.connected.get()
    }

    fn way_in(&self) -> Read<BTreeSet<u16>> {
        self.way_in.borrow().clone()
    }

    fn came_by(&self) -> Read<CameBy> {
        self.came_by.get()
    }

    fn own_file(&self) -> Read<Zeroizing<Vec<u8>>> {
        Read::Known(Zeroizing::new(self.file.borrow().clone()))
    }

    fn limit(&self, _limit: Limit) {}

    fn keep_only(&self, rights: &[Right]) -> io::Result<()> {
        self.calls.borrow_mut().push(format!("rights {rights:?}"));
        Ok(())
    }

    fn wake(&self, name: &'static str) -> Result<(), NoTimer> {
        self.calls.borrow_mut().push(format!("wake {name}"));
        self.timer.get()
    }

    fn rest(&self, name: &'static str) -> Result<(), NoTimer> {
        self.calls.borrow_mut().push(format!("rest {name}"));
        self.timer.get()
    }

    fn ask(&self, program: &Path) -> Result<Facts, Fails> {
        self.calls.borrow_mut().push(format!("ask {}", fs::read_to_string(program).unwrap()));
        self.says.borrow().clone()
    }
}

/// For a state file that a person or a broken disk changed.
pub fn unreadable() -> Read<Moment> {
    Read::NotKnown(Why::Unreadable)
}

/// The program in the file of the fake machine.
pub const PROGRAM: &[u8] = b"the program";

pub fn claim_with(bed: &Bed, keys: &SigningKeys, program: &[u8]) -> ClaimEnded {
    let bytes = Claim { program: Digest::of(program), name: "Anna, laptop".into(), key: PublicKey::of(&keys.verify_keys()) }.to_bytes().unwrap();
    claim(&bed.home, &bed.machine, &mut OsRng, &mut &bytes[..])
}

type OwnEnded<W> = Ended<<<W as Work>::Orders as OrderSet>::Done, <<W as Work>::Orders as OrderSet>::No>;

/// A machine with an owner, and the app of that owner. An order goes the whole way: it is sealed, checked, carried out, and its answer is read.
pub struct Owned<W> {
    pub bed: Bed,
    /// The computer that gives the orders. A test that needs another one puts its keys here.
    pub keys: Rc<SigningKeys>,
    pub server: ServerId,
    pub number: Cell<u64>,
    pub work: RefCell<W>,
}

impl<W: Work> Owned<W> {
    /// # Panics
    ///
    /// The machine did not take the owner.
    pub fn new(name: &str, work: W) -> Owned<W> {
        let (bed, keys) = (Bed::new(name, W::Orders::NAME), Rc::new(keys()));
        let Ended::Done(Claimed::New { server }) = claim_with(&bed, &keys, PROGRAM) else { panic!("not claimed") };
        Owned { bed, keys, server, number: Cell::new(0), work: RefCell::new(work) }
    }

    /// The bytes of an order with the next number.
    pub fn bytes(&self, act: &Act<W::Orders>) -> Vec<u8> {
        self.number.set(self.number.get() + 1);
        seal(&self.keys, self.server, self.now(), act, &mut OsRng).unwrap().to_vec()
    }

    pub fn take(&self, bytes: &[u8]) -> Answer<W> {
        order(&mut *self.work.borrow_mut(), &self.bed.home, &self.bed.machine, &mut &bytes[..])
    }

    pub fn own(&self, order: W::Orders) -> OwnEnded<W> {
        read(&self.take(&self.bytes(&Act::Own(order))))
    }

    pub fn frame(&self, order: frame::Order) -> Ended<frame::Done, frame::No> {
        read(&self.take(&self.bytes(&Act::Frame(order))))
    }

    /// The lines of the list that the machine has now, for a new one.
    ///
    /// # Panics
    ///
    /// The machine has no list.
    pub fn lines(&self) -> Vec<Line> {
        let keys = self.bed.home.access().unwrap().keys;
        keys.entries().iter().map(|entry| Line { entry: entry.clone(), proof: Proof::WasThere }).collect()
    }

    /// Gives the order for a list with these lines, based on the one that is there.
    ///
    /// # Panics
    ///
    /// The machine has no list.
    pub fn set_keys(&self, keys: Vec<Line>) -> Ended<frame::Done, frame::No> {
        let was = self.bed.home.access().unwrap().keys.digest();
        self.frame(frame::Order::SetKeys { was, keys })
    }

    /// Lets one more computer in, and gives its keys.
    ///
    /// # Panics
    ///
    /// The computer whose turn it is may not do that.
    pub fn let_in(&self, name: &str, role: Role) -> Rc<SigningKeys> {
        let new = Rc::new(keys());
        let mut lines = self.lines();
        lines.push(line(self.server, name, role, &new));
        assert_eq!(self.set_keys(lines), Ended::Done(frame::Done::KeysSet));
        new
    }

    /// The file behind an order, as the program gets it.
    ///
    /// # Panics
    ///
    /// The machine did not take it.
    pub fn attachment(&self, bytes: &[u8]) -> Attachment {
        self.bed.home.receive(&mut &bytes[..], Digest::of(bytes), bytes.len() as u64).unwrap()
    }

    /// The number of the last order.
    pub fn now(&self) -> Number {
        Number::new(self.number.get())
    }

    pub fn look(&self) -> Looked {
        match self.frame(frame::Order::Look) {
            Ended::Done(frame::Done::Looked(looked)) => looked,
            other => panic!("{other:?}"),
        }
    }

    /// What the timer of systemd starts.
    pub fn timer(&self) -> Result<Undo, Refusal> {
        put_back(&mut *self.work.borrow_mut(), &self.bed.home, &self.bed.machine)
    }

    pub fn called(&self, call: &str) -> bool {
        self.bed.machine.calls.borrow().iter().any(|found| found == call)
    }
}

/// A line for a new key, with its proof.
///
/// # Panics
///
/// The computer gives no random numbers.
pub fn line(server: ServerId, name: &str, role: Role, keys: &SigningKeys) -> Line {
    let entry = Entry { name: name.into(), role, key: PublicKey::of(&keys.verify_keys()) };
    Line { entry, proof: Proof::Signed(prove(server, role, keys, &mut OsRng).unwrap()) }
}

/// As the app reads the line.
pub fn read<W: Work, T: DeserializeOwned>(answer: &Answer<W>) -> T {
    crate::read_answer(answer.line().unwrap().as_bytes()).unwrap()
}
