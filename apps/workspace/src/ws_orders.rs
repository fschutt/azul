//! Orders to the servers of the workspace: what an order needs from the window, what the window keeps of a server, and the lock down.
//!
//! An order is signed with the signing key of this computer, and the program `azlin-root` on the server carries it out
//! ([`azworkspace_core::server_orders`]). A server that never had this program gets it only after a person said yes ([`LockAct::Bring`]).
//!
//! With each order the server also says whose orders it takes. A key that this app did not let in is shown on the page of the server until an owner takes
//! it out ([`LockAct::TakeOut`]).
//!
//! After a lock down every port but those of the ticks is closed. A program that is installed later gets its ports from [`open_for`].
//! The first install of a program waits for the lock down ([`before_mail`], [`before_programs`]), because a new server is open to everybody.
//!
//! After the lock down the SSH key of this computer opens no shell any more, only the program for orders, as long as this app sends no script to the
//! server ([`runs_without_scripts`]). A part of the app that still sends one takes the way of [`Way::script`] or [`with_scripts`].
//!
//! The access page and the passwords of the mailboxes use the same way ([`RealDoor::give`]).
//!
//! ```text
//! Ask    the program is there:  how does the server stand? -> the person ticks what stays open -> Down -> it is locked down
//!        it is not there:       "the program goes to the server" -> Bring -> as above
//! ```

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azproxy::{home::Home, server_program::root_program};
use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::{keyring::KeyringStore, transport::Transport};
use azworkspace_core::{
    access::{Holding, RefKind},
    admin_model::{Id, KeyOpens, Lock, Server, TakesOrders, Went},
    installs::Program,
    mail_setup::MailOrders,
    metrics::gather,
    server_files::{self, ServerBinary},
    server_orders::{
        accounts::Opens,
        drive::{Back, Base64, Brought, Copies, Copying, Drive, GoOn, Key, Looked, Progress, Rules},
        mail::Got,
        program,
        ports::{firewall_name, note_open, rows, text, ticked, Row},
        relays::{Active, OldRelays},
        signers::{Digest, Role, Signers},
        watch::{self, Asks},
        ways_in, Around, Disk, Firewall, Known, NewKey, Opened, OtherFirewall, OwnedServer, Port, Processor, ProgramThere, Seen, ServerId, SignIn, Signs, Stay, Taken,
    },
    signed_doc::{signing_keys, stored_signing_keys},
    signing_change::{self, SigningChange},
    ssh::{SshTransport, Target},
    stalwart_plan::Secret,
    test_mail::TestMail,
    words::{Outcome, Words},
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{install_mail, work, Effect},
    ws_fleet::FleetAct,
    ws_install_real::server_source,
    ws_jobs::{health_job, target_of, Next, WsJob, WsResult},
    ws_key_work::{KeyJob, KeySheet},
    ws_keystore::KeyringKeys,
    ws_password::Asked,
    ws_programs::ProgramsAct,
    ws_sshkeys::{SshJob, SshSheet},
};

/// How long one order may take. A lock down can install the package of the firewall first.
const ORDER_TIME: Duration = Duration::from_secs(600);

/// The most characters of the reason why there is no program.
const MAX_WHY_CHARS: usize = 300;

// ---- the way to a server ----

/// A server as the window knows it at the press. The work takes a copy, so nothing of the window goes with it.
#[derive(Clone)]
pub(crate) struct Place {
    pub(crate) ssh: Arc<dyn SshTransport>,
    pub(crate) target: Target,
    pub(crate) orders: TakesOrders,
    /// The public line of the key that signs in.
    pub(crate) own: String,
    /// Who works in this window. It stands with the name of the computer in the list of a server that is set up from here.
    pub(crate) person: String,
    /// What the server does when it knows only a key that this computer had before.
    pub(crate) new_key: NewKey,
}

/// Whether the server said whose orders it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Met {
    /// It was not asked, or did not answer.
    Not,
    Said(Says),
    /// It takes only a key that this computer had before.
    Old { says: Says, stay: Stay },
}

/// What a server says of itself with every order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Says {
    pub(crate) signers: Signers,
    pub(crate) program: Has,
    pub(crate) disk: Disk,
}

/// Which program for orders a server has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Has {
    Newest,
    /// `says` names its version, and `why` the reason that it was not replaced.
    Old { says: Words, why: Words },
    /// It is old. The timer brings no program, so it does not know why the old one stayed.
    StillOld { says: Words },
}

/// What came of the orders of one piece of work, and what the window keeps of the server from now on. The caller keeps `orders` also when the result is an
/// error: the number of the last order rose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Came<T> {
    pub(crate) orders: TakesOrders,
    pub(crate) met: Met,
    pub(crate) result: Outcome<T>,
}

impl<T> Came<Outcome<T>> {
    /// An order that failed counts like a way that was closed.
    pub(crate) fn flat(self) -> Came<T> {
        Came { orders: self.orders, met: self.met, result: self.result.and_then(|result| result) }
    }
}

/// What a server said of itself during some work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Told {
    pub(crate) of: Whose,
    pub(crate) orders: TakesOrders,
    pub(crate) met: Met,
}

/// How a server stands, and which program it has for orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stands {
    pub(crate) around: Around,
    pub(crate) program: ProgramThere,
}

/// A server after its lock down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Down {
    /// What can be reached from outside, SSH among it.
    pub(crate) open: BTreeSet<Port>,
    /// Whether the server installs its security updates by itself now. An error takes nothing back.
    pub(crate) updates: Outcome<()>,
}

/// What becomes of the mail that a rule deletes on the server after it was copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Deleting {
    /// Nothing is deleted, whatever the rule says.
    Stops,
    GoesOn,
}

/// The way to the servers: the real one, or the one of a sample run.
pub(crate) trait Door: Send + Sync {
    /// Asks how the server stands. The program for orders goes there first when it is missing.
    fn look(&self, at: &Place) -> Came<Stands>;

    /// Asks a server that has the program how it stands.
    fn around(&self, at: &Place) -> Came<Around>;

    /// An order about the mail server. `file` is its archive for [`program::Order::Bring`], and empty for every other order.
    fn mail(&self, at: &Place, order: program::Order, file: &[u8]) -> Came<program::Done>;

    /// Locks the server down. `open` is what stays open beside SSH.
    fn lock(&self, at: &Place, open: BTreeSet<Port>) -> Came<Down>;

    /// Lets these ports in, for programs that listen there.
    fn open(&self, at: &Place, ports: &BTreeSet<Port>) -> Came<Opened>;

    /// Makes the mailbox `address`, or gives it a new password that the server makes.
    fn password(&self, at: &Place, address: &str, asked: Asked) -> Came<Got>;

    /// Sends a mail to the mailbox `address` and looks for it there with its password.
    fn try_mailbox(&self, at: &Place, address: &str, password: &Secret) -> Came<TestMail>;

