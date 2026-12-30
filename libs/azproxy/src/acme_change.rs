//! A new account at the certificate authority in the place of the old one, on the computer of the owner.
//!
//! Every server of a network has the key of its account. A server that goes out of the network still knows it, and with it could order certificates for the
//! websites of the network for as long as the authority remembers that the account has proven them (30 days at Let's Encrypt). So a removal makes a new key, gives
//! it to the servers that stay, and ends the old account at the authority. The sites notice nothing: the account keeps its name ([`AccountName`]), and the servers
//! put the new key in the place of the old one.
//!
//! None of these steps can stop a removal. A server may be off and the authority may not answer, so what is open is written down first, in the folder `acme`:
//!
//! - `ended/ACCOUNT.THUMBPRINT.key`: an old key whose account is not ended yet. Then it becomes the empty file `ended/ACCOUNT.THUMBPRINT.done`.
//! - `waits/ACCOUNT`: the servers that do not have the new key, one in each line.
//! - `leaves/SCOPE`: the servers that are being taken out, written before the first step of the removal. A removal that is cut off is made up for by this file.
//! - `ACCOUNT.directory`: the address of the authority.
//!
//! `knows/SCOPE` names the servers that know the accounts of a network ([`Knowers`]). The link key of a server would not find them: it changes when a server comes
//! back into a network, and the server knows the accounts of before all the same. The file stays when the network is deleted or forgotten here.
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

/// What this computer has to do with a network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    /// It is one of the networks of this computer.
    Here,
    /// It was deleted when no server was in it any more. Its servers went to other networks, and may still show its sites.
    Deleted,
    /// This computer let go of it, and its servers go on.
    Forgotten,
}

impl Stand {
    fn word(self) -> &'static str {
        match self {
            Stand::Here => "here",
            Stand::Deleted => "deleted",
            Stand::Forgotten => "forgotten",
        }
    }

    fn of_word(word: &str) -> Option<Stand> {
        [Stand::Here, Stand::Deleted, Stand::Forgotten].into_iter().find(|stand| stand.word() == word)
    }
}

/// The servers that know the accounts of a network, since it was founded or since the last change of the accounts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Knowers {
    /// [`acme::Holder::scope`], the id of the network.
    pub scope: String,
    pub network: String,
    pub stand: Stand,
    pub servers: BTreeSet<String>,
}

fn knows_dir(home: &Home) -> PathBuf {
    acme::acme_dir(home).join("knows")
}

/// The notes about all networks that this computer ever had a list of.
///
/// # Errors
///
/// (78, `acme-knows`) for a note that is damaged: a server that is named by it could be passed over. An IO failure (74).
pub fn knowers(home: &Home) -> Result<Vec<Knowers>, Failure> {
    let mut found = Vec::new();
    for scope in stems(&knows_dir(home), "")? {
        let file = knows_dir(home).join(&scope);
        let text = String::from_utf8_lossy(&perm::read_capped(&file, TEXT_MAX)?).into_owned();
        let read = || {
            let (first, names) = text.strip_suffix('\n')?.split_once('\n').or_else(|| Some((text.trim_end(), "")))?;
            let (stand, network) = first.split_once(' ')?;
            let servers: BTreeSet<String> = names.lines().map(str::to_string).collect();
            (crate::home::valid_name(network) && servers.iter().all(|name| crate::home::valid_name(name))).then_some((Stand::of_word(stand)?, network.to_string(), servers))
        };
        let (stand, network, servers) = read().ok_or_else(|| Failure::config("acme-knows", format!("{} says which servers know an ACME account, and cannot be read", file.display())))?;
        found.push(Knowers { scope, network, stand, servers });
    }
    Ok(found)
}

fn write_knowers(home: &Home, known: &Knowers) -> Result<(), Failure> {
    for folder in [acme::acme_dir(home), knows_dir(home)] {
        perm::make_private_dir(&folder)?;
    }
    let names: String = known.servers.iter().map(|name| format!("{name}\n")).collect();
    perm::write_file(&knows_dir(home).join(&known.scope), format!("{} {}\n{names}", known.stand.word(), known.network).as_bytes(), 0o600, true)
}

/// Notes that `servers` are in the network `network`, whose id is `scope`: from now on they know its accounts, also after they go out of it.
///
/// # Errors
///
/// As [`knowers`].
pub fn know(home: &Home, scope: &str, network: &str, servers: BTreeSet<String>) -> Result<(), Failure> {
    let all = knowers(home)?;
    let before = all.iter().find(|known| known.scope == scope);
    let known = Knowers { scope: scope.to_string(), network: network.to_string(), stand: Stand::Here, servers: before.iter().flat_map(|known| known.servers.iter().cloned()).chain(servers).collect() };
    if before != Some(&known) {
        write_knowers(home, &known)?;
    }
    // Another network has this name now: the one of before was founded again.
    for other in all.iter().filter(|other| other.scope != scope && other.network == network && other.stand == Stand::Here) {
        write_knowers(home, &Knowers { stand: Stand::Deleted, ..other.clone() })?;
    }
    Ok(())
}

