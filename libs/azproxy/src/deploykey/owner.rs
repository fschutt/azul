//! The owner's side of the deploy keys, for `azproxy deploy-key` and for AzWorkspace. The list of a site is on its servers. A change reads the
//! newest one, makes the next, signs it with the control key and gives it to each of them; a server that misses it takes it from another one of
//! the site. This computer remembers the last list that it signed and every key that it ended ([`Ended`]), and every server the keys that it saw stopped: a change
//! that finds only a server that is behind does not sign a stopped key again. The secret half of a new key is made here, handed to whoever asked once, and kept nowhere.

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::text::hex;
use azul_crypto::{sig::SigningKeys, Rng};
use serde_json::{json, Value};

use super::{
    list::{self, Key, Keys, May, Yes, MAX_KEYS, MAX_STOPPED, MAX_YES, MOST_DAYS, MOST_MB_DAY, MOST_PREVIEWS},
    take,
    ticket::Do,
    Secret,
};
use crate::{limits::Limits, records::{ForServer, Refusal}, store::Store};

/// What a new key is to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wish {
    pub name: String,
    pub may: May,
    pub days: u64,
    pub previews: u64,
    pub mb_day: u64,
    /// The account that makes it; empty for the owner.
    pub by: String,
}

impl Wish {
    /// A key with the usual limits.
    #[must_use]
    pub fn new(name: &str, may: May) -> Wish {
        Wish { name: name.to_string(), may, days: list::DEFAULT_DAYS, previews: list::DEFAULT_PREVIEWS, mb_day: list::DEFAULT_MB_DAY, by: String::new() }
    }

    fn check(&self) -> Result<(), Failure> {
        let bad = |words: String| Err(Failure::usage(words));
        if !list::valid_name(&self.name) {
            return bad(format!("the name of a deploy key is one line of at most {} characters", list::MAX_NAME));
        }
        if !list::valid_by(&self.by) {
            return bad("--by is the id of an account: letters, digits, dots, dashes and colons".to_string());
        }
        if !(1..=MOST_DAYS).contains(&self.days) {
            return bad(format!("a deploy key is good for 1 to {MOST_DAYS} days"));
        }
        if self.previews > MOST_PREVIEWS {
            return bad(format!("a deploy key has at most {MOST_PREVIEWS} previews open"));
        }
        if !(1..=MOST_MB_DAY).contains(&self.mb_day) {
            return bad(format!("a deploy key uploads 1 to {MOST_MB_DAY} MiB a day"));
        }
        Ok(())
    }
}

/// What is changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A new key. Its secret half stays with the caller ([`Secret`]).
    Add { id: [u8; 32], wish: Wish },
    /// The key with this name or id is over.
    Stop(String),
    /// The key with this name or id is over, and the one with the id `id` takes its name, its rights and its end. One list says both: there is
    /// no moment with two keys or with none.
    Rotate { word: String, id: [u8; 32], by: String },
    /// This build, which waits for a person, goes live.
    Yes(Yes),
    /// The same keys, for the servers that have the site now.
    Servers,
}

fn empty(site: &str) -> Keys {
    Keys { site: site.to_string(), servers: Vec::new(), serial: 0, issued: 0, keys: Vec::new(), yes: Vec::new(), stopped: Vec::new() }
}

/// The list that a change of `site` starts from: the newest of `lists`, without a key that one of them, or `stopped`, says is over. Without a
/// list, one that has only the stopped ids; `None` when there are none either.
#[must_use]
pub fn base(site: &str, lists: &[Keys], stopped: &[[u8; 32]]) -> Option<Keys> {
    let newest = lists.iter().fold(None, |best: Option<&Keys>, keys| if best.is_none_or(|best| keys.replaces(best)) { Some(keys) } else { best });
    if newest.is_none() && stopped.is_empty() {
        return None;
    }
    let mut newest = newest.cloned().unwrap_or_else(|| empty(site));
    // The ones of the newest list last: they are the ones that stay when there are too many.
    let mut over: Vec<[u8; 32]> = Vec::new();
    for id in stopped.iter().chain(lists.iter().flat_map(|keys| &keys.stopped)).chain(&newest.stopped) {
        over.retain(|known| known != id);
        over.push(*id);
    }
    newest.keys.retain(|key| !over.contains(&key.id));
    over.drain(..over.len().saturating_sub(MAX_STOPPED));
    newest.stopped = over;
    Some(newest)
}

fn stop(keys: &mut Keys, id: [u8; 32]) {
    keys.keys.retain(|key| key.id != id);
    keys.stopped.push(id);
    let from = keys.stopped.len().saturating_sub(MAX_STOPPED);
    keys.stopped.drain(..from);
}

