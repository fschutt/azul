//! `azinit packet QUESTION`: reads one packet from the network for init.
//!
//! init may do everything on this machine, so it does not read what a stranger sends. It takes the packet from its socket and hands it, as it came, to a small
//! program of its own user. The program says in a few numbers what stands in the packet, and init looks at each number once more.
//!
//! | question | the packet | the answer |
//! |---|---|---|
//! | `lease NUMBER` | came on the port for DHCP | an address, its network, the router, the name servers |
//! | `time NUMBER` | from a time server | when it got the question, and when it answered |
//! | `names NUMBER FAMILY NAME` | from a name server | the addresses of this name |
//!
//! **One program for one packet.** An example of why: three servers are asked for the time, and one of them sends a packet that takes its program over. The
//! answers of the other two are read by other programs, so the clock still goes by those two.
//!
//! The program has the packet and a line to init: no file, no port, no right of root, a little memory and five seconds. Whoever takes it over can give init a
//! wrong answer about his own packet, and for that he only had to write the wrong address into it.

pub mod names;

use std::{
    fs::File,
    io::{self, Read as _, Write as _},
    net::{IpAddr, Ipv4Addr},
    os::fd::{AsFd as _, OwnedFd},
    path::Path,
    process::Command,
    time::Duration,
};

use azlin_proto::units::Secs;
use azlin_syscalls::{
    node::Node,
    reach::{Reach, WITH_UDP},
};
use rustix::thread::CapabilitySet;
use serde::{Deserialize, Serialize};

use self::names::{Asked, Family, Found, Name};
use super::{
    disk_program::{goes_first, keep_only, this_program, work_little, KeptBy},
    locks,
    one_answer::{self, Limits},
    parse::{self, Lease, Stamps},
};
use crate::{
    contract::{exit::Fault, roles},
    util::sys_raw::{self, RunAs},
};

/// The user of `azinit packet`. No file belongs to it, and it sends to nobody.
pub const USER: u32 = 1006;

/// What one packet of the network has room for.
pub const PACKET_MOST: usize = 1500;
/// More than any answer has: eight addresses.
const LIMITS: Limits = Limits {
    bytes: 4096,
    time: Duration::from_secs(5),
};
/// More name servers than any network names.
const NAME_SERVERS_MOST: usize = 8;

/// What init asks about a packet. The number is the one that init sent in its own packet, and the answer has it too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    Lease(u32),
    Time(u64),
    Names(Asked),
}

/// What the program says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
enum Said {
    Lease(Offer),
    Time {
        received: u64,
        transmit: u64,
    },
    Addresses(Vec<IpAddr>),
    NoSuchName,
    /// The packet is not the answer to the question, or it cannot be read. The words are for the log.
    NotThis(String),
}

/// A lease as it stands in the packet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    kind: Kind,
    addr: Ipv4Addr,
    mask: Ipv4Addr,
    router: Option<Ipv4Addr>,
    dns: Vec<Ipv4Addr>,
    server: Option<Ipv4Addr>,
    seconds: u64,
}

/// The kinds of messages that a DHCP server sends to a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    Offer,
    Ack,
    Nak,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Offer, Kind::Ack, Kind::Nak];

    /// Its number in the packet.
    fn number(self) -> u8 {
        match self {
            Kind::Offer => 2,
            Kind::Ack => 5,
            Kind::Nak => 6,
        }
    }

    fn of(number: u8) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.number() == number)
    }
}

impl Question {
    /// The words for it on the command line of the program.
    fn words(&self) -> Vec<String> {
        match self {
            Question::Lease(number) => vec!["lease".into(), number.to_string()],
            Question::Time(number) => vec!["time".into(), number.to_string()],
            Question::Names(asked) => vec![
                "names".into(),
                asked.number.to_string(),
                asked.family.word().into(),
                asked.name.as_str().into(),
            ],
        }
    }

    fn parse(words: &[String]) -> Option<Question> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["lease", number] => number.parse().ok().map(Question::Lease),
            ["time", number] => number.parse().ok().map(Question::Time),
            ["names", number, family, name] => Some(Question::Names(Asked {
                number: number.parse().ok()?,
                family: Family::ALL.into_iter().find(|f| f.word() == *family)?,
                name: Name::parse(name)?,
            })),
            _ => None,
        }
    }

    /// Whether the packet has the number of this question at the place for it. init compares these few bytes itself, so that a packet for somebody else does not
    /// start a program.
    fn has_its_number(&self, packet: &[u8]) -> bool {
        let is_at =
            |place: usize, number: &[u8]| packet.get(place..place + number.len()) == Some(number);
        match self {
            Question::Lease(number) => is_at(4, &number.to_be_bytes()),
            Question::Time(number) => is_at(24, &number.to_be_bytes()),
            Question::Names(asked) => is_at(0, &asked.number.to_be_bytes()),
        }
    }
}

