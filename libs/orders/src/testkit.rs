//! A small list of orders and keys for the tests, and on Unix a machine that is a folder.

use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, SigningKeys},
};
use serde::{Deserialize, Serialize};

use crate::{Attached, Digest, OrderSet, SecretText};

/// Names that a shell would take for a command, an option or the end of a line.
pub static HOSTILE: &[&str] = &["$(reboot)", "`id`", "a'b\"c", "two\nlines", "-rf", "; rm x", "../../etc/passwd", "", "\u{0}"];

pub fn keys() -> SigningKeys {
    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Toy {
    Name { name: String },
    Password {
        #[serde(with = "crate::secret")]
        password: SecretText,
    },
    /// Changes a rule that can go back, and ends in this way.
    Rule { rule: String, way: Way },
    Package { sha384: Digest, bytes: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    Made,
    /// It says that it is done, and never finished its change.
    Forgets,
    Stops,
    /// It writes a file that it did not name.
    WritesAnother,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToyDone {
    Named(String),
    Ruled,
    Has(Digest),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToyNo {
    NoUndo,
    Broken,
}

impl OrderSet for Toy {
    const NAME: &'static str = "toy";
    const VERSION: u32 = 7;
    type Done = ToyDone;
    type No = ToyNo;

    fn word(&self) -> &'static str {
        match self {
            Toy::Name { .. } => "name",
            Toy::Password { .. } => "password",
            Toy::Rule { .. } => "rule",
            Toy::Package { .. } => "package",
        }
    }

    fn attached(&self) -> Attached {
        match self {
            Toy::Package { sha384, bytes } => Attached::File { sha384: *sha384, bytes: *bytes },
            Toy::Name { .. } | Toy::Password { .. } | Toy::Rule { .. } => Attached::Nothing,
        }
    }
}

#[cfg(unix)]
pub mod machine {
    use std::{
        cell::{Cell, RefCell},
        collections::BTreeSet,
        fs::{self, DirBuilder},
        io,
        os::unix::fs::DirBuilderExt as _,
        path::{Path, PathBuf},
        time::Duration,
    };

    use azlin_known::{Read, Why};
    use azul_testroom::Room;
    use zeroize::Zeroizing;

    use super::{Toy, ToyDone, ToyNo, Way};
    use crate::{
        frame::Facts,
        server::{
            kernel::{self, Limit, Moment, Right},
            Again, Boot, Carried, CarriedBy, Content, Desk, Fails, FileOf, Home, Machine, NoTimer, NotAgain, NotChanged, Place, Work,
        },
        Digest, Left, OrderSet as _,
    };

    pub const RULE: &str = "/etc/toy.conf";
    pub const LIMIT: Duration = Duration::from_secs(300);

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
        pub file: RefCell<Vec<u8>>,
        pub timer: Cell<Result<(), NoTimer>>,
        /// What the check of a new program says.
        pub says: RefCell<Result<Facts, Fails>>,
        /// What was asked of the machine, in order.
        pub calls: RefCell<Vec<String>>,
    }

    impl Bed {
        pub fn new(name: &str) -> Bed {
            let room = Room::new(name);
            // the mode is named, because a umask of 002 makes folders that a group can write in
            for folder in ["etc", "usr", "usr/local", "usr/local/bin", "var", "var/lib"] {
                DirBuilder::new().mode(0o755).create(room.join(folder)).unwrap();
            }
            let home = Home::new(Place::below(room.path(), kernel::user()), Toy::NAME);
            let machine = Fake {
                user: Cell::new(kernel::user()),
                boot: RefCell::new(Read::Known(Boot("first".into()))),
                now: Cell::new(Read::Known(Moment(1_000_000))),
                connected: Cell::new(Read::Known(Moment(999_000))),
                way_in: RefCell::new(Read::Known(BTreeSet::from([22]))),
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

    /// The program of the test. `fails`: its service does not take the old rule back.
    #[derive(Default)]
    pub struct ToyWork {
        pub fails: bool,
        pub reloaded: u32,
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    pub enum Reload {
        Service,
    }

    impl Again for ToyWork {
        type Again = Reload;

        fn again(&mut self, what: &Reload) -> Result<(), NotAgain> {
            match what {
                Reload::Service if self.fails => Err(NotAgain),
                Reload::Service => {
                    self.reloaded += 1;
                    Ok(())
                }
            }
        }
    }

    impl Work for ToyWork {
        type Orders = Toy;
        const VERSION: &'static str = "0.0.1";
        const FILE_MOST: u64 = 1000;

        fn rights(order: &Toy) -> &'static [Right] {
            match order {
                Toy::Name { .. } | Toy::Password { .. } | Toy::Package { .. } => &[],
                Toy::Rule { .. } => &[Right::Network],
            }
        }

        fn carry_out(&mut self, order: Toy, desk: &mut Desk<'_, ToyWork>) -> CarriedBy<ToyWork> {
            match order {
                Toy::Name { name } => Carried::Done(ToyDone::Named(name)),
                Toy::Password { password } => Carried::Done(ToyDone::Named(password.expose().len().to_string())),
                Toy::Package { .. } => match desk.file() {
                    FileOf::Here(file) => match desk.place().read(file.path(), Self::FILE_MOST) {
                        Read::Known(content) => Carried::Done(ToyDone::Has(Digest::of(&content.bytes))),
                        Read::NotThere | Read::NotKnown(_) => Carried::NotSeen,
                    },
                    FileOf::Nothing => Carried::No(ToyNo::Broken),
                },
                Toy::Rule { rule, way } => {
                    let Ok(mut change) = desk.with_undo(&[Path::new(RULE)], vec![Reload::Service], LIMIT) else { return Carried::No(ToyNo::NoUndo) };
                    if way == Way::WritesAnother {
                        assert_eq!(change.put(Path::new("/etc/other.conf"), &content(&rule)), Err(NotChanged::NotNamed));
                        return Carried::No(ToyNo::Broken);
                    }
                    change.put(Path::new(RULE), &content(&rule)).unwrap();
                    match way {
                        Way::Made => match change.made() {
                            Ok(()) => Carried::Done(ToyDone::Ruled),
                            Err(_) => Carried::Stopped { why: ToyNo::NoUndo, left: Left::Changed },
                        },
                        Way::Forgets | Way::WritesAnother => Carried::Done(ToyDone::Ruled),
                        Way::Stops => Carried::Stopped { why: ToyNo::Broken, left: Left::AsBefore },
                    }
                }
            }
        }
    }

    /// For a state file that a person or a broken disk changed.
    pub fn unreadable() -> Read<Moment> {
        Read::NotKnown(Why::Unreadable)
    }
}