fn refused(refusal: Refusal) -> Failure {
    Failure::new(exit::REFUSED, refusal.code, refusal.text)
}

/// The list that follows `held` (or the first one of `site`) with `change`, for `servers`.
///
/// # Errors
///
/// A usage failure for a wish out of range; `deploy-name` for a name that is taken, `deploy-many` over the most keys, `deploy-no-key`.
pub fn next(site: &str, servers: &[ForServer], held: Option<&Keys>, change: &Change, now: u64) -> Result<Keys, Failure> {
    let refuse = |code: &'static str, words: String| Failure::new(exit::REFUSED, code, words);
    let mut keys = held.cloned().unwrap_or_else(|| empty(site));
    match change {
        Change::Add { id, wish } => {
            wish.check()?;
            if keys.keys.iter().any(|key| key.name == wish.name) {
                return Err(refuse("deploy-name", format!("{site} has a deploy key {} already: another name, or stop that one first", wish.name)));
            }
            // The ones that have ended make room.
            if keys.keys.len() >= MAX_KEYS {
                keys.keys.retain(|key| key.until > now);
            }
            if keys.keys.len() >= MAX_KEYS {
                return Err(refuse("deploy-many", format!("{site} has {MAX_KEYS} deploy keys, and that is the most: stop one first")));
            }
            keys.keys.push(Key { id: *id, name: wish.name.clone(), may: wish.may, made: now, until: now + wish.days * 86_400, previews: wish.previews, mb_day: wish.mb_day, by: wish.by.clone() });
        }
        Change::Stop(word) => {
            let id = keys.find(word).map_err(refused)?.id;
            stop(&mut keys, id);
        }
        Change::Rotate { word, id, by } => {
            if !list::valid_by(by) {
                return Err(Failure::usage("--by is the id of an account: letters, digits, dots, dashes and colons"));
            }
            let old = keys.find(word).map_err(refused)?.clone();
            if old.until <= now {
                return Err(refuse("deploy-ended", format!("the deploy key {} of {site} has ended: make a new one (azproxy deploy-key create)", old.name)));
            }
            stop(&mut keys, old.id);
            keys.keys.push(Key { id: *id, made: now, by: by.clone(), ..old });
        }
        Change::Yes(yes) => {
            keys.yes.retain(|other| other.build != yes.build);
            keys.yes.push(*yes);
            let from = keys.yes.len().saturating_sub(MAX_YES);
            keys.yes.drain(..from);
        }
        Change::Servers => {}
    }
    // The time as the number: a list that a server holds which did not answer is older than this one, whatever its number is.
    Ok(Keys { servers: servers.to_vec(), serial: keys.serial.saturating_add(1).max(now), issued: now, ..keys })
}

/// What one server says about the keys of a site: who used them, what waits with the ticket of its key and all that it asks for, what the owner
/// let there last, what is open, and which keys it saw stopped. The tickets are signed by the keys; nothing else of it is signed.
#[must_use]
pub fn state(site: &Store, now: u64) -> Value {
    let uses = take::uses(site);
    let last = |id: &[u8; 32]| uses.iter().rev().find(|used| used.key == *id);
    let mut seen: Vec<[u8; 32]> = Vec::new();
    for used in uses.iter().rev() {
        if !seen.contains(&used.key) {
            seen.push(used.key);
        }
    }
    let last_uses: Vec<Value> = seen
        .iter()
        .filter_map(last)
        .map(|used| json!({"key": hex(&used.key), "at": used.at, "did": used.what.word(), "version": used.version, "commit": used.commit, "from": used.from.map(|ip| ip.to_string())}))
        .collect();
    let live = site.current().ok().flatten().and_then(|dir| crate::site::Live::read(&dir).ok());
    let tickets = take::tickets(site);
    let of = |what: Do| tickets.iter().filter(move |signed| signed.ticket.what == what).filter(|signed| site.version_dir(&signed.ticket.build).is_some());
    // What waits was written by whoever has a key: all of it together has one share of the answer, whatever is in it.
    let mut left = MOST_ASKS;
    let mut fits = |text: String| {
        let printed = json!(text).to_string().len();
        let fits = printed <= left;
        left -= if fits { printed } else { 0 };
        fits.then_some(text)
    };
    let waiting: Vec<Value> = of(Do::Ask)
        .filter(|signed| live.as_ref().is_none_or(|live| signed.ticket.version > live.version))
        .take(take::MOST_WAITING)
        .map(|signed| json!({"ticket": signed.text, "asks": take::asks_of(site, signed).and_then(|asks| fits(asks.to_text()))}))
        .collect();
    let keys = list::held(site, now).ok().flatten();
    let let_last = keys.as_ref().and_then(|keys| take::let_by_owner(site, keys, &azlin_sdt::Limits::default()).ok().flatten()).map(|asks| asks.to_text()).filter(|text| json!(text).to_string().len() <= MOST_ASKS);
    let previews: Vec<Value> = of(Do::Preview)
        .filter_map(|signed| Some((signed, signed.ticket.link.as_ref().filter(|link| link.until > now)?)))
        .map(|(signed, link)| json!({"key": hex(&signed.key), "version": signed.ticket.version, "at": signed.ticket.issued, "until": link.until, "commit": signed.ticket.commit}))
        .collect();
    let by_key = live.as_ref().and_then(|live| tickets.iter().find(|signed| signed.ticket.build == live.root)).map(|signed| hex(&signed.key));
    json!({"live": live.map(|live| live.version), "live_by": by_key, "uses": last_uses, "waiting": waiting, "previews": previews, "let": let_last, "serial": keys.map_or(0, |keys| keys.serial)})
}

