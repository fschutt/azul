//! `azinit order FOLDER`: the desk of the machine. It reads one order that the storage passed on, looks who signed it, and says to init what to change.
//!
//! init may do everything on this machine, so it does not read an order itself. This program does, and it has very little: one folder in which it
//! remembers the numbers of the orders, and the line to init. It opens no other file and no port, and init writes node.toml.
//!
//! Whoever takes it over with a bad order can ask init for another firewall. He cannot read the keys in node.toml, start a program, or reach
//! the files of a customer.

use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use azlin_known::Read;
use azlin_mesh::Id;
use azlin_orders::frame::Undo;
use azlin_orders::server::{
    kernel, Again, Boot, Carried, CarriedBy, Content, Desk as AtDesk, Moment, NotAgain, Place,
    Right, Work,
};
use azlin_orders::{
    answer_line, Ended, Left, OrderSet as _, Refusal, ServerId, StatePart, Zeroizing,
};
use azlin_proto::admin_doc::NetStatus;
use azlin_proto::placement::sign::{key_trust, Issuer, KeyRow, MapTrust};
use azlin_syscalls::node::Node;
use azlin_syscalls::reach::{writes, Connects, Reach, Sends, Tcp, Udp, WITH_UDP};
use azlin_wire::verbs::OrderDesk;
use rustix::thread::CapabilitySet;

use super::words::{End, Kind, Line, Net, Root, Task, Waits, Wants, What, Wrote};
use crate::contract::exit::Fault;
use crate::contract::orders::desk::{Desk, ThisNode, Timer};
use crate::contract::orders::passed_on::PassedOn;
use crate::contract::orders::{
    Filter, MachineDone, MachineNo, MachineOrder, NetChange, NetSettings,
};
use crate::contract::roles;
use crate::init::disk_program::{goes_first, keep_only, work_little, KeptBy};
use crate::init::locks;
use crate::util::sys_raw;

/// How long the operator has for his yes. He opens a new connection, and his program does that in a second.
pub const FOR_THE_YES: Duration = Duration::from_secs(10 * 60);

/// How long the network may take until it is as the change wants it. While this program runs, init looks at node.toml twice a second.
const COMES_UP: Duration = Duration::from_secs(8);
const LOOKS: Duration = Duration::from_millis(500);

/// The role `order`. `words` is what stands behind it on the command line.
pub fn main(words: &[String]) -> i32 {
    crate::contract::exit::finish(run(words, WITH_UDP).map(|()| 0))
}

/// [`main`] with the smallest version of Landlock that will do: a test runs on a computer whose kernel is older than ours.
///
/// # Errors
/// As [`begin`], or init does not listen any more.
pub fn run(words: &[String], wanted: u32) -> anyhow::Result<()> {
    let (folder, line) = begin(words, wanted)?;
    let mut line = Line::new(line, None);
    let task: Task = line.hear()?;
    let end = carry_out(&folder, task, &mut line);
    line.say(&Wants::End(end))?;
    Ok(())
}

/// The start of the program, up to where it may read what somebody else wrote.
///
/// # Errors
/// [`Fault::Locks`]: a lock does not close, and nothing was read. Another error: init started it with other words.
pub fn begin(words: &[String], wanted: u32) -> anyhow::Result<(PathBuf, UnixStream)> {
    let [folder] = words else {
        anyhow::bail!("azinit {} takes the folder of its desk", roles::ORDER);
    };
    let line = sys_raw::line_to_init()
        .map_err(|e| Fault::locks(format!("handle 3, the line to init: {e}")))?;
    let not = |what: &'static str| move |e: io::Error| Fault::locks(format!("{what}: {e}"));
    goes_first().map_err(not("its place when memory runs out"))?;
    // It stays root, because the files on the system partition belong to root. Without a right that is a user like another one.
    keep_only(CapabilitySet::empty(), KeptBy::ThisProgram).map_err(not("the rights of root"))?;
    work_little().map_err(not("the time to work"))?;
    locks::close(Node::Orders, &reach(Path::new(folder)), wanted)?;
    Ok((PathBuf::from(folder), line))
}

/// Its folder, and no port.
fn reach(folder: &Path) -> Reach {
    Reach {
        places: vec![writes(folder)],
        tcp: Tcp {
            listens: vec![],
            connects: Connects::To(vec![]),
        },
        udp: Udp {
            listens: vec![],
            sends: Sends::To(vec![]),
        },
    }
}

