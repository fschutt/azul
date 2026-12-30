//! Between the computer of the owner and an order: the one program that a stranger can reach on a server that was started from the ISO.
//!
//! init accepts a connection and starts this program for it, as a user of its own and with no right at all. The program closes its locks, and only then
//! reads from the connection. It does the link of `libs/mesh`: the two ends prove who they are, and nobody but the owner's computer gets past that. Then it
//! hands on what comes, and gives back the answer. It reads no order. The process that carries the order out checks the signature once more and trusts
//! nothing that comes from here, so whoever takes this program over can hold orders back, and that is all.

use std::{
    io::{self, Read as _, Write as _},
    net::{Shutdown, TcpStream},
    os::{
        fd::{AsFd as _, OwnedFd},
        unix::net::UnixStream,
    },
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_mesh::{
    door::{Begun, Door, Full},
    fault::{Fault, Odd},
    link,
    me::{Members, NoMe},
    record::Kind,
    Id, Me, Member, NetworkKind,
};
use azlin_orders::Zeroizing;
use azlin_proto::{
    iso_start::{Asks, ANSWER_MOST, NETWORK},
    keys::Seed,
};
use azlin_syscalls::{
    node::Node,
    reach::{reads_if_there, Connects, Reach, Sends, Tcp, Udp, WITH_UDP},
};

use crate::{contract::exit::Fault as Ends, init::locks, util::sys_raw};

/// How long the owner's computer may take for each piece.
const FOR_A_PIECE: Duration = Duration::from_secs(60);
/// More than the settings of this program ever have.
const SETTINGS_MOST: u64 = 1024;

/// What init gives to this program: the key of the link, and whom it lets in.
pub struct Settings {
    pub seed: Seed,
    pub owner: Id,
}

impl Settings {
    /// As they go over the standard input: two lines.
    #[must_use]
    pub fn text(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("{}\n{}\n", self.seed.to_b64(), self.owner))
    }

    fn read(text: &str) -> Option<Settings> {
        let mut lines = text.lines();
        let seed = Seed::from_b64(lines.next()?).ok()?;
        let owner = Id::parse(lines.next()?)?;
        lines.next().is_none().then_some(Settings { seed, owner })
    }
}

/// Why nobody was served.
#[derive(Debug)]
pub enum Unserved {
    /// This server cannot make a link.
    Me(NoMe),
    Full(Full),
    Link(Fault),
}

impl std::fmt::Display for Unserved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unserved::Me(why) => why.fmt(f),
            Unserved::Full(why) => why.fmt(f),
            Unserved::Link(why) => why.fmt(f),
        }
    }
}

impl From<Fault> for Unserved {
    fn from(fault: Fault) -> Unserved {
        Unserved::Link(fault)
    }
}

impl From<io::Error> for Unserved {
    fn from(error: io::Error) -> Unserved {
        Unserved::Link(error.into())
    }
}

/// `azinit setup-door`. Its settings are on the standard input, the connection is its standard output, and handle 3 leads to the order.
pub fn main() -> i32 {
    match begin() {
        Ok((stream, orders, settings)) => match serve(stream, &orders, &settings) {
            Ok(()) => 0,
            // strangers come all the time, and each would be a line in the log
            Err(_) => 1,
        },
        Err(error) => crate::contract::exit::finish(Err(error)),
    }
}

fn begin() -> anyhow::Result<(TcpStream, UnixStream, Settings)> {
    let orders = sys_raw::line_to_init()?;
    let mut text = Zeroizing::new(String::new());
    let input: OwnedFd = io::stdin().as_fd().try_clone_to_owned()?;
    std::fs::File::from(input)
        .take(SETTINGS_MOST)
        .read_to_string(&mut text)?;
    let settings = Settings::read(&text)
        .ok_or_else(|| Ends::config("the settings of the installer cannot be read"))?;
    let stream = TcpStream::from(io::stdout().as_fd().try_clone_to_owned()?);
    locks::close(Node::Installer, &reach(), WITH_UDP)?;
    Ok((stream, orders, settings))
}

/// It opens nothing: what it works with was open when it started.
fn reach() -> Reach {
    Reach {
        places: vec![reads_if_there("/dev/urandom")],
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

/// One link: a word, an order, and the answer to it. Nothing goes to `orders` before the other side has proved that it is the owner's computer.
pub fn serve(stream: TcpStream, orders: &UnixStream, settings: &Settings) -> Result<(), Unserved> {
    let owner = settings.owner;
    let members = Members::new(NetworkKind::Storage, move |network, id| {
        if network == NETWORK && *id == owner {
            Member::Yes
        } else {
            Member::No
        }
    });
    let provider = Arc::new(crate::s3d::cluster::tls::hybrid_provider());
    let me = Me::new(settings.seed.mesh_keys(), provider, members.clone()).map_err(Unserved::Me)?;
    // there is no list of servers that could be older than another one: the owner stands in the ISO
    let begun = Begun::by_itself(NETWORK, members, Arc::new(|_| None), 0, 0);
    let place = Door::new(vec![begun])
        .enter(stream.peer_addr()?)
        .map_err(Unserved::Full)?;
    let mut link = link::answer(&me, place, stream, Vec::new())?;

    let word = link.question(in_a_moment())?;
    let asks = Asks::parse(&word).ok_or(Fault::Odd(Odd::Words))?;
    let mut to = orders;
    let mut is_taken = to
        .write_all(format!("{}\n", asks.word()).as_bytes())
        .is_ok();
    loop {
        match link.receive(in_a_moment())? {
            // an order that was refused reads no further. The rest of its file is taken all the same, so that the answer finds somebody who listens
            (Kind::Data, piece) => {
                let piece = Zeroizing::new(piece);
                is_taken = is_taken && to.write_all(&piece).is_ok();
            }
            (Kind::End, _) => break,
            (Kind::Ask | Kind::Reply, _) => return Err(Fault::Odd(Odd::NoQuestion).into()),
        }
    }
    // the order sees the end of its input. When it has ended already, there is nobody to tell
    let _ = orders.shutdown(Shutdown::Write);
    let mut answer = Vec::new();
    orders
        .take(ANSWER_MOST as u64 + 1)
        .read_to_end(&mut answer)?;
    if answer.is_empty() || answer.len() > ANSWER_MOST {
        // the owner's computer then says that nobody knows what came of the order
        return Err(Fault::Closed.into());
    }
    link.reply(b"", &answer, b"", in_a_moment())?;
    Ok(())
}

fn in_a_moment() -> Instant {
    Instant::now() + FOR_A_PIECE
}

#[cfg(test)]
#[path = "door_test.rs"]
mod tests;