/// The most bytes, as they are printed, of what all waiting versions together ask for, and of what the owner let last. A page with more has to be
/// put live by the owner himself. The ssh of the owner reads 1 MiB.
const MOST_ASKS: usize = 200 * 1024;

/// What a server answers to `azproxy deploy-key raw`: what a stop needs comes first, and what a key can fill comes last.
///
/// ```text
/// azproxy-deploy-keys-raw 1 held
/// stopped HEX HEX
/// the signed list, three lines
/// state
/// {...}
/// ```
#[must_use]
pub fn raw(site: Option<&Store>, now: u64) -> String {
    let header = super::command::RAW_HEADER;
    let Some(site) = site else { return format!("{header} no-site\nstopped\nstate\nnull\n") };
    let (word, text) = match list::held_text(site) {
        Ok(None) => ("none", String::new()),
        // Only what this server has checked itself.
        Ok(Some(text)) if list::held(site, now).is_ok() => ("held", text),
        _ => ("damaged", String::new()),
    };
    let stopped: String = list::stopped_here(site).unwrap_or_default().iter().rev().take(MAX_STOPPED).map(|id| format!(" {}", hex(id))).collect();
    format!("{header} {word}\nstopped{stopped}\n{text}state\n{}\n", state(site, now))
}

/// Reads [`raw`]: the word, the stopped ids, the signed list, and the state. When the end was cut off, the state is only that it was.
#[must_use]
pub fn parse_raw(answer: &str) -> Option<(&str, Vec<[u8; 32]>, &str, Value)> {
    let (first, rest) = answer.split_once('\n')?;
    let word = first.strip_prefix(super::command::RAW_HEADER)?.trim();
    let (stopped, rest) = rest.split_once('\n')?;
    let stopped = stopped.strip_prefix("stopped")?.split_whitespace().filter_map(azlin_sdt::text::unhex::<32>).collect();
    let at = if rest.starts_with("state\n") { 0 } else { rest.find("\nstate\n")? + 1 };
    let state = serde_json::from_str(rest[at + 6..].trim_end()).unwrap_or_else(|_| json!({"cut": true}));
    Some((word, stopped, &rest[..at], state))
}

/// Makes the next list of the site on this computer's own proxy, for `--root`.
///
/// # Errors
///
/// As [`next`] and [`list::accept`].
pub fn change_here(proxy: &Store, site: &str, change: &Change, control_key: &SigningKeys, limits: &Limits, now: u64, rng: &mut dyn Rng) -> Result<Keys, Failure> {
    let folder = proxy.site(site)?;
    let held = list::held(&folder, now)?;
    let mut servers = held.as_ref().map(|held| held.servers.clone()).unwrap_or_default();
    let own = crate::serverlist::here(proxy)?;
    servers.retain(|server| server.id != own.id);
    servers.push(own);
    let held = base(site, held.as_slice(), &list::stopped_here(&folder).unwrap_or_default());
    let keys = next(site, &servers, held.as_ref(), change, now)?;
    let text = list::sign(&keys, control_key, now, rng).map_err(refused)?;
    list::accept(proxy, &text, now)?;
    take::settle_now(&folder, limits, now).map_err(|failure| Failure { message: format!("the list of the deploy keys is taken, and the previews are not in line with it yet: {}", failure.message), ..failure })?;
    Ok(keys)
}

/// A new key: its secret half and the change that puts it on the list.
///
/// # Errors
///
/// `deploy-key` when the random source or the signature role fails.
pub fn new_key(site: &str, wish: Wish, rng: &mut dyn Rng) -> Result<(Secret, Change), Failure> {
    wish.check()?;
    let secret = Secret::generate(site, rng).map_err(refused)?;
    let id = secret.id().map_err(refused)?;
    Ok((secret, Change::Add { id, wish }))
}