    /// The mail of these domains goes through their relays from now on, and the mail of all others goes directly.
    fn relays(&self, at: &Place, relays: &[Active<'_>]) -> Came<OldRelays>;

    /// Takes a key out of the list of the server. `seen` is the list that the person looked at.
    fn take_out(&self, at: &Place, seen: &Signers, key: Digest) -> Came<Signers>;

    /// Lets the SSH key of the public line `line` in wherever the one of `own` opens the server. `at` signs in with the key of `own`.
    fn let_key_in(&self, at: &Place, line: &str, own: &str) -> Came<()>;

    /// The SSH key of the public line `line` opened this connection, and no other one.
    fn opened_by(&self, at: &Place, line: &str) -> Came<()>;

    /// Takes the SSH key of the public line `old` off the server. `at` signs in with the key of `own`.
    fn take_key_out(&self, at: &Place, old: &str, own: &str) -> Came<()>;

    /// What the SSH key of `at` opens from now on.
    fn key_opens(&self, at: &Place, opens: Opens) -> Came<()>;

    /// Makes another signing key for this computer. The ones of before stay in the keyring.
    fn new_key(&self) -> Outcome<()>;

    /// Asks the server only which key it takes. One that takes an old key of this computer puts the one of today in its place.
    fn meet(&self, at: &Place) -> Came<()>;

    /// What the two services do that copy the mail to the drive.
    fn look_drive(&self, at: &Place) -> Came<Looked>;

    /// Puts the program of this entry on the server, which makes the copies. It is fetched with `http`.
    fn bring_drive(&self, at: &Place, binary: &ServerBinary, http: &dyn Transport) -> Came<Brought>;

    /// The public key of the pair with which the server signs what it copies. The first time makes it.
    fn show_sender(&self, at: &Place) -> Came<Base64>;

    /// Tells the server where the drive is.
    fn set_drive(&self, at: &Place, drive: &Drive) -> Came<Copying>;

    /// The mailboxes that are copied from now on.
    fn set_rules(&self, at: &Place, rules: &Rules) -> Came<()>;

    /// Gives the server its key for the storage. It is kept only when the storage lets the server in with it.
    fn give_key(&self, at: &Place, key: &Key) -> Came<()>;

    /// Takes that key off the server.
    fn take_key(&self, at: &Place) -> Came<()>;

    fn deleting(&self, at: &Place, address: &str, deleting: Deleting) -> Came<()>;

    /// Puts the copies back into the mailbox. `told` hears after each part how far it is.
    fn bring_back(&self, at: &Place, address: &str, copies: &mut dyn Copies, told: &mut dyn FnMut(Back, u64) -> GoOn) -> Came<Back>;

    /// The numbers of the server for the graphs, and the timer that writes them down.
    fn watch(&self, at: &Place, order: watch::Order) -> Came<watch::Done>;
}

/// Orders over ssh, signed with the key from the keyring.
pub(crate) struct RealDoor {
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The folder of azproxy, where the programs of the releases are kept.
    pub(crate) home: Option<PathBuf>,
}

impl RealDoor {
    fn keys(&self, orders: TakesOrders) -> Outcome<SigningKeys> {
        let store = KeyringKeys::new(self.keyring.clone());
        match orders {
            TakesOrders::NotYet => signing_keys(&store, &mut OsRng).map(|(keys, _)| keys),
            // this server knows the key of today, and a new one would only hide that it is gone
            TakesOrders::Yes { .. } => stored_signing_keys(&store)?.ok_or_else(|| Words::new("azworkspace-orders-no-key")),
        }
    }

    fn program(&self, processor: Processor) -> Outcome<Vec<u8>> {
        let failed = |why: &str| Words::new("azworkspace-orders-no-program").arg("reason", why.chars().take(MAX_WHY_CHARS).collect::<String>());
        let home = self.home.clone().map(Home::new).ok_or_else(|| failed("no folder"))?;
        let triple = match processor {
            Processor::X86_64 => "x86_64-unknown-linux-musl",
            Processor::Aarch64 => "aarch64-unknown-linux-musl",
        };
        root_program(&server_source(&home), triple).map_err(|failure| failed(&failure.message))
    }

    /// Gives orders to a server that has the program. One that never had it is left as it is, because only a yes of a person brings the program there.
    pub(crate) fn give<T>(&self, at: &Place, orders: impl FnOnce(&OwnedServer<'_>, &mut Known) -> T) -> Came<T> {
        match at.orders {
            TakesOrders::Yes { .. } => self.with(at, |server, known, _| orders(server, known)),
            TakesOrders::NotYet => Came { orders: at.orders, met: Met::Not, result: Err(Words::new("azworkspace-orders-not-yet").arg("host", at.target.host.as_str())) },
        }
    }

    /// Makes the server take orders, and gives it those of `orders`.
    fn with<T>(&self, at: &Place, orders: impl FnOnce(&OwnedServer<'_>, &mut Known, ProgramThere) -> T) -> Came<T> {
        let not = |words| Came { orders: at.orders, met: Met::Not, result: Err(words) };
        let keys = match self.keys(at.orders) {
            Ok(keys) => keys,
            Err(words) => return not(words),
        };
        let fetch = |processor| self.program(processor);
        let computer = azci::mesh::net::client::hostname();
        let name = if at.person.is_empty() { computer } else { format!("{}, {computer}", at.person) };
        let server = OwnedServer { ssh: at.ssh.as_ref(), target: &at.target, keys: &keys, name: &name, program: &fetch, limit: ORDER_TIME };
        let (kept, was, opened) = match at.orders {
            TakesOrders::NotYet => (None, Lock::Open, KeyOpens::Shell),
            TakesOrders::Yes { known, lock, opens } => (Some(known), lock, opens),
        };
        let before = || signing_change::keys_before(&KeyringKeys::new(self.keyring.clone()));
        let (Taken { mut known, program, signers, disk }, signs) = match server.take_orders_since(&before, at.new_key, kept, &mut OsRng) {
            Ok(taken) => taken,
            Err(words) => return not(words),
        };
        // a server that was set up anew has another id, and nobody locked it down
        let (lock, opens) = if kept.is_some_and(|kept| kept.server == known.server) { (was, opened) } else { (Lock::Open, KeyOpens::Shell) };
        let has = match (&program, &self.home) {
            (ProgramThere::Newest, _) => Has::Newest,
            (ProgramThere::Old { says, why }, Some(_)) => Has::Old { says: says.clone(), why: why.clone() },
            (ProgramThere::Old { says, why: _ }, None) => Has::StillOld { says: says.clone() },
        };
        let says = Says { signers, program: has, disk };
        let (result, met) = match signs {
            Signs::Now => (orders(&server, &mut known, program), Met::Said(says)),
            Signs::Before { keys, stays } => (orders(&OwnedServer { keys: &keys, ..server }, &mut known, program), Met::Old { says, stay: stays }),
        };
        Came { orders: TakesOrders::Yes { known, lock, opens }, met, result: Ok(result) }
    }
}

/// Whether a server is locked down, by what it says of itself now.
fn lock_of(around: &Around, was: Lock, now: u64) -> Lock {
    match (&around.firewall, &around.sign_in) {
        (Firewall::On { .. }, Seen::Known(SignIn::KeyOnly)) => match was {
            Lock::Down { at } => Lock::Down { at },
            Lock::Open => Lock::Down { at: now },
        },
        (Firewall::On { .. }, Seen::Known(SignIn::Password) | Seen::NotKnown) | (Firewall::None | Firewall::Off { .. } | Firewall::Differs { .. } | Firewall::NotKnown, _) => Lock::Open,
    }
}

/// The same record with another lock.
fn with_lock(orders: TakesOrders, change: impl FnOnce(Lock) -> Lock) -> TakesOrders {
    match orders {
        TakesOrders::NotYet => TakesOrders::NotYet,
        TakesOrders::Yes { known, lock, opens } => TakesOrders::Yes { known, lock: change(lock), opens },
    }
}

/// The same record with another word about the key.
pub(crate) fn with_opens(orders: TakesOrders, opens: KeyOpens) -> TakesOrders {
    match orders {
        TakesOrders::NotYet => TakesOrders::NotYet,
        TakesOrders::Yes { known, lock, opens: _ } => TakesOrders::Yes { known, lock, opens },
    }
}

/// What the key opens, by this record.
fn opens_of(orders: TakesOrders) -> KeyOpens {
    match orders {
        TakesOrders::NotYet => KeyOpens::Shell,
        TakesOrders::Yes { opens, .. } => opens,
    }
}

/// The same answer of a server that opened the shell for a script.
fn for_a_script(came: Came<()>) -> Came<()> {
    match &came.result {
        Ok(()) => Came { orders: with_opens(came.orders, KeyOpens::ShellForAScript), ..came },
        Err(_) => came,
    }
}

impl Door for RealDoor {
    fn look(&self, at: &Place) -> Came<Stands> {
        let came = self.with(at, |server, known, program| server.look_around(known, &mut OsRng).map(|around| Stands { around, program })).flat();
        match &came.result {
            Ok(stands) => Came { orders: with_lock(came.orders, |was| lock_of(&stands.around, was, azul_appkit::update::unix_now())), ..came },
            Err(_) => came,
        }
    }

    fn around(&self, at: &Place) -> Came<Around> {
        self.give(at, |server, known| server.look_around(known, &mut OsRng)).flat()
    }

    fn mail(&self, at: &Place, order: program::Order, file: &[u8]) -> Came<program::Done> {
        self.give(at, |server, known| server.mail_program(known, order, file, &mut OsRng)).flat()
    }

    fn lock(&self, at: &Place, open: BTreeSet<Port>) -> Came<Down> {
        let lock = |server: &OwnedServer<'_>, known: &mut Known, _| -> Outcome<Down> {
            let locked = server.lock_down(known, open, &mut OsRng, &mut std::thread::sleep)?;
            Ok(Down { open: locked.open, updates: server.security_updates(known, &mut OsRng) })
        };
        let came = self.with(at, lock).flat();
        match &came.result {
            Ok(_) => Came { orders: with_lock(came.orders, |_| Lock::Down { at: azul_appkit::update::unix_now() }), ..came },
            // the old rules are back or come back, and they are the ones that were noted
            Err(_) => came,
        }
    }

    fn open(&self, at: &Place, ports: &BTreeSet<Port>) -> Came<Opened> {
        let came = self.with(at, |server, known, _| server.open_ports(known, ports, &mut OsRng));
        match &came.result {
            Ok(Opened::NotLockedDown) => Came { orders: with_lock(came.orders, |_| Lock::Open), ..came },
            Ok(Opened::Tried(_)) | Err(_) => came,
        }
    }

    fn password(&self, at: &Place, address: &str, asked: Asked) -> Came<Got> {
        let passed = |server: &OwnedServer<'_>, known: &mut Known| match asked {
            Asked::Mailbox => server.make_mailbox(known, address, &mut OsRng),
            Asked::NewPassword(others) => server.new_password(known, address, others, &mut OsRng).map(|(password, ended)| Got::NewPassword { password, ended: Box::new(ended) }),
        };
        self.give(at, passed).flat()
    }

    fn try_mailbox(&self, at: &Place, address: &str, password: &Secret) -> Came<TestMail> {
        self.give(at, |server, known| server.try_mailbox(known, address, password, &mut OsRng)).flat()
    }

    fn relays(&self, at: &Place, relays: &[Active<'_>]) -> Came<OldRelays> {
        self.give(at, |server, known| server.set_relays(known, relays, &mut OsRng)).flat()
    }

    fn take_out(&self, at: &Place, seen: &Signers, key: Digest) -> Came<Signers> {
        self.give(at, |server, known| server.take_out(known, seen, key, &mut OsRng)).flat()
    }

    fn let_key_in(&self, at: &Place, line: &str, own: &str) -> Came<()> {
        self.give(at, |server, known| server.let_key_in(known, line, own, &mut OsRng)).flat()
    }

    fn opened_by(&self, at: &Place, line: &str) -> Came<()> {
        self.give(at, |server, known| server.opened_by(known, line, &mut OsRng)).flat()
    }

    fn take_key_out(&self, at: &Place, old: &str, own: &str) -> Came<()> {
        self.give(at, |server, known| server.take_key_out(known, old, own, &mut OsRng)).flat()
    }

    fn key_opens(&self, at: &Place, opens: Opens) -> Came<()> {
        let order = |server: &OwnedServer<'_>, known: &mut Known| match opens {
            Opens::Shell => server.key_opens_a_shell(known, &at.own, &mut OsRng),
            Opens::OnlyOrders => server.key_opens_only_orders(known, &at.own, &mut OsRng, &mut std::thread::sleep),
        };
        let came = self.give(at, order).flat();
        match &came.result {
            Ok(()) => Came { orders: with_opens(came.orders, opens.into()), ..came },
            // it opens what it opened before, or will within some minutes
            Err(_) => came,
        }
    }

    fn new_key(&self) -> Outcome<()> {
        signing_change::change(&KeyringKeys::new(self.keyring.clone()), &mut OsRng)
    }

    fn meet(&self, at: &Place) -> Came<()> {
        self.give(at, |_, _| ())
    }

    fn look_drive(&self, at: &Place) -> Came<Looked> {
        self.give(at, |server, known| server.look_drive(known, &mut OsRng)).flat()
    }

    fn bring_drive(&self, at: &Place, binary: &ServerBinary, http: &dyn Transport) -> Came<Brought> {
        let bring = |server: &OwnedServer<'_>, known: &mut Known| {
            let program = server_files::program(binary, Path::new("."), http)?;
            server.bring_drive(known, binary.number()?, &program, &mut OsRng)
        };
        self.give(at, bring).flat()
    }

    fn show_sender(&self, at: &Place) -> Came<Base64> {
        self.give(at, |server, known| server.show_sender(known, &mut OsRng)).flat()
    }

    fn set_drive(&self, at: &Place, drive: &Drive) -> Came<Copying> {
        self.give(at, |server, known| server.set_drive(known, drive, &mut OsRng)).flat()
    }

    fn set_rules(&self, at: &Place, rules: &Rules) -> Came<()> {
        self.give(at, |server, known| server.set_rules(known, rules, &mut OsRng)).flat()
    }

    fn give_key(&self, at: &Place, key: &Key) -> Came<()> {
        self.give(at, |server, known| server.give_key(known, key, &mut OsRng)).flat()
    }

    fn take_key(&self, at: &Place) -> Came<()> {
        self.give(at, |server, known| server.take_key(known, &mut OsRng)).flat()
    }

    fn deleting(&self, at: &Place, address: &str, deleting: Deleting) -> Came<()> {
        let order = |server: &OwnedServer<'_>, known: &mut Known| match deleting {
            Deleting::Stops => server.stop_deleting(known, address, &mut OsRng),
            Deleting::GoesOn => server.go_on_deleting(known, address, &mut OsRng),
        };
        self.give(at, order).flat()
    }

