//! A new account at the certificate authority in the place of the old one, on the computer of the owner.
//!
//! Every server of a network has the key of its account. A server that goes out of the network still knows it, and with it could order certificates for the
//! websites of the network for as long as the authority remembers that the account has proven them (30 days at Let's Encrypt). So each time a server leaves a
//! network, by a removal or by a move to another one, the network gets a new key at that moment: it goes to the servers that stay, and the old account ends at the
//! authority. The sites notice nothing: the account keeps its name ([`AccountName`]), and the servers put the new key in the place of the old one. No server outside
//! of a network knows a good key of it, so nobody has to remember who was in it once.
//!
//! None of these steps can stop a removal. A server may be off and the authority may not answer, so what is open is written down first, in the folder `acme`:
//!
//! - `ended/ACCOUNT.THUMBPRINT.key`: an old key whose account is not ended yet. Then it becomes the empty file `ended/ACCOUNT.THUMBPRINT.done`. As long as it is
//!   there, `ended/ACCOUNT.THUMBPRINT.who` names the servers that went out and know it.
//! - `waits/ACCOUNT`: the servers that do not have the new key, one in each line.
//! - `leaves/SCOPE`: the servers that are being taken out, written before the first step of the removal. A removal that is cut off is made up for by this file.
//! - `ACCOUNT.directory`: the address of the authority.
//!
//! A note that cannot be read stops the change of its own account and no other one. `azproxy acme new-account` writes it anew.
//!
//! Each later command about the network tries the rest again ([`finish`]), and `azproxy status` names it. The old account is ended first and waits for nobody: a
//! server that still has the old key renews nothing until it gets the new one, and its certificates are good for weeks.

use std::{collections::BTreeSet, fs, io::Write, path::PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};
use azul_crypto::{compat::Es256Key, rng::Rng};
use zeroize::Zeroizing;

use crate::{
    acme::{self, AccountName, Client, Ended, Settings},
    acme_owner::Connect,
    home::Home,
};

/// The most bytes of a file with an address or with names of servers.
const TEXT_MAX: u64 = 64 * 1024;

fn ended_dir(home: &Home) -> PathBuf {
    acme::acme_dir(home).join("ended")
}

fn waits_file(home: &Home, account: &AccountName) -> PathBuf {
    acme::acme_dir(home).join("waits").join(account.as_str())
}

fn leaves_file(home: &Home, scope: &str) -> PathBuf {
    acme::acme_dir(home).join("leaves").join(scope)
}

fn key_file(home: &Home, account: &AccountName) -> PathBuf {
    acme::acme_dir(home).join(format!("{}.key", account.as_str()))
}

/// The names of the files in `folder` that end with `ending`, without it. A folder that is not there has none.
fn stems(folder: &PathBuf, ending: &str) -> Result<BTreeSet<String>, Failure> {
    let read = match fs::read_dir(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        read => read.and_then(Iterator::collect::<std::io::Result<Vec<_>>>).map_err(|error| Failure::io(&folder.display().to_string(), &error))?,
    };
    Ok(read.iter().filter_map(|entry| entry.file_name().to_str()?.strip_suffix(ending).map(str::to_string)).collect())
}

fn remove(path: &PathBuf) -> Result<(), Failure> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// The accounts that this computer has a key of.
fn accounts(home: &Home) -> Result<Vec<AccountName>, Failure> {
    Ok(stems(&acme::acme_dir(home), ".key")?.iter().filter_map(|stem| AccountName::parse(stem).ok()).collect())
}

/// The accounts of `scope` ([`acme::Holder::scope`]) that this computer has a key of.
///
/// # Errors
///
/// An IO failure (74).
pub fn accounts_of(home: &Home, scope: &str) -> Result<Vec<AccountName>, Failure> {
    let is_of = |account: &AccountName| match acme::directory_of_account(home, account) {
        Some(directory) => AccountName::of(scope, &directory).is_ok_and(|name| name == *account),
        // The id of a network is not the beginning of a longer one, as the name of a proxy may be.
        None => scope.len() == 32 && account.as_str().strip_prefix("account-").is_some_and(|rest| rest.starts_with(&format!("{scope}-"))),
    };
    Ok(accounts(home)?.into_iter().filter(is_of).collect())
}