// ---- the program ----

/// The role `packet`. `words` is what stands behind it on the command line.
pub fn main(words: &[String]) -> i32 {
    crate::contract::exit::finish(run(words, WITH_UDP).map(|()| 0))
}

/// [`main`] with the smallest version of Landlock that will do: a test runs on a computer whose kernel is older than ours.
///
/// # Errors
/// As [`begin`], or init does not listen any more.
pub fn run(words: &[String], wanted: u32) -> anyhow::Result<()> {
    let Begun {
        question,
        packet,
        mut line,
    } = begin(words, wanted)?;
    let mut bytes = Vec::new();
    let most = u64::try_from(PACKET_MOST)?;
    packet.take(most).read_to_end(&mut bytes)?;
    line.write_all(&serde_json::to_vec(&read(&question, &bytes))?)?;
    Ok(())
}

/// What the program has when its locks are closed.
pub struct Begun {
    pub question: Question,
    pub packet: File,
    /// To init, for the answer.
    pub line: std::os::unix::net::UnixStream,
}

/// The start of the program, up to where it may read the packet.
///
/// # Errors
/// [`Fault::Locks`]: a lock does not close, and nothing was read. Another error: init started it with other words.
pub fn begin(words: &[String], wanted: u32) -> anyhow::Result<Begun> {
    let question = Question::parse(words)
        .ok_or_else(|| anyhow::anyhow!("azinit {}: no question that it knows", roles::PACKET))?;
    let line = sys_raw::line_to_init()
        .map_err(|e| Fault::locks(format!("handle 3, the line to init: {e}")))?;
    let packet = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let not = |what: &'static str| move |e: io::Error| Fault::locks(format!("{what}: {e}"));
    goes_first().map_err(not("its place when memory runs out"))?;
    // init started it as its own user. It has no right of root, and now it can get none
    keep_only(CapabilitySet::empty(), KeptBy::ThisProgram).map_err(not("the rights of root"))?;
    work_little().map_err(not("the time to work"))?;
    locks::close(Node::Packets, &Reach::nothing(), wanted)?;
    Ok(Begun {
        question,
        packet,
        line,
    })
}

/// What stands in the packet.
fn read(question: &Question, packet: &[u8]) -> Said {
    match question {
        Question::Lease(number) => {
            let found = parse::dhcp_reply(packet, *number);
            let offer = found.and_then(|(kind, mut lease)| {
                let kind = Kind::of(kind)?;
                // a packet has room for hundreds of them
                lease.dns.truncate(NAME_SERVERS_MOST);
                Some(Offer {
                    kind,
                    addr: lease.addr,
                    mask: lease.mask,
                    router: lease.router,
                    dns: lease.dns,
                    server: lease.server,
                    seconds: lease.lease.get(),
                })
            });
            offer.map_or_else(
                || Said::NotThis("no answer of a DHCP server".into()),
                Said::Lease,
            )
        }
        Question::Time(number) => match parse::sntp_stamps(packet, *number) {
            Ok(Stamps { received, transmit }) => Said::Time { received, transmit },
            Err(why) => Said::NotThis(why.to_string()),
        },
        Question::Names(asked) => match asked.answer_in(packet) {
            Found::Addresses(all) => Said::Addresses(all),
            Found::NoSuchName => Said::NoSuchName,
            Found::NotThis(why) => Said::NotThis(why.into()),
        },
    }
}

// ---- init's side ----

/// Why a packet gave no answer. The words are for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoAnswer(String);

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The lease in `packet`, and the number of its kind, when it answers the request `number`.
#[must_use]
pub fn lease(packet: &[u8], number: u32) -> Option<(u8, Lease)> {
    let Ok(Said::Lease(offer)) = ask(&Question::Lease(number), packet) else {
        return None;
    };
    as_lease(offer)
}

/// The two times in the answer of a time server to the question `number`.
///
/// # Errors
/// It is not that answer.
pub fn time(packet: &[u8], number: u64) -> Result<Stamps, NoAnswer> {
    match ask(&Question::Time(number), packet)? {
        Said::Time { received, transmit } => Ok(Stamps { received, transmit }),
        other => Err(other.is_no_answer()),
    }
}