    fn bring_back(&self, at: &Place, address: &str, copies: &mut dyn Copies, told: &mut dyn FnMut(Back, u64) -> GoOn) -> Came<Back> {
        let mut progress = Progress { told, wait: &mut std::thread::sleep };
        self.give(at, |server, known| server.bring_back_copies(known, address, copies, &mut OsRng, &mut progress)).flat()
    }

    fn watch(&self, at: &Place, order: watch::Order) -> Came<watch::Done> {
        self.give(at, |server, known| server.watch(known, order, &mut OsRng)).flat()
    }
}

// ---- the sheet ----

/// The sheet of the lock down of one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LockUi {
    pub(crate) server: Id,
    pub(crate) step: Step,
    pub(crate) then: Then,
}

/// What follows the lock down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    Nothing,
    /// The install of the mail server, which was pressed before the server was locked down.
    Mail,
    /// The install of other programs, as it was pressed.
    Programs(ProgramsAct),
    /// The look for a website server that the app did not install.
    Adopt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The program is not on the server. The person says yes before it goes there.
    MayBring,
    Looking,
    /// The person ticks what stays open.
    Choose { rows: Vec<Row>, program: ProgramThere, others: Vec<OtherFirewall> },
    Locking,
    Not(Words),
}

/// The presses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LockAct {
    /// Opens the sheet of this server.
    Ask(Id),
    /// Yes, the program may go to the server.
    Bring(Id),
    /// Ticks this port, or takes the tick away.
    Turn(Port),
    /// Locks the server down with the ticks as they are.
    Down(Id),
    /// The server could not be locked down, for example because it runs another system. The programs go there all the same.
    Without(Id),
    /// Takes this key out of the list of the server. The page showed it as one that the app does not know.
    TakeOut { server: Id, key: Digest },
    /// What the SSH key of this computer opens there from now on.
    KeyOpens { server: Id, opens: Opens },
}