/// The names of servers in a note, one in each line. `None` when it was cut off or is no such note.
fn names_in(text: &str) -> Option<Vec<String>> {
    let names: Vec<String> = text.strip_suffix('\n')?.lines().map(str::to_string).collect();
    (!names.is_empty() && names.iter().all(|name| crate::home::valid_name(name))).then_some(names)
}

fn torn(file: &std::path::Path) -> Failure {
    Failure::config("acme-note", format!("{} belongs to a change of an ACME account and cannot be read", file.display()))
}

/// A removal whose accounts are not changed yet ([`will_leave`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaving {
    /// [`acme::Holder::scope`].
    pub scope: String,
    /// The name of the network, `None` for the account of one proxy alone.
    pub network: Option<String>,
    pub servers: Vec<String>,
}

/// Notes that `server` is being taken out, before anything of it is done: it knows the accounts of `scope`. The note goes with [`begin`], or when the server
/// stays ([`stays`]).
///
/// # Errors
///
/// An IO failure (74).
pub fn will_leave(home: &Home, scope: &str, network: Option<&str>, server: &str) -> Result<(), Failure> {
    // A note that cannot be read is written anew, so that it keeps no server in. Nothing is lost by it: the new key goes to the servers that are in the network then.
    let mut servers = leaving_of(home, scope).ok().flatten().map(|leaving| leaving.servers).unwrap_or_default();
    if !servers.iter().any(|name| name == server) {
        servers.push(server.to_string());
    }
    write_leaving(home, &Leaving { scope: scope.to_string(), network: network.map(str::to_string), servers })
}

fn write_leaving(home: &Home, leaving: &Leaving) -> Result<(), Failure> {
    let file = leaves_file(home, &leaving.scope);
    if leaving.servers.is_empty() {
        return remove(&file);
    }
    for folder in [acme::acme_dir(home), acme::acme_dir(home).join("leaves")] {
        perm::make_private_dir(&folder)?;
    }
    let whose = leaving.network.as_ref().map_or_else(|| "alone".to_string(), |network| format!("network {network}"));
    perm::write_file(&file, format!("{whose}\n{}\n", leaving.servers.join("\n")).as_bytes(), 0o600, true)
}

/// The removal whose accounts of `scope` are not changed yet.
///
/// # Errors
///
/// (78, `acme-note`) for a note that cannot be read.
pub fn leaving_of(home: &Home, scope: &str) -> Result<Option<Leaving>, Failure> {
    let file = leaves_file(home, scope);
    if !file.exists() {
        return Ok(None);
    }
    let bytes = perm::read_capped(&file, TEXT_MAX).map_err(|_| torn(&file))?;
    let text = String::from_utf8_lossy(&bytes);
    let read = || {
        let (first, names) = text.split_once('\n')?;
        let network = match first.strip_prefix("network ") {
            Some(name) => Some(name.to_string()).filter(|name| crate::home::valid_name(name)).map(Some)?,
            None => (first == "alone").then_some(None)?,
        };
        Some(Leaving { scope: scope.to_string(), network, servers: names_in(names)? })
    };
    read().map(Some).ok_or_else(|| torn(&file))
}

/// The removals whose accounts are not changed yet, each by its scope, and why one cannot be read.
///
/// # Errors
///
/// An IO failure (74) for the folder of the notes.
pub fn leaving(home: &Home) -> Result<Vec<(String, Result<Leaving, Failure>)>, Failure> {
    // A file that begins with a dot is one that was not written to its end.
    let scopes = stems(&acme::acme_dir(home).join("leaves"), "")?.into_iter().filter(|scope| !scope.starts_with('.'));
    Ok(scopes.filter_map(|scope| leaving_of(home, &scope).transpose().map(|leaving| (scope, leaving))).collect())
}

/// The owner put `server` into the network with the id `network`: a removal from it, or from this computer, that was begun does not count any more. One from another
/// network does.
///
/// # Errors
///
/// An IO failure (74).
pub fn stays(home: &Home, server: &str, network: Option<&str>) -> Result<(), Failure> {
    let own = acme::Holder::proxy(server).scope;
    for scope in network.into_iter().chain([own.as_str()]) {
        // drop: a note that cannot be read is named by the commands that need it
        if let Ok(Some(mut leaving)) = leaving_of(home, scope) {
            leaving.servers.retain(|name| name != server);
            write_leaving(home, &leaving)?;
        }
    }
    Ok(())
}

