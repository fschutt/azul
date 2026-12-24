//! Where an app that keeps files runs (uploads, plugins, a database in a file). Two servers that both write such files end with two
//! different sites, so one server runs the app and the others pass its requests there: the server with the seat of the app.
//!
//! The seat is a fact in a file on each server (`seats/HOST` in the folder of the proxy), never worked out from what the servers look like at
//! the moment: a server that is down, a runner that starts again or a folder that was moved changes nothing. It is given once, by the
//! server with the lowest id, after every server of the network has answered and said whether it has files of the app ([`choose`]). After
//! that only a person moves it (`azproxy set --site HOST --runs-on SERVER`). Each move has a higher number, and the highest number holds.
//!
//! The files stay where they are when the seat moves: nothing here copies or deletes one.

use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::filelock;

use crate::{
    orderer, proxylist,
    records::FINGERPRINT_DIGITS,
    store::{valid_site_name, Store},
    strict::Lines,
};

static HEADER: &str = "azproxy-seat 1";
/// The most seats that a server keeps.
pub const MOST: usize = 4096;
/// The highest number that is read: a move adds one, so there is room above it.
const MOST_NUMBER: u64 = 1 << 62;

/// How far above the own number one is taken from another server. A move adds one, so a higher one is no work of a person, and one near
/// [`MOST_NUMBER`] would leave no room for the next move.
pub const MOST_AHEAD: u64 = 1_000_000;

/// Who said a seat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Said {
    /// A person, to the whole network.
    #[default]
    Network,
    /// A person, to a server that was alone or in more than one network ([`HERE`]). The others did not hear of it and may have run the
    /// app meanwhile, so it never takes the app away from another server, and gives way to none: a person says whose files count.
    Alone,
    /// Nobody: the rule of the network gave it while no other server had files ([`choose`]). A server that comes later with files of its own
    /// did not take part in that, so it does not take such a seat: a person says whose files count.
    Given,
}

impl Said {
    const fn word(self) -> &'static str {
        match self {
            Said::Network => "network",
            Said::Alone => "alone",
            Said::Given => "given",
        }
    }

    fn of(word: &str) -> Option<Said> {
        [Said::Network, Said::Alone, Said::Given].into_iter().find(|said| said.word() == word)
    }
}

/// The seat of an app: the id of the server that runs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat {
    pub number: u64,
    pub server: String,
    pub said: Said,
}

fn dir(root: &Path) -> PathBuf {
    root.join("seats")
}

/// The file with the seat of `app`.
#[must_use]
pub fn file(root: &Path, app: &str) -> PathBuf {
    dir(root).join(app)
}

impl Seat {
    /// Whether this one holds and not `other`. With the same number what a person said holds and not what the rule gave: he may have said it to a
    /// server that did not know of the rule's seat. Two of the rule with the same number come from two lists of the network at the same moment;
    /// the lower id holds then, on every server.
    #[must_use]
    pub fn beats(&self, other: &Seat) -> bool {
        let rank = |seat: &Seat| (seat.number, seat.said == Said::Network);
        !self.clashes(other) && (rank(self), Reverse(&self.server)) > (rank(other), Reverse(&other.server))
    }

    /// Whether the two servers may both have written files of the app, so that no number decides between them.
    #[must_use]
    pub fn clashes(&self, other: &Seat) -> bool {
        self.server != other.server && (self.said == Said::Alone || other.said == Said::Alone)
    }