/// A server and the address that it had at the press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Whose {
    pub(crate) server: Id,
    pub(crate) host: String,
    pub(crate) port: u16,
    /// What was noted of it when the work began. What comes back unchanged says nothing new ([`newer`]).
    pub(crate) was: TakesOrders,
}

/// What the servers said of themselves while a piece of work ran. The window keeps it ([`keep_all`]).
#[derive(Default)]
pub(crate) struct Heard(Mutex<Vec<Told>>);

impl Heard {
    fn note(&self, told: Told) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(told);
    }

    /// What came since the last call.
    pub(crate) fn take(&self) -> Vec<Told> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// One server during a piece of work that asks it more than once, also from several threads. Each order waits for the one before and counts on from its
/// number.
pub(crate) struct Served {
    of: Whose,
    place: Mutex<Place>,
    heard: Arc<Heard>,
}

impl Served {
    /// `None`: the app has no key for the server.
    pub(crate) fn new(ws: &Ws, server: &str, heard: &Arc<Heard>) -> Option<Served> {
        let (of, place) = place_of(ws, server)?;
        Some(Served { of, place: Mutex::new(place), heard: heard.clone() })
    }

    pub(crate) fn give<T>(&self, door: &RealDoor, orders: impl FnOnce(&OwnedServer<'_>, &mut Known) -> T) -> Outcome<T> {
        self.ask(|place| door.give(place, orders))
    }

    fn ask<T>(&self, order: impl FnOnce(&Place) -> Came<T>) -> Outcome<T> {
        let mut place = self.place.lock().unwrap_or_else(PoisonError::into_inner);
        let came = order(&place);
        if came.orders != place.orders {
            let of = Whose { was: place.orders, ..self.of.clone() };
            place.orders = came.orders;
            self.heard.note(Told { of, orders: came.orders, met: came.met });
        }
        came.result
    }
}

/// The way to one server for a piece of work that gives it orders of a [`Door`].
#[derive(Clone)]
pub(crate) struct Way {
    server: Arc<Served>,
    heard: Arc<Heard>,
    door: Arc<dyn Door>,
}

impl Way {
    /// `None`: the app has no key for the server.
    pub(crate) fn to(ws: &Ws, server: &str) -> Option<Way> {
        let heard = Arc::new(Heard::default());
        let server = Arc::new(Served::new(ws, server, &heard)?);
        Some(Way { server, heard, door: ws.services.door.clone() })
    }

    /// The way for what the app asks by itself, once a minute. A key comes from the keyring that never asks the person, and the program on the server
    /// stays as it is, also when this app brings a newer one: a look changes nothing. `None`: the server has no key, or its code was not confirmed.
    pub(crate) fn quiet(ws: &Ws, server: &str) -> Option<Way> {
        let (of, place) = place_of(ws, server)?;
        let target = gather::target_of(ws.workspace.server(server)?, &ws.known_hosts())?;
        let place = Place { ssh: crate::ws_monitor::ssh_of(ws), target, ..place };
        let door: Arc<dyn Door> = if ws.services.is_real() { Arc::new(RealDoor { keyring: ws.services.timer_keyring.clone(), home: None }) } else { ws.services.door.clone() };
        let heard = Arc::new(Heard::default());
        Some(Way { server: Arc::new(Served { of, place: Mutex::new(place), heard: heard.clone() }), heard, door })
    }

    pub(crate) fn give<T>(&self, order: impl FnOnce(&dyn Door, &Place) -> Came<T>) -> Outcome<T> {
        self.server.ask(|place| order(self.door.as_ref(), place))
    }

    pub(crate) fn server(&self) -> &str {
        &self.server.of.server
    }

    /// Writes down that the key opens a shell for a script, before the work with [`Way::script`] starts. When the app ends before the script does, the next
    /// look at the server closes the shell ([`close_left_shell`]).
    pub(crate) fn note_script(&self, ws: &mut Ws, out: &mut Vec<Effect>) {
        let server = self.server();
        let Some(entry) = ws.workspace.server_mut(server) else { return };
        match opens_of(entry.orders) {
            KeyOpens::Shell => return,
            KeyOpens::OnlyOrders | KeyOpens::ShellForAScript => {}
        }
        entry.orders = with_opens(entry.orders, KeyOpens::ShellForAScript);
        ws.ssh_ui.shells.insert(server.to_string(), OpenShell::InUse);
        out.push(Effect::Save);
    }

    /// Sends a script to the server, for a part of the app that has no order for its work yet. When the key opens only orders it opens a shell until the
    /// script is done. [`Way::note_script`] comes before this work.
    pub(crate) fn script<T>(&self, script: impl FnOnce(&dyn SshTransport, &Target) -> Outcome<T>) -> Outcome<T> {
        let (ssh, target, opens) = {
            let place = self.server.place.lock().unwrap_or_else(PoisonError::into_inner);
            (place.ssh.clone(), place.target.clone(), opens_of(place.orders))
        };
        match opens {
            KeyOpens::Shell => script(ssh.as_ref(), &target),
            // whether a script of before left it open is not known, and to open it twice is no harm
            KeyOpens::OnlyOrders | KeyOpens::ShellForAScript => {
                self.give(|door, at| for_a_script(door.key_opens(at, Opens::Shell)))?;
                let result = script(ssh.as_ref(), &target);
                let closed = self.give(|door, at| door.key_opens(at, Opens::OnlyOrders));
                result.and_then(|result| closed.map(|()| result))
            }
        }
    }

    /// What the server said of itself since the last call, for work that hands it to the window with its answer.
    pub(crate) fn heard(&self) -> Vec<Told> {
        self.heard.take()
    }

    /// Tells the window what the server said of itself. Work calls it before it ends, also when an order was refused: its number is used up.
    pub(crate) fn tell(&self, emit: &mut dyn FnMut(WsResult)) {
        let heard = self.heard.take();
        if !heard.is_empty() {
            emit(WsResult::Heard(heard));
        }
    }
}

impl MailOrders for Way {
    fn mail(&self, order: program::Order, file: &[u8]) -> Outcome<program::Done> {
        self.give(|door, at| door.mail(at, order, file))
    }

    fn around(&self) -> Outcome<Around> {
        self.give(|door, at| door.around(at))
    }

    fn open(&self, ports: &BTreeSet<Port>) -> Outcome<Opened> {
        self.give(|door, at| door.open(at, ports))
    }
}

impl Asks for Way {
    fn watch(&self, order: watch::Order) -> Outcome<watch::Done> {
        self.give(|door, at| door.watch(at, order))
    }