/// This computer lets go of the network with the id `scope`, whose servers go on: what is open about its accounts is forgotten, and nothing is asked of the authority.
/// The key of now stays.
///
/// # Errors
///
/// An IO failure (74).
pub fn drop_notes(home: &Home, scope: &str) -> Result<(), Failure> {
    let is_of = |name: &str| name.strip_prefix("account-").and_then(|rest| rest.strip_prefix(scope)).is_some_and(|rest| rest.starts_with('-'));
    for ending in [".key", ".who"] {
        for stem in stems(&ended_dir(home), ending)?.iter().filter(|stem| is_of(stem)) {
            remove(&ended_dir(home).join(format!("{stem}{ending}")))?;
        }
    }
    let waits = acme::acme_dir(home).join("waits");
    for name in stems(&waits, "")?.iter().filter(|name| is_of(name)) {
        remove(&waits.join(name))?;
    }
    remove(&leaves_file(home, scope))
}

/// An old key whose account the authority has not ended yet.
struct OldKey {
    thumbprint: String,
    file: PathBuf,
    /// The servers that went out and know it. None when the owner asked for a new account by himself, and when nobody can read the note.
    who: Vec<String>,
}

/// What is open about one account.
pub struct Rest {
    pub account: AccountName,
    old: Vec<OldKey>,
    /// The servers that do not have the new key.
    pub waits: Vec<String>,
    /// The note of these servers cannot be read, and why. The change does not go on then.
    pub torn: Option<String>,
}

impl Rest {
    fn is_empty(&self) -> bool {
        self.old.is_empty() && self.waits.is_empty() && self.torn.is_none()
    }

    /// One sentence about it. `whose` is the network or the proxy of the account.
    #[must_use]
    pub fn line(&self, whose: &str) -> String {
        let mut parts = Vec::new();
        if !self.old.is_empty() {
            let mut who: Vec<&str> = self.old.iter().flat_map(|old| &old.who).map(String::as_str).collect();
            who.sort_unstable();
            who.dedup();
            let who = if who.is_empty() { "whoever has its key".to_string() } else { who.join(", ") };
            parts.push(format!("the old account is not ended at the certificate authority, so {who} can still use its key"));
        }
        if !self.waits.is_empty() {
            parts.push(format!("{} {} the key of the new account, and {} no certificate until then", self.waits.join(", "), if self.waits.len() == 1 { "does not have" } else { "do not have" }, if self.waits.len() == 1 { "renews" } else { "renew" }));
        }
        if let Some(why) = &self.torn {
            parts.push(format!("its change does not go on: {why}. Next: azproxy acme new-account"));
        }
        format!("ACME account of {whose}: {}", parts.join("; "))
    }
}

/// The open rest of every change that was begun.
///
/// # Errors
///
/// An IO failure (74).
pub fn open(home: &Home) -> Result<Vec<Rest>, Failure> {
    let old = stems(&ended_dir(home), ".key")?;
    let mut names: BTreeSet<String> = old.iter().filter_map(|stem| stem.rsplit_once('.').map(|(name, _)| name.to_string())).collect();
    names.extend(stems(&acme::acme_dir(home).join("waits"), "")?);
    let mut rests = Vec::new();
    for account in names.iter().filter_map(|name| AccountName::parse(name).ok()) {
        let old = old.iter().filter_map(|stem| {
            let (name, thumbprint) = stem.rsplit_once('.')?;
            (name == account.as_str()).then(|| OldKey { thumbprint: thumbprint.to_string(), file: ended_dir(home).join(format!("{stem}.key")), who: who_knows(home, stem) })
        });
        let (waits, torn) = waits(home, &account).map_or_else(|failure| (Vec::new(), Some(failure.message)), |waits| (waits, None));
        rests.push(Rest { old: old.collect(), waits, torn, account });
    }
    rests.retain(|rest| !rest.is_empty());
    Ok(rests)
}