    #[must_use]
    pub fn to_word(&self) -> String {
        let said = if self.said == Said::Network { String::new() } else { format!(":{}", self.said.word()) };
        format!("{}:{}{said}", self.number, self.server)
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Seat> {
        let (number, rest) = word.split_once(':')?;
        let (server, said) = match rest.split_once(':') {
            Some((server, said)) => (server, Said::of(said).filter(|said| *said != Said::Network)?),
            None => (rest, Said::Network),
        };
        let number = number.parse().ok().filter(|number| (1..=MOST_NUMBER).contains(number))?;
        let is_id = server.len() == FINGERPRINT_DIGITS && server.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        is_id.then(|| Seat { number, server: server.to_string(), said })
    }

    /// The seat of `app` that is written down here; `None` when there is none.
    ///
    /// # Errors
    ///
    /// A sentence for a file that cannot be read: nobody may take it for no seat.
    pub fn read(root: &Path, app: &str) -> Result<Option<Seat>, String> {
        let path = file(root, app);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("{}: {error}", path.display())),
            Ok(_) => {}
        }
        let text = Store::read_text(&path).map_err(|failure| failure.message)?;
        let (number, server, said) = (|| {
            let mut lines = Lines::new("the seat of an app", &text, HEADER)?;
            let words = (lines.line("number")?.to_string(), lines.line("server")?.to_string(), lines.line("said")?.to_string());
            lines.end()?;
            Ok(words)
        })()
        .map_err(|failure: Failure| failure.message)?;
        let word = if said == Said::Network.word() { format!("{number}:{server}") } else { format!("{number}:{server}:{said}") };
        Seat::parse(&word).map(Some).ok_or_else(|| format!("{} holds no seat of an app", path.display()))
    }

    fn write(&self, root: &Path, app: &str) -> Result<(), String> {
        let text = format!("{HEADER}\nnumber {}\nserver {}\nsaid {}\n", self.number, self.server, self.said.word());
        perm::write_file(&file(root, app), text.as_bytes(), 0o600, true).map_err(|failure| failure.message)
    }
}

/// Holds the seats of `root` for one change: `azproxy set` and the running proxy both write them.
fn hold(root: &Path) -> Result<fs::File, String> {
    perm::make_private_dir(&dir(root)).map_err(|failure| failure.message)?;
    filelock::hold(&filelock::beside(&dir(root))).map_err(|error| error.detail)
}

/// Every seat that is written down here. One that cannot be read is there with its reason.
///
/// # Errors
///
/// A sentence when the folder cannot be read.
pub fn all(root: &Path) -> Result<BTreeMap<String, Result<Seat, String>>, String> {
    let wrong = |error: io::Error| format!("{}: {error}", dir(root).display());
    let entries = match fs::read_dir(dir(root)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        entries => entries.map_err(wrong)?,
    };
    let mut found = BTreeMap::new();
    for entry in entries.take(2 * MOST) {
        let Ok(name) = entry.map_err(wrong)?.file_name().into_string() else { continue };
        // What a write leaves beside a file has no name of a site.
        if !valid_site_name(&name) || found.len() >= MOST {
            continue;
        }
        match Seat::read(root, &name) {
            Ok(Some(seat)) => drop(found.insert(name, Ok(seat))),
            Ok(None) => {}
            Err(why) => drop(found.insert(name, Err(why))),
        }
    }
    Ok(found)
}

/// Writes the seat down that another server knows, unless the one that is here holds. Returns the one that holds.
///
/// # Errors
///
/// A sentence for a disk that does not take it.
pub fn take(root: &Path, app: &str, theirs: &Seat) -> Result<Seat, String> {
    let _held = hold(root)?;
    // One that cannot be read gives way: the other servers have the same one.
    if let Ok(Some(own)) = Seat::read(root, app) {
        if !theirs.beats(&own) {
            return Ok(own);
        }
    }
    theirs.write(root, app).map(|()| theirs.clone())
}

/// Moves the seat of `app` to `server`: the number goes up by one.
///
/// # Errors
///
/// A sentence for a disk that does not take it.
pub fn set(root: &Path, app: &str, server: &str, said: Said) -> Result<Seat, String> {
    let _held = hold(root)?;
    let before = Seat::read(root, app).ok().flatten().map_or(0, |seat| seat.number);
    let seat = Seat { number: before.saturating_add(1), server: server.to_string(), said };
    seat.write(root, app).map(|()| seat)
}

/// The code of the refusal of a server that does not hold the site.
pub static NO_SITE: &str = "no-site";

/// The word for the server that is asked itself: the way for one that is alone or in more than one network.
pub static HERE: &str = "here";