/// What a name server knows about a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known {
    /// None of them: the name is there without an address of this family.
    Addresses(Vec<IpAddr>),
    NoSuchName,
}

/// What the answer of a name server says.
///
/// # Errors
/// It is not the answer to this question.
pub fn addresses(packet: &[u8], asked: &Asked) -> Result<Known, NoAnswer> {
    match ask(&Question::Names(asked.clone()), packet)? {
        Said::Addresses(all) => Ok(Known::Addresses(that_can_be_asked(all, asked.family))),
        Said::NoSuchName => Ok(Known::NoSuchName),
        other => Err(other.is_no_answer()),
    }
}

impl Said {
    fn is_no_answer(self) -> NoAnswer {
        match self {
            Said::NotThis(why) => NoAnswer(super::disk_program::ask::plain(&why, 200)),
            Said::Lease(_) | Said::Time { .. } | Said::Addresses(_) | Said::NoSuchName => {
                NoAnswer("the answer to another question".into())
            }
        }
    }
}

/// Gives `packet` to a program of its own.
fn ask(question: &Question, packet: &[u8]) -> Result<Said, NoAnswer> {
    if !question.has_its_number(packet) {
        return Err(NoAnswer("a packet with another number".into()));
    }
    Reader {
        exe: &this_program(),
        starts_as: RunAs::User(USER),
    }
    .said(question, packet)
    .inspect_err(|why| crate::initwarn!("azinit {}: {why}", roles::PACKET))
}

/// The program that reads, and as whom it starts. A test has another one.
pub struct Reader<'a> {
    pub exe: &'a Path,
    pub starts_as: RunAs,
}

impl Reader<'_> {
    fn said(&self, question: &Question, packet: &[u8]) -> Result<Said, NoAnswer> {
        let said = self
            .bytes(&question.words(), packet)
            .map_err(|e| NoAnswer(e.to_string()))?;
        // the text is not repeated: a stranger may have written it
        serde_json::from_slice(&said)
            .map_err(|_| NoAnswer(format!("{} bytes that are no answer", said.len())))
    }

    /// What the program writes that is started with `words` and gets `packet`.
    ///
    /// # Errors
    /// The packet is longer than one can be, or the program gave no answer in time.
    pub fn bytes(&self, words: &[String], packet: &[u8]) -> io::Result<Vec<u8>> {
        let mut command = Command::new(self.exe);
        command.arg(roles::PACKET).args(words);
        one_answer::said(
            command,
            roles::PACKET,
            as_input(packet)?,
            self.starts_as,
            LIMITS,
        )
    }
}

/// A pipe with `packet` in it, whose other end is closed already.
fn as_input(packet: &[u8]) -> io::Result<OwnedFd> {
    if packet.len() > PACKET_MOST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "longer than a packet",
        ));
    }
    // a pipe holds 4 kB in any case, so this does not wait for the reader
    let (input, ours) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    File::from(ours).write_all(packet)?;
    Ok(input)
}

/// The lease as init uses it. The program is not believed: what the packet may not say, it may not say either.
fn as_lease(offer: Offer) -> Option<(u8, Lease)> {
    let is_one = |address: &Ipv4Addr| parse::unicast_v4(*address);
    match offer.kind {
        Kind::Offer | Kind::Ack if !is_one(&offer.addr) => return None,
        Kind::Offer | Kind::Ack | Kind::Nak => {}
    }
    let mut dns = offer.dns;
    dns.retain(is_one);
    dns.truncate(NAME_SERVERS_MOST);
    let lease = Lease {
        addr: offer.addr,
        mask: Some(offer.mask).filter(|mask| parse::contiguous_mask(*mask))?,
        router: offer.router.filter(is_one),
        dns,
        server: offer.server.filter(is_one),
        lease: Secs::new(offer.seconds.min(u64::from(u32::MAX))),
    };
    Some((offer.kind.number(), lease))
}

/// The addresses of this family to which a packet can go. The name server of somebody else can name this computer itself, or everybody.
fn that_can_be_asked(mut all: Vec<IpAddr>, family: Family) -> Vec<IpAddr> {
    all.retain(|address| match (address, family) {
        (IpAddr::V4(address), Family::V4) => parse::unicast_v4(*address),
        (IpAddr::V6(address), Family::V6) => {
            !address.is_unspecified() && !address.is_loopback() && !address.is_multicast()
        }
        (IpAddr::V4(_), Family::V6) | (IpAddr::V6(_), Family::V4) => false,
    });
    all.truncate(names::ADDRESSES_MOST);
    all
}

#[cfg(test)]
#[path = "net_reader_test.rs"]
mod tests;