fn waits(home: &Home, account: &AccountName) -> Result<Vec<String>, Failure> {
    let file = waits_file(home, account);
    if !file.exists() {
        return Ok(Vec::new());
    }
    perm::read_capped(&file, TEXT_MAX).ok().and_then(|bytes| names_in(&String::from_utf8_lossy(&bytes))).ok_or_else(|| torn(&file))
}

fn who_file(home: &Home, stem: &str) -> PathBuf {
    ended_dir(home).join(format!("{stem}.who"))
}

fn who_knows(home: &Home, stem: &str) -> Vec<String> {
    // drop: without the note the sentence names nobody, and the account is ended all the same
    perm::read_capped(&who_file(home, stem), TEXT_MAX).ok().and_then(|bytes| names_in(&String::from_utf8_lossy(&bytes))).unwrap_or_default()
}

fn write_waits(home: &Home, account: &AccountName, servers: &[String]) -> Result<(), Failure> {
    let file = waits_file(home, account);
    if servers.is_empty() {
        return remove(&file);
    }
    perm::make_private_dir(&acme::acme_dir(home).join("waits"))?;
    perm::write_file(&file, format!("{}\n", servers.join("\n")).as_bytes(), 0o600, true)
}

/// Keeps `key` as one whose account is to be ended. Called before another key takes its place, so no key gets lost while its account is good.
///
/// # Errors
///
/// An IO failure (74).
pub(crate) fn keep_old(home: &Home, account: &AccountName, key: &Es256Key) -> Result<(), Failure> {
    perm::make_private_dir(&ended_dir(home))?;
    let stem = format!("{}.{}", account.as_str(), acme::thumbprint(key));
    perm::write_file(&ended_dir(home).join(format!("{stem}.key")), acme::key_pem(key).as_bytes(), 0o600, true)
}

/// An account that got a new key ([`begin`]).
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub account: AccountName,
    pub old: OldAccount,
}

/// What becomes of the account of the old key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OldAccount {
    /// [`finish`] ends it.
    IsEnded,
    /// Its key file is damaged, and why. Without the key nobody can end the account.
    Lost(String),
}

/// Makes a new key for every account of `scope`; `staying` are the servers that get it. Without one the key goes, and the next certificate makes a new one. The
/// accounts; none when this computer has no key of the scope. A note of `scope` that cannot be read is written anew.
///
/// # Errors
///
/// An IO failure (74).
pub fn begin(home: &Home, scope: &str, staying: &[String], rng: &mut dyn Rng) -> Result<Vec<Changed>, Failure> {
    let found = accounts_of(home, scope)?;
    let gone = leaving_of(home, scope).ok().flatten().map(|leaving| leaving.servers).unwrap_or_default();
    let mut changed = Vec::new();
    if !found.is_empty() {
        let _lock = home.lock()?;
        for account in found {
            let key = readable(read_key(home, &account))?;
            // First who needs a key. When the power goes after it, these servers get the key that they have, and the note of the removal begins again.
            write_waits(home, &account, staying)?;
            let old = match key {
                Ok(key) => {
                    keep_old(home, &account, &key)?;
                    if !gone.is_empty() {
                        let who = who_file(home, &format!("{}.{}", account.as_str(), acme::thumbprint(&key)));
                        perm::write_file(&who, format!("{}\n", gone.join("\n")).as_bytes(), 0o600, true)?;
                    }
                    OldAccount::IsEnded
                }
                Err(why) => OldAccount::Lost(why),
            };
            renew(home, &account, rng)?;
            changed.push(Changed { account, old });
        }
    }
    remove(&leaves_file(home, scope))?;
    Ok(changed)
}

/// Tells a damaged key file (the reason) from a disk that does not answer: only the first one is replaced.
fn readable(read: Result<Es256Key, Failure>) -> Result<Result<Es256Key, String>, Failure> {
    match read {
        Ok(key) => Ok(Ok(key)),
        Err(failure) if failure.exit == azdrive_cli::tools::exit::IO => Err(failure),
        Err(failure) => Ok(Err(failure.message)),
    }
}

fn read_key(home: &Home, account: &AccountName) -> Result<Es256Key, Failure> {
    acme::read_key(&key_file(home, account), &format!("the key of the {}", account.as_str()))
}