/// The network `network` goes from this computer. `members` are still in it: a removal of one of them that did not get anywhere is over, because the servers go on
/// with it. A removal that got through and whose accounts are not changed yet stays noted.
///
/// # Errors
///
/// As [`knowers`].
pub fn network_goes(home: &Home, network: &str, members: &[String]) -> Result<(), Failure> {
    let stand = if members.is_empty() { Stand::Deleted } else { Stand::Forgotten };
    for known in knowers(home)?.into_iter().filter(|known| known.network == network && known.stand == Stand::Here) {
        for mut leaving in leaving(home)?.into_iter().filter(|leaving| leaving.scope == known.scope) {
            leaving.servers.retain(|name| !members.contains(name));
            write_leaving(home, &leaving)?;
        }
        write_knowers(home, &Knowers { stand, ..known })?;
    }
    Ok(())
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
    let mut servers = leaving(home)?.into_iter().find(|leaving| leaving.scope == scope).map(|leaving| leaving.servers).unwrap_or_default();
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

/// The removals whose accounts are not changed yet.
///
/// # Errors
///
/// An IO failure (74).
pub fn leaving(home: &Home) -> Result<Vec<Leaving>, Failure> {
    let mut found = Vec::new();
    for scope in stems(&acme::acme_dir(home).join("leaves"), "")? {
        let bytes = perm::read_capped(&leaves_file(home, &scope), TEXT_MAX)?;
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text.lines();
        let network = lines.next().and_then(|line| line.strip_prefix("network ")).filter(|name| crate::home::valid_name(name)).map(str::to_string);
        found.push(Leaving { scope, network, servers: lines.filter(|line| crate::home::valid_name(line)).map(str::to_string).collect() });
    }
    Ok(found)
}

/// The owner put `server` into a network: a removal of it that was begun does not count any more.
///
/// # Errors
///
/// An IO failure (74).
pub fn stays(home: &Home, server: &str) -> Result<(), Failure> {
    for mut leaving in leaving(home)?.into_iter().filter(|leaving| leaving.servers.iter().any(|name| name == server)) {
        leaving.servers.retain(|name| name != server);
        write_leaving(home, &leaving)?;
    }
    Ok(())
}

/// An old key whose account the authority has not ended yet.
struct OldKey {
    thumbprint: String,
    file: PathBuf,
}

/// What is open about one account.
pub struct Rest {
    pub account: AccountName,
    old: Vec<OldKey>,
    /// The servers that do not have the new key.
    pub waits: Vec<String>,
}

impl Rest {
    fn is_empty(&self) -> bool {
        self.old.is_empty() && self.waits.is_empty()
    }

    /// One sentence about it. `whose` is the network or the proxy of the account.
    #[must_use]
    pub fn line(&self, whose: &str) -> String {
        let mut parts = Vec::new();
        if !self.old.is_empty() {
            parts.push("the old account is not ended at the certificate authority, so a server that was taken out can still use its key".to_string());
        }
        if !self.waits.is_empty() {
            parts.push(format!("{} {} the key of the new account, and {} no certificate until then", self.waits.join(", "), if self.waits.len() == 1 { "does not have" } else { "do not have" }, if self.waits.len() == 1 { "renews" } else { "renew" }));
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
            (name == account.as_str()).then(|| OldKey { thumbprint: thumbprint.to_string(), file: ended_dir(home).join(format!("{stem}.key")) })
        });
        rests.push(Rest { old: old.collect(), waits: waits(home, &account)?, account });
    }
    rests.retain(|rest| !rest.is_empty());
    Ok(rests)
}

fn waits(home: &Home, account: &AccountName) -> Result<Vec<String>, Failure> {
    let file = waits_file(home, account);
    if !file.exists() {
        return Ok(Vec::new());
    }
    let bytes = perm::read_capped(&file, TEXT_MAX)?;
    Ok(String::from_utf8_lossy(&bytes).lines().filter(|line| crate::home::valid_name(line)).map(str::to_string).collect())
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
/// accounts; none when this computer has no key of the scope.
///
/// # Errors
///
/// An IO failure (74).
pub fn begin(home: &Home, scope: &str, staying: &[String], rng: &mut dyn Rng) -> Result<Vec<Changed>, Failure> {
    let found = accounts_of(home, scope)?;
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
                    OldAccount::IsEnded
                }
                Err(why) => OldAccount::Lost(why),
            };
            renew(home, &account, rng)?;
            changed.push(Changed { account, old });
        }
    }
    // Only who gets the new key knows the accounts from here on.
    if let Some(known) = knowers(home)?.into_iter().find(|known| known.scope == scope) {
        write_knowers(home, &Knowers { servers: staying.iter().cloned().collect(), ..known })?;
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