/// What init does for the program.
pub trait Init {
    fn write(&mut self, change: &NetChange) -> Wrote;
    /// How the network is.
    fn net(&mut self) -> Net;
}

impl Init for Line {
    fn write(&mut self, change: &NetChange) -> Wrote {
        let said = self.say(&Wants::Write(change.clone()));
        said.and_then(|()| self.hear())
            .unwrap_or_else(|why| Wrote::No {
                why: format!("init does not answer: {why}"),
            })
    }

    fn net(&mut self) -> Net {
        let said = self.say(&Wants::Net);
        said.and_then(|()| self.hear()).unwrap_or(None)
    }
}

/// Does the task with the desk in `folder`.
pub fn carry_out(folder: &Path, task: Task, init: &mut dyn Init) -> End {
    carry_out_within(folder, task, init, COMES_UP)
}

fn carry_out_within(folder: &Path, task: Task, init: &mut dyn Init, comes_up: Duration) -> End {
    let Some(server) = Id::parse(&task.server) else {
        return no_desk(&task);
    };
    let opened = Desk::open::<MachineOrder>(folder, kernel::user(), server, OrderDesk::Machine);
    let Ok(desk) = opened else {
        return no_desk(&task);
    };
    let mut work = MachineWork {
        init,
        net: task.net,
        kind: task.kind,
        comes_up,
    };
    let answer = match task.what {
        What::LookAfter => None,
        What::CarryOut(passed) => {
            let machine = this_node(task.boot.clone(), passed.began());
            order(&desk, folder, &mut work, &machine, task.root, &passed)
        }
    };
    // also after an order: did it leave a change that waits?
    let machine = this_node(task.boot, Read::NotThere);
    let waits = match desk.put_back(&mut work, &machine) {
        Ok(Undo::Quiet | Undo::CameBack { .. }) => Waits::Nothing,
        Ok(Undo::Waits { .. } | Undo::Fails { .. }) => Waits::AChange,
        // it is not known whether something waits
        Err(_) => Waits::AChange,
    };
    End {
        answer,
        waits,
        salt: desk.salt().ok().map(|salt| ServerId(*salt.as_bytes())),
    }
}

/// The folder cannot be used, so nobody knows which orders were here. None is carried out then.
fn no_desk(task: &Task) -> End {
    let refused = Ended::<(), ()>::Refused(Refusal::State(StatePart::Folder));
    End {
        answer: match task.what {
            What::LookAfter => None,
            What::CarryOut(_) => answer_line(&refused),
        },
        waits: Waits::Nothing,
        salt: None,
    }
}

fn this_node(boot: Boot, connected: Read<Moment>) -> ThisNode {
    ThisNode {
        connected,
        boot: Read::Known(boot),
        timer: Timer::Init,
    }
}

fn order(
    desk: &Desk,
    folder: &Path,
    work: &mut MachineWork<'_>,
    machine: &ThisNode,
    root: Option<Root>,
    passed: &PassedOn,
) -> Option<String> {
    let place = Place::below(folder, kernel::user());
    let Ok(trust) = trust_of(&place, root, &passed.keys) else {
        // with a list of keys that cannot be read, an old key might count again
        return answer_line(&Ended::<(), ()>::Refused(Refusal::State(StatePart::Keys)));
    };
    let mut order = passed.order.0.as_slice();
    let now = crate::util::now();
    let answer = desk.order(work, machine, &trust, now, &mut order);
    answer.line()
}

// ---- the map keys ---------------------------------------------------------------------------------------------------------------

/// The file with the rows of the map keys that this program has believed once.
const KEYS: &str = "/map-keys.json";
const KEYS_MOST: u64 = 1 << 20;

/// Why the keys are not known.
struct NoKeysFile;