    fn look_drive(&self) -> Outcome<Looked> {
        self.give(|door, at| door.look_drive(at))
    }
}

/// The work.
#[derive(Clone)]
pub(crate) enum LockJob {
    Look { of: Whose, at: Place, door: Arc<dyn Door> },
    Down { of: Whose, at: Place, door: Arc<dyn Door>, open: BTreeSet<Port> },
    Open { of: Whose, at: Place, door: Arc<dyn Door>, ports: BTreeSet<Port> },
    TakeOut { of: Whose, at: Place, door: Arc<dyn Door>, seen: Signers, key: Digest },
    KeyOpens { of: Whose, at: Place, door: Arc<dyn Door>, opens: Opens, by: By, then: Then },
}

/// Who wants that a key opens something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    /// A person, with the button for it.
    Press,
    /// The app, before or after something that a person pressed.
    App,
}

/// What the work came to.
#[derive(Clone, Debug)]
pub(crate) enum LockAnswer {
    Looked { of: Whose, came: Came<Stands> },
    Down { of: Whose, came: Came<Down> },
    Opened { of: Whose, ports: BTreeSet<Port>, came: Came<Opened> },
    /// `name`: how the key was called in the list.
    TookOut { of: Whose, name: String, came: Came<Signers> },
    KeyOpens { of: Whose, opens: Opens, by: By, then: Then, came: Came<()> },
}

/// Runs the work.
pub(crate) fn run(job: LockJob) -> LockAnswer {
    match job {
        LockJob::Look { of, at, door } => LockAnswer::Looked { of, came: door.look(&at) },
        LockJob::Down { of, at, door, open } => LockAnswer::Down { of, came: door.lock(&at, open) },
        LockJob::Open { of, at, door, ports } => {
            let came = door.open(&at, &ports);
            LockAnswer::Opened { of, ports, came }
        }
        LockJob::TakeOut { of, at, door, seen, key } => {
            let name = seen.unknown().find(|entry| entry.key.print() == key).map(|entry| entry.name.as_str().to_string()).unwrap_or_default();
            LockAnswer::TookOut { of, name, came: door.take_out(&at, &seen, key) }
        }
        LockJob::KeyOpens { of, at, door, opens, by, then } => LockAnswer::KeyOpens { of, opens, by, then, came: door.key_opens(&at, opens) },
    }
}

fn job_of(job: LockJob) -> WsJob {
    WsJob::Ssh(Box::new(SshJob::Key(Box::new(KeyJob::Lock(Box::new(job))))))
}

/// The way to `server`, when the app has a key for it.
pub(crate) fn place_of(ws: &Ws, server: &str) -> Option<(Whose, Place)> {
    let entry = ws.workspace.server(server)?;
    let orders = entry.orders;
    let own = entry.key.as_ref().and_then(|key| key.public_line.clone()).unwrap_or_default();
    let target = target_of(ws, server)?;
    let of = Whose { server: server.to_string(), host: target.host.clone(), port: target.port, was: orders };
    let me = ws.actor();
    let person = ws.workspace.people.iter().find(|person| person.id == me).map(|person| person.name.clone()).unwrap_or_default();
    let new_key = match ws.workspace.signing.step {
        signing_change::Step::Waits => NewKey::NotAlone,
        signing_change::Step::Settled | signing_change::Step::Changed => NewKey::TakesOver,
    };
    Some((of, Place { ssh: ws.services_for(server).ssh, target, orders, own, person, new_key }))
}

/// The work that opens `ports` on `server`, for a program that listens there now. Another administrator could have locked the server down, so a server
/// that takes orders is asked also when this computer knows of no lock down. `None`: it takes none, or the app has no key for it.
pub(crate) fn open_for(ws: &Ws, server: &str, ports: BTreeSet<Port>) -> Option<WsJob> {
    let (of, at) = place_of(ws, server)?;
    match at.orders {
        TakesOrders::Yes { .. } => Some(job_of(LockJob::Open { of, at, door: ws.services.door.clone(), ports })),
        TakesOrders::NotYet => None,
    }
}

/// How `server` was locked the last time that this computer heard of it.
pub(crate) fn lock_noted(ws: &Ws, server: &str) -> Lock {
    match ws.workspace.server(server).map(|server| server.orders) {
        Some(TakesOrders::Yes { lock, .. }) => lock,
        Some(TakesOrders::NotYet) | None => Lock::Open,
    }
}

/// What the SSH key of this computer opens on `server`, as this computer heard it last.
pub(crate) fn opens_noted(ws: &Ws, server: &str) -> KeyOpens {
    ws.workspace.server(server).map_or(KeyOpens::Shell, |server| opens_of(server.orders))
}

/// A shell that was opened for a script, in this run of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenShell {
    /// The script is at work.
    InUse,
    /// The app tried to close it by itself. It does not try that every minute: the server refused or did not answer, and the page of the server says so.
    Tried,
}

/// The script that [`Way::note_script`] was called for ended, or never began.
pub(crate) fn script_ended(ws: &mut Ws, server: &str) {
    ws.ssh_ui.shells.remove(server);
}

/// The work that [`close_left_shell`] gave was dropped before it began, for example because the person signed out: the app may try it again.
pub(crate) fn never_closed(shells: &mut BTreeMap<String, OpenShell>, job: &LockJob) {
    match job {
        LockJob::KeyOpens { of, opens: Opens::OnlyOrders, by: By::App, .. } if shells.get(&of.server) == Some(&OpenShell::Tried) => _ = shells.remove(&of.server),
        LockJob::KeyOpens { .. } | LockJob::Look { .. } | LockJob::Down { .. } | LockJob::Open { .. } | LockJob::TakeOut { .. } => {}
    }
}

/// Who looks at a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Looks {
    /// A person, on its page.
    Person,
    /// The app, once a minute. It asks nobody for a key.
    App,
}

/// The work after a look that closes a shell which a script left open: the app ended before the script did, or the server did not answer when the shell was
/// to be closed.
///
/// The app by itself closes none while other work runs: a person can have started an install a moment ago, and it needs the shell. The next look comes a
/// minute later.
pub(crate) fn close_left_shell(ws: &mut Ws, server: &str, looks: Looks) -> Option<WsJob> {
    match opens_noted(ws, server) {
        KeyOpens::ShellForAScript => {}
        KeyOpens::Shell | KeyOpens::OnlyOrders => return None,
    }
    let way = match (looks, ws.ssh_ui.shells.get(server)) {
        (_, Some(OpenShell::InUse)) | (Looks::App, Some(OpenShell::Tried)) => return None,
        (Looks::App, None) if ws.running > 0 => return None,
        (Looks::Person, Some(OpenShell::Tried) | None) => Way::to(ws, server)?,
        (Looks::App, None) => Way::quiet(ws, server)?,
    };
    ws.ssh_ui.shells.insert(server.to_string(), OpenShell::Tried);
    let at = way.server.place.lock().unwrap_or_else(PoisonError::into_inner).clone();
    Some(job_of(LockJob::KeyOpens { of: way.server.of.clone(), at, door: way.door, opens: Opens::OnlyOrders, by: By::App, then: Then::Nothing }))
}