/// A key that takes the place of the one with the name or id `word`: its secret half and the change.
///
/// # Errors
///
/// `deploy-key` when the random source or the signature role fails.
pub fn new_key_for(site: &str, word: &str, by: &str, rng: &mut dyn Rng) -> Result<(Secret, Change), Failure> {
    let secret = Secret::generate(site, rng).map_err(refused)?;
    let id = secret.id().map_err(refused)?;
    Ok((secret, Change::Rotate { word: word.to_string(), id, by: by.to_string() }))
}

#[cfg(feature = "install")]
pub use remote::{change, ended, give, gone, lists_on, read, remember_ended, Ended, Given, Holding, Read, Report};

#[cfg(feature = "install")]
mod remote {
    use std::io::Write;

    use azdrive_cli::tools::{
        exit::{self, Failure},
        perm,
    };
    use azlin_sdt::text::{hex, unhex};
    use azul_crypto::Rng;
    use azworkspace_core::ssh::SshTransport;
    use serde_json::Value;

    use super::{base, next, parse_raw, refused, Change};
    use crate::{
        deploykey::list::{self, Keys},
        home::Home,
        outcome::{self, Answer, Answers, Cause, End, Reason},
        serverlist::for_servers,
        visitor::owner::{hand_one, id_of, run_command},
    };