/// Puts a new key in the place of an old one, or takes the old one away when nobody waits for a key.
fn renew(home: &Home, account: &AccountName, rng: &mut dyn Rng) -> Result<(), Failure> {
    let file = key_file(home, account);
    if waits(home, account)?.is_empty() {
        return remove(&file);
    }
    perm::write_file(&file, acme::key_pem(&acme::new_key(rng)?).as_bytes(), 0o600, true)
}

/// Which key a server had until now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Had {
    /// It has no such account, and got no key: it orders no certificate with it.
    None,
    /// The one with this thumbprint.
    Key(String),
    /// Its file could not be read.
    Unread,
}

impl Had {
    #[must_use]
    pub fn word(&self) -> &str {
        match self {
            Had::None => "none",
            Had::Key(thumbprint) => thumbprint,
            Had::Unread => "unread",
        }
    }

    #[must_use]
    pub fn of_word(word: &str) -> Option<Had> {
        match word {
            "none" => Some(Had::None),
            "unread" => Some(Had::Unread),
            // SHA-256 in base64url.
            _ => (word.len() == 43 && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))).then(|| Had::Key(word.to_string())),
        }
    }
}

/// Whose an account is, as the computer of the owner knows it now.
pub struct Whose {
    /// For a person: `the network main`.
    pub name: String,
    /// The servers that may have its key, or why nobody knows them. Then the ones that wait go on waiting.
    pub servers: Result<Vec<String>, String>,
}

/// The ways out of this computer.
pub struct Ways<'a> {
    pub connect: Connect<'a>,
    pub sleep: &'a dyn Fn(u64),
    /// Puts the key (PEM) on a server.
    #[allow(clippy::type_complexity)]
    pub give: &'a dyn Fn(&str, &AccountName, &str) -> Result<Had, Failure>,
    pub whose: &'a dyn Fn(&AccountName) -> Whose,
}

/// Whether something is still open after a try.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    Nothing,
    /// It is written down, and each later command tries it again.
    Something,
}

/// Does what is open: ends the old accounts, and gives the new keys to the servers that wait. What does not work is a line on `err` and stays open.
///
/// # Errors
///
/// An IO failure (74) on this computer; the output cannot be written.
pub fn finish(home: &Home, ways: &Ways<'_>, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Left, Failure> {
    let mut left = Left::Nothing;
    for rest in open(home)? {
        let whose = (ways.whose)(&rest.account);
        if rest.torn.is_some() {
            left = Left::Something;
            say(err, &format!("azproxy: {}\n", rest.line(&whose.name)))?;
            continue;
        }
        let own: Vec<String> = known(home, &rest)?;
        go_on(home, &rest, rng)?;
        for old in &rest.old {
            match end(home, &rest.account, old, ways) {
                Ok(Ended::Now | Ended::Before) => say(out, &format!("The old ACME account of {} is ended: its key is good for nothing\n", whose.name))?,
                Ok(Ended::NeverThere) => say(err, &format!("azproxy: the certificate authority has no account with the old key of {} ({}), so nothing was ended. Either no certificate was ordered with it yet, or a server that had it gave the account another key. In that case only the authority can end the account: look in the public logs for certificates of your websites that you did not order\n", whose.name, old.thumbprint))?,
                Err(failure) => {
                    left = Left::Something;
                    say(err, &format!("azproxy: the old ACME account of {} is not ended yet: {}\n", whose.name, failure.message))?;
                }
            }
        }
        let waits = give(home, &rest, &whose, &own, ways, out, err)?;
        if !waits.is_empty() {
            left = Left::Something;
        }
        write_waits(home, &rest.account, &waits)?;
    }
    if left == Left::Something {
        say(err, "azproxy: what is open is written down, and tried again by each later command about the network. To try it now: azproxy acme go-on\n")?;
    }
    Ok(left)
}

fn say(to: &mut dyn Write, text: &str) -> Result<(), Failure> {
    to.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))
}

/// The thumbprints of the keys that this computer made for the account.
fn known(home: &Home, rest: &Rest) -> Result<Vec<String>, Failure> {
    let done = stems(&ended_dir(home), ".done")?;
    let mut known: Vec<String> = done.iter().filter_map(|stem| stem.rsplit_once('.')).filter(|(name, _)| *name == rest.account.as_str()).map(|(_, thumbprint)| thumbprint.to_string()).collect();
    known.extend(rest.old.iter().map(|old| old.thumbprint.clone()));
    // A server may have the key of now already: the answer of the last try was lost. A damaged file is replaced by `go_on`.
    known.extend(read_key(home, &rest.account).ok().map(|key| acme::thumbprint(&key)));
    Ok(known)
}