/// Whether nothing that this app does with `server` needs a script, so that its key needs no shell there.
///
/// The website server and the CI are still installed and updated by scripts. A key that a person brought opens a shell as before, because the person can
/// use it outside of this app. And only an owner gets the shell back, so the app of an administrator does not give it away.
pub(crate) fn runs_without_scripts(ws: &Ws, server: &str) -> bool {
    let Some(entry) = ws.workspace.server(server) else { return false };
    let is_our_key = entry.key.as_ref().is_some_and(|key| key.generated && key.store_name().is_some() && key.public_line.is_some());
    let is_owner = ws.ssh_ui.signers.get(server).is_some_and(|signers| signers.role() == Role::Owner);
    let is_down = matches!(entry.orders, TakesOrders::Yes { lock: Lock::Down { .. }, .. });
    is_down && is_our_key && is_owner && entry.user == "root" && !Program::ALL.iter().any(|program| ws.workspace.has_program(server, *program))
}

/// The work that lets the key open this. `None`: the app has no key for the server.
fn key_opens(ws: &Ws, server: &str, opens: Opens, by: By, then: Then) -> Option<WsJob> {
    let (of, at) = place_of(ws, server)?;
    Some(job_of(LockJob::KeyOpens { of, at, door: ws.services.door.clone(), opens, by, then }))
}

/// Starts `then`, which sends scripts to `server`, after its key opens a shell again.
pub(crate) fn with_scripts(ws: &mut Ws, server: &str, then: Then, out: &mut Vec<Effect>) {
    match opens_noted(ws, server) {
        KeyOpens::Shell => go_on_with(ws, server, then, out),
        // the shell of a script closes again, and what follows here is longer
        KeyOpens::OnlyOrders | KeyOpens::ShellForAScript => press_opens(ws, server, Opens::Shell, By::App, then, out),
    }
}

fn press_opens(ws: &mut Ws, server: &str, opens: Opens, by: By, then: Then, out: &mut Vec<Effect>) {
    match key_opens(ws, server, opens, by, then) {
        Some(job) => work(ws, "azworkspace-busy-server", job, out),
        None => ws.notice = Some(Words::new("azworkspace-fix-needs-key")),
    }
}

fn is_open(ws: &Ws, id: &str) -> bool {
    matches!(&ws.sheet, Sheet::Ssh(SshSheet::Key(KeySheet::LockDown { server })) if server == id)
}

fn show(ws: &mut Ws, server: Id, step: Step, then: Then) {
    ws.sheet = Sheet::Ssh(SshSheet::Key(KeySheet::LockDown { server: server.clone() }));
    ws.ssh_ui.lock = Some(LockUi { server, step, then });
}

/// The sheet with the lines of the sample server, for the pictures.
pub(crate) fn scene(ws: &mut Ws, server: Id) {
    if let Some((of, at)) = place_of(ws, &server) {
        show(ws, server, Step::Looking, Then::Nothing);
        let came = ws.services.door.look(&at);
        // drop: a picture saves nothing and starts no work
        drop(apply(ws, LockAnswer::Looked { of, came }));
    }
}

/// Whether work for the sheet of `server` is on its way.
fn at_work(ws: &Ws, id: &str) -> bool {
    ws.ssh_ui.lock.as_ref().is_some_and(|lock| {
        lock.server == id
            && match lock.step {
                Step::Looking | Step::Locking => true,
                Step::MayBring | Step::Choose { .. } | Step::Not(_) => false,
            }
    })
}

/// What follows the lock down of `id`. A sheet that the person left before anything began is forgotten with what it was for.
fn then_of(ws: &Ws, id: &str) -> Then {
    match &ws.ssh_ui.lock {
        Some(lock) if lock.server == id && (is_open(ws, id) || at_work(ws, id)) => lock.then.clone(),
        Some(_) | None => Then::Nothing,
    }
}

fn look(ws: &mut Ws, server: Id, then: Then, out: &mut Vec<Effect>) {
    let Some((of, at)) = place_of(ws, &server) else {
        ws.notice = Some(Words::new("azworkspace-fix-needs-key"));
        return;
    };
    let job = LockJob::Look { of, at, door: ws.services.door.clone() };
    show(ws, server, Step::Looking, then);
    work(ws, "azworkspace-busy-server", job_of(job), out);
}

/// Opens the sheet of `server`.
fn ask(ws: &mut Ws, server: Id, then: Then, out: &mut Vec<Effect>) {
    if at_work(ws, &server) {
        // the sheet was closed while its work goes on
        if let Some(lock) = &mut ws.ssh_ui.lock {
            lock.then = then;
        }
        ws.sheet = Sheet::Ssh(SshSheet::Key(KeySheet::LockDown { server }));
        return;
    }
    match ws.workspace.server(&server).map(|server| server.orders) {
        Some(TakesOrders::Yes { .. }) => look(ws, server, then, out),
        Some(TakesOrders::NotYet) => show(ws, server, Step::MayBring, then),
        None => {}
    }
}

/// The mail server is to be installed on a server that is not locked down: the sheet opens, and the install starts after the lock down.
pub(crate) fn before_mail(ws: &mut Ws, server: Id, out: &mut Vec<Effect>) {
    ask(ws, server, Then::Mail, out);
}

/// Programs are to go to `server`. One that is not locked down and has none of them yet is locked down first, and the install goes on after that.
pub(crate) fn before_programs(ws: &mut Ws, server: Id, act: ProgramsAct, out: &mut Vec<Effect>) {
    let confirmed = ws.workspace.server(&server).and_then(|entry| entry.host_key.as_ref()).and(place_of(ws, &server));
    match (lock_noted(ws, &server), confirmed) {
        (Lock::Open, Some(_)) => ask(ws, server, Then::Programs(act), out),
        // without a key, or before the server was confirmed, the install itself says what is missing
        (Lock::Down { .. }, _) | (Lock::Open, None) => with_scripts(ws, &server, Then::Programs(act), out),
    }
}

/// What the lock down of `server` was for.
fn go_on_with(ws: &mut Ws, server: &str, then: Then, out: &mut Vec<Effect>) {
    match then {
        Then::Nothing => {}
        Then::Mail => install_mail(ws, server, out),
        Then::Programs(act) => crate::ws_host_programs::start(ws, act, out),
        Then::Adopt => crate::ws_host_fleet::reduce(ws, FleetAct::Adopt(server.to_string()), out),
    }
}

/// The work that follows an answer. The one who handles the answer counts it.
fn jobs_after(ws: &mut Ws, server: &str, then: Then) -> Vec<WsJob> {
    let mut out = Vec::new();
    go_on_with(ws, server, then, &mut out);
    out.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect()
}

/// A press.
pub(crate) fn reduce(ws: &mut Ws, act: LockAct, out: &mut Vec<Effect>) {
    match act {
        LockAct::Ask(server) => {
            let then = then_of(ws, &server);
            ask(ws, server, then, out);
        }
        LockAct::Bring(server) if at_work(ws, &server) => {}
        LockAct::Bring(server) => {
            let then = then_of(ws, &server);
            look(ws, server, then, out);
        }
        LockAct::Turn(port) => {
            if let Some(LockUi { step: Step::Choose { rows, .. }, .. }) = &mut ws.ssh_ui.lock {
                for row in rows.iter_mut().filter(|row| row.port == port) {
                    row.stays = row.stays.turned();
                }
            }
        }
        LockAct::Down(server) => {
            // the ticks belong to the server whose sheet it is
            let (open, then) = match &ws.ssh_ui.lock {
                Some(LockUi { server: of, step: Step::Choose { rows, .. }, then }) if *of == server => (ticked(rows), then.clone()),
                Some(_) | None => return,
            };
            let Some((of, at)) = place_of(ws, &server) else {
                ws.notice = Some(Words::new("azworkspace-fix-needs-key"));
                return;
            };
            let job = LockJob::Down { of, at, door: ws.services.door.clone(), open };
            show(ws, server, Step::Locking, then);
            work(ws, "azworkspace-busy-lock", job_of(job), out);
        }
        LockAct::Without(server) => {
            let then = match &ws.ssh_ui.lock {
                Some(LockUi { server: of, step: Step::Not(_), then: then @ Then::Programs(_) }) if *of == server => then.clone(),
                Some(_) | None => return,
            };
            ws.sheet = Sheet::None;
            ws.ssh_ui.lock = None;
            go_on_with(ws, &server, then, out);
        }
        LockAct::TakeOut { server, key } => {
            let Some(seen) = ws.ssh_ui.signers.get(&server).cloned() else { return };
            let Some((of, at)) = place_of(ws, &server) else {
                ws.notice = Some(Words::new("azworkspace-fix-needs-key"));
                return;
            };
            let job = LockJob::TakeOut { of, at, door: ws.services.door.clone(), seen, key };
            work(ws, "azworkspace-busy-server", job_of(job), out);
        }
        LockAct::KeyOpens { server, opens } => press_opens(ws, &server, opens, By::Press, Then::Nothing, out),
    }
}