    /// What one server holds.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Holding {
        /// The keys that it saw stopped.
        pub stopped: Vec<[u8; 32]>,
        /// Whether the server has the site.
        pub site: bool,
        /// Its list, checked.
        pub keys: Option<Keys>,
        /// What [`super::state`] said there.
        pub state: Value,
    }

    impl Holding {
        /// The serial of its list, 0 for none.
        #[must_use]
        pub fn serial(&self) -> u64 {
            self.keys.as_ref().map_or(0, |keys| keys.serial)
        }
    }

    /// What the servers of a site hold.
    #[derive(Debug)]
    pub struct Read {
        /// The list that a change starts from ([`base`]): of the servers that answered and of what this computer signed last.
        pub held: Option<Keys>,
        /// What each server holds.
        pub servers: Answers<Holding>,
        /// The keys that the newest signed list still has and that are over: the name, and who says so. The next change signs them off.
        pub over: Vec<(String, String)>,
        /// The servers of the list that this computer does not know, by their ids. They stay on it.
        pub unknown: Vec<String>,
        /// The servers of the list that were taken out of this computer, by their ids. The next list does not name them.
        pub removed: Vec<String>,
    }

    /// What a change did.
    #[derive(Debug)]
    pub struct Report {
        pub keys: Keys,
        /// Which servers took the list: at least one of those that this computer knows has it, or may have it. One that this computer does not
        /// know has a row too, by the first digits of its id. A server that does not have the list takes it from another one of the site; until
        /// then an old key works there.
        pub answers: Answers<()>,
    }

    /// What came of [`give`].
    #[must_use]
    #[derive(Debug)]
    pub enum Given {
        /// The site has no deploy keys.
        NoKeys,
        /// Which servers have the list that names the new one.
        Told(Answers<()>),
    }

    fn note_file(home: &Home, site: &str) -> std::path::PathBuf {
        home.dir().join("deploy-keys").join(format!("{site}.txt"))
    }

    /// A key that this computer ended: it was stopped, another one took its place, or its site was taken away. Such a key is never signed again, for no site and in no
    /// network. All of them stand in one file, a line `ID SITE NAME` for each, the oldest first. The name is for the owner, who says it again when a server missed the
    /// stop; it is empty when nobody knows it any more.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Ended {
        pub id: [u8; 32],
        pub site: String,
        pub name: String,
    }

    /// The most bytes of the file: some hundred thousand keys.
    const ENDED_MAX: u64 = 32 * 1024 * 1024;

    fn ended_file(home: &Home) -> std::path::PathBuf {
        home.dir().join("deploy-keys-ended")
    }

    /// The keys that this computer ended.
    ///
    /// # Errors
    ///
    /// (78, `deploy-note`) for a file that cannot be read: a key that is over would be signed again.
    pub fn ended(home: &Home) -> Result<Vec<Ended>, Failure> {
        let path = ended_file(home);
        if is_missing(&path) {
            return Ok(Vec::new());
        }
        let odd = || Failure::config("deploy-note", format!("{} is not the list of the ended deploy keys", path.display()));
        let text = String::from_utf8(perm::read_capped(&path, ENDED_MAX)?).map_err(|_| odd())?;
        let read = |line: &str| {
            let mut words = line.splitn(3, ' ');
            Some(Ended { id: unhex::<32>(words.next()?)?, site: words.next()?.to_string(), name: words.next()?.to_string() })
        };
        if !text.is_empty() && !text.ends_with('\n') {
            return Err(odd());
        }
        text.lines().map(|line| read(line).ok_or_else(odd)).collect()
    }

    /// Adds `more` to the ended keys of this computer. One that is on the list already stays as it is there, unless its name was not known.
    ///
    /// # Errors
    ///
    /// As [`ended`]; an IO failure (74).
    pub fn remember_ended(home: &Home, more: &[Ended]) -> Result<(), Failure> {
        if more.is_empty() {
            return Ok(());
        }
        perm::make_private_dir(home.dir())?;
        let path = ended_file(home);
        let _alone = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
        let before = ended(home)?;
        let mut all = before.clone();
        for one in more {
            match all.iter_mut().find(|known| known.id == one.id) {
                Some(known) if known.name.is_empty() => known.name.clone_from(&one.name),
                Some(_) => {}
                None => all.push(one.clone()),
            }
        }
        if all == before {
            return Ok(());
        }
        let text: String = all.iter().map(|one| format!("{} {} {}\n", hex(&one.id), one.site, one.name)).collect();
        perm::write_file(&path, text.as_bytes(), 0o600, true)
    }

    fn end_of(site: &str, key: &list::Key) -> Ended {
        Ended { id: key.id, site: site.to_string(), name: key.name.clone() }
    }

    fn is_missing(path: &std::path::Path) -> bool {
        std::fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    }

    /// The lists of the deploy keys of `site` that `servers` hold. The note of this computer is about one network, and the site may be in several with keys of its own.
    /// A server that does not answer is left out: it does not hear that the site goes either.
    #[must_use]
    pub fn lists_on(ssh: &dyn SshTransport, home: &Home, servers: &[&str], site: &str, now: u64) -> Vec<Keys> {
        servers.iter().filter_map(|name| on_server(ssh, home, name, site, now).ok()?.keys).collect()
    }

    /// The site was taken away from the servers with the fingerprints `from`, which held `lists` ([`lists_on`]). Every key of a list that names no other server is over.
    /// Is the site nowhere else, this computer forgets the list and remembers its keys as over. Else the servers that still have it get a list without the ones that do not; the lines say which did not take it, and the
    /// end says whether all did.
    ///
    /// # Errors
    ///
    /// An IO failure (74), a note that cannot be read (78): then it stays. The failures of [`change`].
    #[allow(clippy::too_many_arguments)]
    pub fn gone(ssh: &dyn SshTransport, home: &Home, from: &[String], lists: &[Keys], site: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<End, Failure> {
        let over = lists.iter().filter(|keys| keys.servers.iter().all(|server| from.contains(&server.id)));
        remember_ended(home, &over.flat_map(|keys| all_of(site, keys)).collect::<Vec<_>>())?;
        let Some(keys) = remembered(home, site, now)? else { return Ok(End::Done) };
        if keys.servers.iter().all(|server| from.contains(&server.id)) {
            return forget(home, site, now).map(|()| End::Done);
        }
        let mut left: Vec<String> = home.names().into_iter().filter(|name| id_of(home, name).is_ok_and(|id| keys.names(&id) && !from.contains(&id))).collect();
        left.sort();
        if left.is_empty() {
            // Only servers that this computer does not know: its keys go on there.
            return Ok(End::Done);
        }
        let report = change(ssh, home, &left, site, &Change::Servers, now, rng, err)?;
        for (name, answer) in report.answers.rows() {
            if let Some(trouble) = answer.trouble() {
                // drop: a reader that went away ends no command that is under way, and the status says it too
                let _ = writeln!(err, "azproxy: {name} still counts the server that is gone, until it hears from another one: {trouble}");
            }
        }
        Ok(report.answers.end())
    }

    /// The keys of a list, and the ones that it names as stopped.
    fn all_of(site: &str, keys: &Keys) -> Vec<Ended> {
        let stopped = keys.stopped.iter().map(|id| Ended { id: *id, site: site.to_string(), name: String::new() });
        keys.keys.iter().map(|key| end_of(site, key)).chain(stopped).collect()
    }

    fn forget(home: &Home, site: &str, now: u64) -> Result<(), Failure> {
        let _alone = alone(home, site)?;
        let Some(keys) = remembered(home, site, now)? else { return Ok(()) };
        remember_ended(home, &all_of(site, &keys))?;
        let path = note_file(home, site);
        std::fs::remove_file(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))
    }

    fn alone(home: &Home, site: &str) -> Result<std::fs::File, Failure> {
        perm::make_private_dir(&home.dir().join("deploy-keys"))?;
        azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&note_file(home, site))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))
    }

    /// The list that this computer signed last. One that cannot be read is an error: it may be the one that knows of a stop.
    fn remembered(home: &Home, site: &str, now: u64) -> Result<Option<Keys>, Failure> {
        let path = note_file(home, site);
        if is_missing(&path) {
            return Ok(None);
        }
        let text = String::from_utf8(perm::read_capped(&path, list::MAX_BYTES as u64)?).map_err(|_| Failure::config("deploy-note", format!("{} is no text", path.display())))?;
        match list::open(&home.control_keys(false)?.keys.verify_keys(), &text, now) {
            Ok(keys) => Ok(Some(keys).filter(|keys| keys.site == site)),
            // Signed with the control key of before: the servers do not count it either.
            Err(refusal) if refusal.code == "deploy-signature" => Ok(None),
            Err(refusal) => Err(refused(refusal)),
        }
    }

    fn on_server(ssh: &dyn SshTransport, home: &Home, name: &str, site: &str, now: u64) -> Result<Holding, Failure> {
        let answer = run_command(ssh, home, name, "deploy-key", site, "raw")?.stdout;
        let odd = || Failure::new(exit::FAILED, "deploy-raw", format!("{name} did not say which deploy keys it holds"));
        let (word, stopped, text, state) = parse_raw(&answer).ok_or_else(odd)?;
        let keys = match word {
            "no-site" => return Ok(Holding { stopped, site: false, keys: None, state }),
            // A list that this server cannot read any more opens nothing there, and the next one takes its place.
            "none" | "damaged" => None,
            "held" => Some(list::open(&home.control_keys(false)?.keys.verify_keys(), text, now).map_err(refused)?).filter(|keys| keys.site == site),
            _ => return Err(odd()),
        };
        Ok(Holding { stopped, site: true, keys, state })
    }

    /// The servers of this computer that a list names and that are not among `asked`: the site is there too, whatever network was named.
    fn others(home: &Home, held: Option<&Keys>, asked: &[String]) -> Vec<String> {
        let Some(held) = held else { return Vec::new() };
        let mut names: Vec<String> = home.names().into_iter().filter(|name| !asked.contains(name)).filter(|name| id_of(home, name).is_ok_and(|id| held.names(&id))).collect();
        names.sort();
        names
    }

    /// Reads the keys of `site` on each of `servers`, and on the servers that the list of one of them names besides.
    ///
    /// # Errors
    ///
    /// A usage failure for a name that is no host; the failure of the last server when none of them answered.
    pub fn read(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str, now: u64) -> Result<Read, Failure> {
        if !crate::store::valid_site_name(site) {
            return Err(Failure::usage(format!("{site:?} is not a host name")));
        }
        // The note of this computer has the name of the site alone. The keys that it names for one network open nothing in another one.
        let ids: Vec<String> = servers.iter().filter_map(|name| id_of(home, name).ok()).collect();
        let asked_in: Vec<Option<crate::serverlist::Origin>> = for_servers(home, &ids, &[])?.into_iter().map(|server| server.network).collect();
        let mut ours = remembered(home, site, now)?.filter(|keys| keys.servers.iter().any(|server| asked_in.contains(&server.network)));
        let mut stopped: Vec<[u8; 32]> = ended(home)?.into_iter().filter(|one| one.site == site).map(|one| one.id).collect();
        let mut asked: Vec<(String, Result<Holding, Failure>)> = servers.iter().map(|name| (name.clone(), on_server(ssh, home, name, site, now))).collect();
        let lists = |asked: &[(String, Result<Holding, Failure>)], ours: &Option<Keys>| -> Vec<Keys> { asked.iter().filter_map(|(_, holding)| holding.as_ref().ok()?.keys.clone()).chain(ours.clone()).collect() };
        // Each answer may bring a newer list, and that one another server.
        loop {
            let names: Vec<String> = asked.iter().map(|(name, _)| name.clone()).collect();
            let more = others(home, base(site, &lists(&asked, &ours), &[]).as_ref(), &names);
            if more.is_empty() {
                break;
            }
            for name in more {
                let holding = on_server(ssh, home, &name, site, now);
                asked.push((name, holding));
            }
        }
        // The site is there and none of the servers has a list: it was made again. What this computer remembers of the site of before is over.
        let holdings = || asked.iter().filter_map(|(_, holding)| holding.as_ref().ok()).filter(|holding| holding.site);
        if holdings().next().is_some() && holdings().all(|holding| holding.keys.is_none()) {
            if let Some(before) = ours.take() {
                stopped.extend(before.keys.iter().map(|key| key.id).chain(before.stopped));
            }
        }
        if asked.iter().all(|(_, holding)| holding.is_err()) {
            if let Some((_, Err(failure))) = asked.pop() {
                return Err(failure);
            }
        }
        stopped.extend(asked.iter().filter_map(|(_, holding)| holding.as_ref().ok()).flat_map(|holding| holding.stopped.iter().copied()));
        let lists = lists(&asked, &ours);
        let held = base(site, &lists, &stopped);
        let newest = lists.iter().fold(None, |best: Option<&Keys>, keys| if best.is_none_or(|best| keys.replaces(best)) { Some(keys) } else { best });
        let over = newest
            .iter()
            .flat_map(|newest| &newest.keys)
            .filter(|key| held.as_ref().is_none_or(|held| held.key(&key.id).is_none()))
            .map(|key| {
                let who: Vec<&str> = asked.iter().filter(|(_, holding)| holding.as_ref().is_ok_and(|holding| holding.stopped.contains(&key.id))).map(|(name, _)| name.as_str()).collect();
                (key.name.clone(), if who.is_empty() { "this computer".to_string() } else { who.join(", ") })
            })
            .collect();
        // Not "all that this computer knows": one that was not asked would drop out without a word.
        let known: Vec<String> = asked.iter().filter_map(|(name, _)| id_of(home, name).ok()).collect();
        // Nor one that the owner took out of this computer: no list waits for it, and the next one does not name it.
        let gone = crate::visitor::known::removed(home)?;
        let (removed, unknown) = held.iter().flat_map(|held| &held.servers).map(|server| &server.id).filter(|id| !known.contains(id)).cloned().partition(|id| gone.contains(id));
        let names: Vec<String> = asked.iter().map(|(name, _)| name.clone()).collect();
        let mut said = asked.into_iter().map(|(_, holding)| outcome::of(holding));
        let servers = Answers::ask(&names, |_| said.next().unwrap_or_else(|| Answer::NotAsked(Reason::new(Cause::NotForIt, "it was not asked"))));
        Ok(Read { held, servers, over, unknown, removed })
    }

    /// What a change signs.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Signs {
        Asked,
        /// The list as it is, once more: the key is off it already, and a server still has a list with it.
        ListAgain,
    }

    /// How the key `word` is stopped. The owner says it again when a server did not hear of it the first time: then the key is on no newest list any
    /// more, and still opens that server. `before` are the keys that this computer ended.
    ///
    /// # Errors
    ///
    /// `deploy-unsure` (75) when nobody who answered has the key and a server is silent.
    fn stop_of(read: &Read, word: &str, site: &str, before: &[Ended]) -> Result<Signs, Failure> {
        // A key that is over and still on a list is signed off by any change.
        if read.over.iter().any(|(name, _)| name == word) {
            return Ok(Signs::ListAgain);
        }
        let has = |keys: &Option<Keys>| keys.as_ref().is_some_and(|keys| !keys.named(word).is_empty());
        if has(&read.held) {
            return Ok(Signs::Asked);
        }
        let split = read.servers.split();
        if split.done.iter().any(|(_, holding)| has(&holding.keys)) {
            return Ok(Signs::ListAgain);
        }
        // Stopped before: every server gets the list again, and the rows say who has it.
        if before.iter().any(|one| one.site == site && (one.name == word || (word.len() >= 8 && hex(&one.id).starts_with(word)))) {
            return Ok(Signs::ListAgain);
        }
        let silent: Vec<&str> = split.others.iter().copied().chain(read.unknown.iter().map(|id| id.get(..12).unwrap_or(id))).collect();
        if silent.is_empty() {
            return Ok(Signs::Asked);
        }
        Err(Failure::new(exit::TRY_LATER, "deploy-unsure", format!("no server that answered has a deploy key {word:?} of {site}, and this is not known of {}: a key that was stopped works there until the server hears of it. Run the command again when it answers", silent.join(", "))))
    }

    /// Changes the keys of `site` on `servers`: the members of a network, or the one server that has it. The ones that say that they do not have
    /// the site are passed by; one that does not answer is on the list and is named in the report.
    ///
    /// # Errors
    ///
    /// The failures of [`read`] and of [`next`]; `deploy-no-site` when no server that answered has the site; `deploy-not-given`.
    #[allow(clippy::too_many_arguments)]
    pub fn change(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str, change: &Change, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Report, Failure> {
        let _alone = alone(home, site)?;
        let read = read(ssh, home, servers, site, now)?;
        if !read.servers.split().done.iter().any(|(_, holding)| holding.site) {
            return Err(Failure::new(exit::REFUSED, "deploy-no-site", format!("no server that answered has the site {site}: put its first version there (azproxy deploy FOLDER)")));
        }
        // One that did not say may have the site, and with it an old list.
        let gets = |holding: &Answer<Holding>| match holding {
            Answer::Done(holding) | Answer::Partly { did: holding, .. } => holding.site,
            Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => true,
        };
        let names: Vec<String> = read.servers.rows().iter().filter(|(_, holding)| gets(holding)).map(|(name, _)| name.clone()).collect();
        let mut ids = names.iter().map(|name| id_of(home, name)).collect::<Result<Vec<_>, _>>()?;
        // A server that another computer of the owner put there: it stays on the list, and takes the new one from the others.
        ids.extend(read.unknown.iter().take(list::MAX_SERVERS.saturating_sub(ids.len())).cloned());
        for (name, who) in &read.over {
            let _ = writeln!(err, "azproxy: the deploy key {name} is off the list now: it was stopped, says {who}");
        }
        for id in &read.removed {
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: the server {} was taken out of this computer and gets no list any more. If it still runs, the deploy keys of before work there: stop azproxy on it", id.get(..12).unwrap_or(id));
        }
        let signs = match change {
            Change::Stop(word) => stop_of(&read, word, site, &ended(home)?)?,
            Change::Add { .. } | Change::Rotate { .. } | Change::Yes(_) | Change::Servers => Signs::Asked,
        };
        let next_change = match signs {
            Signs::Asked => change,
            Signs::ListAgain => &Change::Servers,
        };
        let servers = for_servers(home, &ids, read.held.as_ref().map(|held| held.servers.as_slice()).unwrap_or_default())?;
        let mut keys = next(site, &servers, read.held.as_ref(), next_change, now)?;
        // The last look before the signature: whatever the servers and the notes said, a key that was ended here is on no list any more.
        let over = ended(home)?;
        keys.keys.retain(|key| !over.iter().any(|one| one.id == key.id));
        let text = list::sign(&keys, &home.control_keys(false)?.keys, now, rng).map_err(refused)?;
        // Before it goes out: a stop that reaches no server is still what the next change starts from.
        let path = note_file(home, site);
        let before = std::fs::read(&path).ok();
        perm::write_file(&path, text.as_bytes(), 0o600, true)?;
        if let (Change::Stop(word), Signs::Asked, Some(held)) = (change, signs, &read.held) {
            remember_ended(home, &[end_of(site, held.find(word).map_err(refused)?)])?;
        }
        let given = match outcome::somebody(Answers::ask(&names, |name| hand_one(ssh, home, name, &text, rng, err)), "deploy-not-given", "the deploy keys") {
            Ok(given) => given,
            Err(failure) => {
                // A new key that no server can have is not remembered: its other half is thrown away. The one that it was to replace goes on.
                if matches!(change, Change::Add { .. } | Change::Rotate { .. }) {
                    match before {
                        Some(before) => perm::write_file(&path, &before, 0o600, true)?,
                        None => std::fs::remove_file(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?,
                    }
                }
                return Err(failure);
            }
        };
        // Only now: when no server has the new key, the one that it was to replace goes on.
        if let (Change::Rotate { word, .. }, Some(held)) = (change, &read.held) {
            remember_ended(home, &[end_of(site, held.find(word).map_err(refused)?)])?;
        }
        // The rows of the servers that were told, and after them one for each that this computer cannot tell.
        let mut told = given.rows().iter().map(|(_, answer)| answer.clone());
        let labels: Vec<&str> = names.iter().map(String::as_str).chain(read.unknown.iter().map(|id| id.get(..12).unwrap_or(id))).collect();
        let answers = Answers::ask(&labels, |_| told.next().unwrap_or_else(|| Answer::NotKnown(Reason::new(Cause::Stranger, "the list names this server and this computer does not know it: it takes the new list from the others"))));
        Ok(Report { keys, answers })
    }

    /// Tells the servers of the site that `new` has it too, so that they share the keys and their versions. The servers `from` are asked, and every
    /// one that the list names stays on it.
    ///
    /// # Errors
    ///
    /// As [`change`]; `deploy-unsure` when those who answered know of no keys and one did not say.
    #[allow(clippy::too_many_arguments)]
    pub fn give(ssh: &dyn SshTransport, home: &Home, from: &[String], new: &str, site: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Given, Failure> {
        let read = match read(ssh, home, from, site, now) {
            Ok(read) => read,
            // A server whose program does not know deploy keys has none.
            Err(failure) if failure.code == "command-old" => return Ok(Given::NoKeys),
            Err(failure) => return Err(failure),
        };
        if read.held.is_none_or(|held| held.keys.is_empty()) {
            let silent = read.servers.rows().iter().find_map(|(name, holding)| Some(format!("{name}: {}", holding.trouble()?)));
            return silent.map_or(Ok(Given::NoKeys), |why| Err(Failure::new(exit::TRY_LATER, "deploy-unsure", format!("it is not known whether {site} has deploy keys: {why}"))));
        }
        let mut servers = from.to_vec();
        servers.push(new.to_string());
        change(ssh, home, &servers, site, &Change::Servers, now, rng, err).map(|report| Given::Told(report.answers))
    }
}

#[cfg(all(test, unix))]
#[path = "owner_test.rs"]
mod tests;