/// The step of [`begin`] that a power cut may have left out: a key that is to be ended is still the one of now.
fn go_on(home: &Home, rest: &Rest, rng: &mut dyn Rng) -> Result<(), Failure> {
    if !key_file(home, &rest.account).exists() {
        return Ok(());
    }
    let _lock = home.lock()?;
    let is_old = match readable(read_key(home, &rest.account))? {
        Ok(key) => rest.old.iter().any(|old| old.thumbprint == acme::thumbprint(&key)),
        // The change was cut off before the damaged key was replaced.
        Err(_) => true,
    };
    if is_old { renew(home, &rest.account, rng) } else { Ok(()) }
}

/// Ends the account of an old key at its authority, and forgets the key.
fn end(home: &Home, account: &AccountName, old: &OldKey, ways: &Ways<'_>) -> Result<Ended, Failure> {
    let directory = acme::directory_of_account(home, account).ok_or_else(|| Failure::config("acme-directory", format!("nobody noted the address of the authority. Write it into {}", acme::directory_file(home, account).display())))?;
    let key = acme::read_key(&old.file, "an old account key")?;
    let transport = (ways.connect)(&directory).map_err(|why| crate::acme_owner::no_transport(&why))?;
    let settings = Settings { directory, email: None, agree_terms: false, dns_wait: 0 };
    let how = Client::new(&*transport, &key, settings, ways.sleep)?.deactivate()?;
    // The mark first, then the key: the thumbprint says later whose key a server still has.
    perm::write_file(&old.file.with_extension("done"), b"", 0o600, true)?;
    remove(&old.file)?;
    remove(&old.file.with_extension("who"))?;
    Ok(how)
}

/// Gives the key of now to the servers that wait for it, and then to all others that may have one. The ones that wait after it.
///
/// The others are asked too because they may have got the old key again. Example: `eu2` was off at the change. `eu4` came into the network later, and got the
/// certificate of a site with the account key from `eu2`.
fn give(home: &Home, rest: &Rest, whose: &Whose, own: &[String], ways: &Ways<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<Vec<String>, Failure> {
    let all = match &whose.servers {
        Ok(all) => all,
        Err(why) => {
            if !rest.waits.is_empty() {
                say(err, &format!("azproxy: which servers get the new ACME account of {} is not known: {why}\n", whose.name))?;
            }
            return Ok(rest.waits.clone());
        }
    };
    // One that went away meanwhile gets no key.
    let waiting: Vec<&String> = rest.waits.iter().filter(|name| all.contains(name)).collect();
    if waiting.is_empty() || !key_file(home, &rest.account).exists() {
        return Ok(Vec::new());
    }
    let servers = waiting.iter().copied().chain(all.iter().filter(|name| !waiting.contains(name)));
    let key = read_key(home, &rest.account)?;
    let (now, pem): (String, Zeroizing<String>) = (acme::thumbprint(&key), acme::key_pem(&key));
    let (mut waits, mut took) = (Vec::new(), Vec::new());
    for server in servers {
        match (ways.give)(server, &rest.account, &pem) {
            Ok(Had::None) => {}
            Ok(Had::Key(before)) if before == now => {}
            Ok(Had::Unread) => took.push(server.as_str()),
            Ok(Had::Key(before)) => {
                took.push(server.as_str());
                if !own.contains(&before) {
                    say(err, &format!("azproxy: {server} had an ACME account of {} that this computer did not make (key {before}), and has the one of this computer now. The other one is not ended: on the computer that made it, azproxy acme new-account ends it\n", whose.name))?;
                }
            }
            Err(failure) => {
                waits.push(server.clone());
                say(err, &format!("azproxy: {server} does not have the new ACME account of {}: {}\n", whose.name, failure.message))?;
            }
        }
    }
    if !took.is_empty() {
        say(out, &format!("The new ACME account of {} is on {}\n", whose.name, took.join(", ")))?;
    }
    Ok(waits)
}

#[cfg(test)]
#[path = "acme_change_test.rs"]
mod tests;