/// Two pieces of work on one server can end in any order. The highest number counts, because a server that says a lower one later was set back to an old
/// copy of its disk. The lock and what the key opens count when the work changed them: a look that began before a lock down can end after it, and still has
/// the record from before (`was`).
fn newer(was: TakesOrders, kept: TakesOrders, came: TakesOrders) -> TakesOrders {
    match (kept, came) {
        (TakesOrders::Yes { known: old, lock: kept_lock, opens: kept_opens }, TakesOrders::Yes { known, lock, opens }) if old.server == known.server => {
            let (same_lock, same_opens) = match was {
                TakesOrders::Yes { known: before, lock: was_lock, opens: was_opens } if before.server == known.server => (was_lock == lock, was_opens == opens),
                TakesOrders::Yes { .. } | TakesOrders::NotYet => (false, false),
            };
            TakesOrders::Yes {
                known: Known { last: old.last.max(known.last), ..known },
                lock: if same_lock { kept_lock } else { lock },
                opens: if same_opens { kept_opens } else { opens },
            }
        }
        (TakesOrders::Yes { .. }, TakesOrders::NotYet) => kept,
        (TakesOrders::Yes { .. } | TakesOrders::NotYet, came) => came,
    }
}

/// Keeps what the work learned, and answers the name of the server. `None`: the server is gone, or it got another address in the meantime and is another
/// machine now.
pub(crate) fn keep(ws: &mut Ws, of: &Whose, orders: TakesOrders, met: Met) -> Option<String> {
    let server = ws.workspace.server_mut(&of.server).filter(|server| server.host == of.host && server.port == of.port)?;
    server.orders = newer(of.was, server.orders, orders);
    let name = server.name.clone();
    match met {
        Met::Said(says) => {
            keep_says(ws, &of.server, &name, says);
            let was_settled = ws.workspace.signing.is_settled();
            ws.workspace.signing.takes(&of.server);
            if !was_settled && ws.workspace.signing.is_settled() {
                crate::ws_new_key::settled(ws);
            }
        }
        Met::Old { says, stay } => {
            keep_says(ws, &of.server, &name, says);
            ws.workspace.signing.keeps(&of.server);
            crate::ws_new_key::stays(ws, &of.server, stay);
        }
        Met::Not => {}
    }
    Some(name)
}

fn keep_signers(ws: &mut Ws, server: &str, signers: Signers) {
    let me = ws.actor();
    if ws.workspace.person(&me).is_some() {
        ways_in::note_own(&mut ws.workspace.access, server, &signers, &me);
    }
    ws.ssh_ui.signers.insert(server.to_string(), signers);
}

fn keep_says(ws: &mut Ws, server: &str, name: &str, says: Says) {
    let Says { signers, program, disk } = says;
    keep_signers(ws, server, signers);
    let old = &mut ws.ssh_ui.old_programs;
    match program {
        Has::Newest => {
            old.remove(server);
        }
        Has::Old { says, why } => {
            old.insert(server.to_string(), vec![says, why]);
        }
        // the reason that an earlier work heard stays, as long as it is about the same version
        Has::StillOld { says } => {
            let lines = old.entry(server.to_string()).or_default();
            if lines.first() != Some(&says) {
                *lines = vec![says];
            }
        }
    }
    match disk {
        Disk::AsBefore => {}
        Disk::OlderCopy => {
            let words = Words::new("azworkspace-orders-set-back").arg("server", name);
            ws.workspace.note_done(server, azul_appkit::update::unix_now(), Went::Wrong, words.clone());
            ws.notice = Some(words);
        }
    }
}

/// Keeps what some work heard of servers.
pub(crate) fn keep_all(ws: &mut Ws, heard: Vec<Told>) {
    for Told { of, orders, met } in heard {
        // drop: a server that is gone from the list, or has another address now, is not the one that was heard
        let _ = keep(ws, &of, orders, met);
    }
}

/// Whether the window learned something that belongs in the file of the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Learned {
    /// Nothing but the numbers of the last orders. They rise with each look, once a minute. When one is lost, the server says the right one.
    Numbers,
    More,
}

/// The servers that take orders, how each is locked and what the SSH key opens there, which of them know the key of this computer, and whose keys may give
/// orders.
fn who_takes_orders(ws: &Ws) -> (Vec<Option<(ServerId, Lock, KeyOpens)>>, SigningChange, Vec<Holding>) {
    let of = |server: &Server| match server.orders {
        TakesOrders::Yes { known, lock, opens } => Some((known.server, lock, opens)),
        TakesOrders::NotYet => None,
    };
    let keys = ws.workspace.access.holdings.iter().filter(|held| held.item.kind == RefKind::OrderKey).cloned().collect();
    (ws.workspace.servers.iter().map(of).collect(), ws.workspace.signing.clone(), keys)
}

/// Keeps what a look heard of servers.
pub(crate) fn keep_looked(ws: &mut Ws, heard: Vec<Told>) -> Learned {
    let before = who_takes_orders(ws);
    // the server says it once, so the line about it has to stay
    let one_was_set_back = heard.iter().any(|told| match &told.met {
        Met::Said(says) | Met::Old { says, .. } => says.disk == Disk::OlderCopy,
        Met::Not => false,
    });
    keep_all(ws, heard);
    if who_takes_orders(ws) == before && !one_was_set_back {
        Learned::Numbers
    } else {
        Learned::More
    }
}

/// The next step of the sheet, or a line at the foot when the person closed it.
fn go_on(ws: &mut Ws, server: Id, step: Step) {
    if is_open(ws, &server) {
        let then = then_of(ws, &server);
        ws.ssh_ui.lock = Some(LockUi { server, step, then });
        return;
    }
    if ws.ssh_ui.lock.as_ref().is_some_and(|lock| lock.server == server) {
        ws.ssh_ui.lock = None;
    }
    if let Step::Not(words) = step {
        ws.notice = Some(words);
    }
}

fn step_of(stands: Stands, of: &Whose) -> Step {
    let others = match &stands.around.others {
        Seen::Known(others) => others.iter().copied().collect(),
        Seen::NotKnown => Vec::new(),
    };
    match rows(&stands.around, of.port) {
        Seen::Known(rows) => Step::Choose { rows, program: stands.program, others },
        Seen::NotKnown => Step::Not(Words::new("azworkspace-lock-ports-not-known").arg("host", of.host.as_str())),
    }
}