/// The map keys that count: those that this program knew, and those that the storage brings now, when the root key has signed their row.
///
/// *Example:* the key of a stolen computer has ended, and the row of the new key says so. The storage once brought that row. From then on it does not
/// help a storage that somebody took over to hold it back.
fn trust_of(place: &Place, root: Option<Root>, offered: &[KeyRow]) -> Result<MapTrust, NoKeysFile> {
    let issuer = root.map(|Root { key, cluster }| Issuer { root: key, cluster });
    let file = Path::new(KEYS);
    let known: Vec<KeyRow> = match place.read(file, KEYS_MOST) {
        Read::Known(content) => serde_json::from_slice(&content.bytes).map_err(|_| NoKeysFile)?,
        Read::NotThere => Vec::new(),
        Read::NotKnown(_) => return Err(NoKeysFile),
    };
    let trust = key_trust(issuer.as_ref(), &known, offered);
    if trust.rows() != known {
        let bytes = serde_json::to_vec(trust.rows()).map_err(|_| NoKeysFile)?;
        let content = Content {
            bytes: Zeroizing::new(bytes),
            mode: 0o600,
        };
        place.put(file, &content).map_err(|_| NoKeysFile)?;
    }
    Ok(trust)
}

// ---- the work -------------------------------------------------------------------------------------------------------------------

struct MachineWork<'a> {
    init: &'a mut dyn Init,
    net: NetSettings,
    kind: Kind,
    comes_up: Duration,
}

impl Again for MachineWork<'_> {
    type Again = NetChange;

    /// The network that was there before may have been broken too, so this only writes it back.
    fn again(&mut self, what: &NetChange, _: &Place) -> Result<(), NotAgain> {
        match self.init.write(what) {
            Wrote::Yes => {
                // the order behind this one begins from what is there now
                self.net = self.net.clone().with(what);
                Ok(())
            }
            Wrote::No { .. } => Err(NotAgain),
        }
    }
}

impl Work for MachineWork<'_> {
    type Orders = MachineOrder;

    const FILE_MOST: u64 = 0;

    fn rights(_: &MachineOrder) -> &'static [Right] {
        &[]
    }

    fn carry_out(&mut self, order: MachineOrder, desk: &mut AtDesk<'_, Self>) -> CarriedBy<Self> {
        match order {
            MachineOrder::LookAtNet => Carried::Done(MachineDone::Net(self.init.net())),
            MachineOrder::SetNet(change) => self.set(change, desk),
        }
    }
}

impl MachineWork<'_> {
    fn set(&mut self, change: NetChange, desk: &mut AtDesk<'_, Self>) -> CarriedBy<Self> {
        if (self.kind, &change) == (Kind::Customers, &NetChange::Firewall(Filter::Off)) {
            return Carried::No(MachineNo::KeepsItsFirewall);
        }
        if let Err(why) = change.check() {
            let why = why.to_string();
            return Carried::No(MachineNo::Wrong { why });
        }
        let back = change.back(&self.net);
        if back == change {
            return Carried::Done(MachineDone::WasSo);
        }
        let Ok(undo) = desk.with_undo(&[], vec![back], FOR_THE_YES) else {
            return Carried::No(MachineNo::CouldNotGoBack);
        };
        if let Wrote::No { why } = self.init.write(&change) {
            // init may have written one of two files, and the library writes the old settings back now
            return Carried::No(MachineNo::NotWritten { why });
        }
        let left = Left::AsBefore;
        let net = match self.comes_up(&change) {
            Ok(net) => net,
            Err(why) => {
                let why = MachineNo::DoesNotWork { why };
                return Carried::Stopped { why, left };
            }
        };
        match undo.made() {
            Ok(()) => Carried::Done(MachineDone::Set(net)),
            Err(_) => Carried::Stopped {
                why: MachineNo::CouldNotGoBack,
                left,
            },
        }
    }

    /// Waits until the network is as `change` wants it.
    ///
    /// # Errors
    /// It is not, and this is what init says about it.
    fn comes_up(&mut self, change: &NetChange) -> Result<Box<NetStatus>, String> {
        let until = Instant::now() + self.comes_up;
        loop {
            let net = self.init.net();
            if let Some(net) = net.filter(|net| change.is_seen_in(net)) {
                return Ok(net);
            }
            if Instant::now() >= until {
                return Err(self.what_fails(change));
            }
            std::thread::sleep(LOOKS.min(self.comes_up));
        }
    }

    fn what_fails(&mut self, change: &NetChange) -> String {
        let said = self.init.net().and_then(|net| match change {
            NetChange::Firewall(_) => net.firewall.error,
            NetChange::Vswitch(_) => net.vswitch.error,
        });
        let not_said = || "init has not brought it up in time".to_string();
        said.unwrap_or_else(not_said)
    }
}

#[cfg(test)]
#[path = "program_test.rs"]
mod tests;