/// `azproxy set --site HOST --runs-on SERVER` on the server with the folder `root`: `server` is a name of the signed list of its network, or
/// an id, or [`HERE`]. The running proxy sees the file within a second, and the other servers hear of it from this one.
///
/// # Errors
///
/// A refusal for a server that is in no network or in more than one, a name that is not in its list, or a server without a runner that is to
/// run the app itself; an IO failure.
pub fn move_to(root: &Path, app: &str, server: &str) -> Result<Seat, Failure> {
    let refused = |why: String| Failure::new(exit::REFUSED, "seat", why);
    let io = |why: String| Failure::new(exit::IO, "io", why);
    // a mistyped name would leave a seat for a site that nobody has
    if !Store::new(root).site(app).is_ok_and(|site| site.root().is_dir()) {
        return Err(Failure::new(exit::REFUSED, NO_SITE, format!("this server has no site {app}")));
    }
    let own = crate::control::proxy_fingerprint(&Store::new(root))?;
    // A server that left a network holds its last list still, which names it no more: that is no network of it.
    let names_it = |list: &proxylist::ProxyList| list.member(&own).is_some();
    if server == HERE {
        // With a damaged list it is alone too.
        let lists: Vec<_> = proxylist::networks(root).iter().map(|network| proxylist::held(root, network).ok().flatten()).filter(|list| list.as_ref().is_none_or(names_it)).collect();
        let said = if matches!(lists.as_slice(), [Some(list)] if list.members.len() > 1) { Said::Network } else { Said::Alone };
        return set(root, app, &own, said).map_err(io);
    }
    let networks = proxylist::networks(root);
    let mut lists = Vec::new();
    for network in &networks {
        lists.extend(proxylist::held(root, network)?.filter(names_it));
    }
    let [list] = lists.as_slice() else {
        return Err(refused(format!("this server is in {} networks, so it runs its apps by itself: --runs-on here", lists.len())));
    };
    let Some(member) = list.members.iter().find(|member| member.name == server || member.id == server) else {
        let names: Vec<&str> = list.members.iter().map(|member| member.name.as_str()).collect();
        return Err(refused(format!("{server} is no server of the network {}: it has {}", list.network, names.join(", "))));
    };
    // Else the app is off everywhere until somebody moves it back.
    if member.id == own && !crate::runner_says::can_run_apps(root) {
        return Err(refused(format!("{} has no app runner, so it cannot run the app: azproxy install --runner puts one there", member.name)));
    }
    set(root, app, &member.id, Said::Network).map_err(io)
}

/// Where an app runs, as one server sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// It is not known yet. The app is not started here and not stopped here.
    #[default]
    Open,
    /// The app keeps no files: every server runs it.
    Any,
    Here,
    /// On the server with this id; here it is stopped.
    There(String),
    /// Nobody can say where, and why: a person has to do something. As [`Place::Open`] for the app.
    Stuck(String),
}

/// Whether a server needs a seat for an app, and what it knows of the files of the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Need {
    /// The app keeps no files, or its seat is known.
    #[default]
    None,
    /// The server cannot say now whether it has files of the app.
    Unknown,
    Empty,
    Files,
}

impl Need {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Need::None => "-",
            Need::Unknown => "?",
            Need::Empty => "0",
            Need::Files => "1",
        }
    }

    #[must_use]
    pub fn of(word: &str) -> Option<Need> {
        [Need::None, Need::Unknown, Need::Empty, Need::Files].into_iter().find(|need| need.word() == word)
    }
}

/// One server as the one that gives the seat sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub id: String,
    pub need: Need,
    /// It has a runner, so it can run the app.
    pub runs: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Give(String),
    /// More than one server has files of its own: a person says which ones count. Until then each runs the app with its own.
    Several,
    Wait,
}

/// Which server gets the seat of `app`: the one that has files of it, or, for an app that nobody has files of, one of those that can run
/// it, by a rule that spreads the apps over the servers.
#[must_use]
pub fn choose(app: &str, seen: &[Seen]) -> Choice {
    let with = |need: Need| seen.iter().filter(move |one| one.need == need);
    if with(Need::Unknown).next().is_some() {
        return Choice::Wait;
    }
    let mut files = with(Need::Files);
    match (files.next(), files.next()) {
        (Some(one), None) => Choice::Give(one.id.clone()),
        (Some(_), Some(_)) => Choice::Several,
        (None, _) => {
            let able: Vec<&str> = with(Need::Empty).filter(|one| one.runs).map(|one| one.id.as_str()).collect();
            orderer::orderer(&able, app).map_or(Choice::Wait, |id| Choice::Give(id.to_string()))
        }
    }
}

#[cfg(test)]
#[path = "seat_test.rs"]
mod tests;