/// The server went out of the list, or got another address, while the work ran.
fn no_longer(of: &Whose) -> Words {
    Words::new("azworkspace-lock-other-server").arg("host", of.host.as_str())
}

/// What the person reads about ports that were to open, the most important line first. `was` is the lock that was noted before.
fn opened_lines(name: &str, wanted: &BTreeSet<Port>, was: Lock, result: Outcome<Opened>) -> Vec<(Went, Words)> {
    let line = |key: &str, ports: &BTreeSet<Port>| Words::new(key).arg("server", name).arg("ports", text(ports));
    let tried = match (result, was) {
        (Ok(Opened::Tried(tried)), _) => tried,
        (Ok(Opened::NotLockedDown), Lock::Down { .. }) => return vec![(Went::Wrong, Words::new("azworkspace-lock-gone").arg("server", name))],
        (Ok(Opened::NotLockedDown), Lock::Open) => return Vec::new(),
        (Err(words), Lock::Down { .. }) => return vec![(Went::Wrong, line("azworkspace-lock-still-shut", wanted)), (Went::Wrong, words)],
        // nobody knows of anything that keeps the ports closed
        (Err(words), Lock::Open) => return vec![(Went::Wrong, words)],
    };
    let mut lines = Vec::new();
    if let Err(words) = tried.rest {
        let left = wanted.iter().copied().filter(|port| !tried.open.contains(port) && !tried.silent.contains(port)).collect();
        lines.extend([(Went::Wrong, line("azworkspace-lock-still-shut", &left)), (Went::Wrong, words)]);
    }
    if !tried.silent.is_empty() {
        lines.push((Went::Wrong, line("azworkspace-lock-silent", &tried.silent)));
    }
    if !tried.open.is_empty() {
        let words = match &tried.others {
            Seen::Known(others) if others.is_empty() => line("azworkspace-lock-opened", &tried.open),
            Seen::Known(others) => line("azworkspace-lock-opened-other", &tried.open).arg("name", others.iter().map(|other| firewall_name(*other)).collect::<Vec<&str>>().join(", ")),
            Seen::NotKnown => line("azworkspace-lock-opened-not-known", &tried.open),
        };
        lines.push((Went::Well, words));
    }
    lines
}

/// Ports were to open.
fn opened(ws: &mut Ws, of: &Whose, ports: &BTreeSet<Port>, came: Came<Opened>) -> Next {
    let was = lock_noted(ws, &of.server);
    let Some(name) = keep(ws, of, came.orders, came.met) else {
        ws.notice = Some(no_longer(of));
        return Next::nothing();
    };
    if let (Ok(Opened::Tried(tried)), Some(LockUi { server, step: Step::Choose { rows, .. }, .. })) = (&came.result, &mut ws.ssh_ui.lock) {
        if *server == of.server {
            note_open(rows, &tried.open);
        }
    }
    let (lines, now) = (opened_lines(&name, ports, was, came.result), azul_appkit::update::unix_now());
    if let Some((_, words)) = lines.first() {
        ws.notice = Some(words.clone());
    }
    // the history shows the last line at the top
    for (went, words) in lines.into_iter().rev() {
        ws.workspace.note_done(&of.server, now, went, words);
    }
    let mut next = Next::save();
    // the lines of a mail server say which ports are closed
    if ws.workspace.server(&of.server).is_some_and(|server| server.install.next_to_run().is_none()) {
        next.jobs.extend(health_job(ws, &of.server));
    }
    next
}

/// An answer.
pub(crate) fn apply(ws: &mut Ws, answer: LockAnswer) -> Next {
    let mut next = Next::save();
    match answer {
        LockAnswer::Looked { of, came } => {
            let step = match (keep(ws, &of, came.orders, came.met), came.result) {
                (Some(_), Ok(stands)) => step_of(stands, &of),
                (Some(_), Err(words)) => Step::Not(words),
                (None, _) => Step::Not(no_longer(&of)),
            };
            go_on(ws, of.server, step);
        }
        LockAnswer::Down { of, came } => {
            let Some(name) = keep(ws, &of, came.orders, came.met) else {
                let words = no_longer(&of);
                go_on(ws, of.server, Step::Not(words));
                return Next::nothing();
            };
            let (server, now) = (of.server, azul_appkit::update::unix_now());
            match came.result {
                Ok(down) => {
                    let then = then_of(ws, &server);
                    let done = Words::new("azworkspace-lock-done").arg("server", &name).arg("ports", text(&down.open));
                    ws.workspace.note_done(&server, now, Went::Well, done.clone());
                    if is_open(ws, &server) {
                        ws.sheet = Sheet::None;
                    }
                    ws.ssh_ui.lock = None;
                    ws.notice = Some(match down.updates {
                        Ok(()) => done,
                        Err(words) => {
                            ws.workspace.note_done(&server, now, Went::Wrong, words);
                            Words::new("azworkspace-lock-done-no-updates").arg("server", &name).arg("ports", text(&down.open))
                        }
                    });
                    let is_for_scripts = match &then {
                        Then::Programs(_) | Then::Adopt => true,
                        Then::Nothing | Then::Mail => false,
                    };
                    if !is_for_scripts && opens_noted(ws, &server) == KeyOpens::Shell && runs_without_scripts(ws, &server) {
                        next.jobs.extend(key_opens(ws, &server, Opens::OnlyOrders, By::App, then));
                    } else {
                        next.jobs.extend(jobs_after(ws, &server, then));
                    }
                }
                Err(words) => {
                    ws.workspace.note_done(&server, now, Went::Wrong, words.clone());
                    go_on(ws, server, Step::Not(words));
                }
            }
        }
        LockAnswer::KeyOpens { of, opens, by, then, came } => {
            let Some(name) = keep(ws, &of, came.orders, came.met) else {
                ws.notice = Some(no_longer(&of));
                return Next::nothing();
            };
            let (is_done, words) = match came.result {
                Ok(()) => {
                    let key = match opens {
                        Opens::Shell => "azworkspace-lock-scripts-on",
                        Opens::OnlyOrders => "azworkspace-lock-scripts-off",
                    };
                    (true, Words::new(key).arg("server", &name))
                }
                Err(words) => (false, words),
            };
            ws.workspace.note_done(&of.server, azul_appkit::update::unix_now(), if is_done { Went::Well } else { Went::Wrong }, words.clone());
            // the sentence about what the person pressed stays, except when this went wrong
            if by == By::Press || !is_done {
                ws.notice = Some(words);
            }
            match (opens, is_done) {
                // what follows needs the shell
                (Opens::Shell, false) => {}
                (Opens::Shell, true) | (Opens::OnlyOrders, _) => next.jobs.extend(jobs_after(ws, &of.server, then)),
            }
        }
        LockAnswer::Opened { of, ports, came } => return opened(ws, &of, &ports, came),
        LockAnswer::TookOut { of, name: key, came } => {
            let Some(name) = keep(ws, &of, came.orders, came.met) else {
                ws.notice = Some(no_longer(&of));
                return Next::nothing();
            };
            let (went, words) = match came.result {
                Ok(signers) => {
                    keep_signers(ws, &of.server, signers);
                    (Went::Well, Words::new("azworkspace-signers-out").arg("name", key).arg("server", &name))
                }
                Err(words) => (Went::Wrong, words),
            };
            ws.workspace.note_done(&of.server, azul_appkit::update::unix_now(), went, words.clone());
            ws.notice = Some(words);
        }
    }
    next
}

#[cfg(test)]
#[path = "ws_orders_test.rs"]
pub(crate) mod ws_orders_test;
