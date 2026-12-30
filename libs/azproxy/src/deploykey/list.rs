//! The keys of one site, in a text that the owner's computer signs with the control key and gives to every server of the site. A server
//! takes it when it is newer than the one it holds, and hands it to the other servers that it names ([`super::share`]), as it does with the
//! access settings ([`crate::visitor::access`]). So a key that the owner stops is over on every server, also on one that was off.
//!
//! ```text
//! azproxy-deploy-keys 1
//! {"v":1,"site":"shop.example.org","servers":["32 HEX@32 HEX"],"serial":4,"issued":1800000000,"keys":[{"id":"64 HEX","name":"GitHub","may":"live","made":1800000000,"until":1807776000,"previews":4,"mb_day":1024}],"yes":[{"build":"64 HEX","asks":"64 HEX"}],"stopped":["64 HEX"]}
//! sig HEX
//! ```
//!
//! `yes` are the builds of a key with `ask` that a person let go live, each with the digest of what it was shown to ask for: a server that finds
//! another digest does not make the build live.
//!
//! `stopped` are the last keys that the owner stopped. A server also remembers for itself which keys it saw go (`stopped.txt`), and a key that
//! was stopped once is over there for good, whatever a later list says: a list that was made from an old one brings none back.
//!
//! Only what the control key of now signed counts. A list from before a change of that key opens nothing: whoever had the old one could have
//! put a key on it.

use std::path::PathBuf;

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    json::{self, Json},
    text::{hex, unhex, unhex_vec},
};
use azul_crypto::{
    hash::blake3_256,
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, Rng,
};

use super::ticket::Do;
use crate::{
    control,
    records::{not_for, ForServer, NotFor, Refusal, MAX_SIGNATURE_HEX, MAX_SKEW_SECONDS},
    store::Store,
};

/// The first line of the file.
pub const HEADER: &str = "azproxy-deploy-keys 1";
/// The domain of the signature: a signature of this list is no signature of a record or of access settings.
pub const DOMAIN: &str = "azproxy-deploy-keys-1";
/// The most bytes of the file.
pub const MAX_BYTES: usize = 64 * 1024;
/// The most keys of a site.
pub const MAX_KEYS: usize = 16;
/// The most builds that are let live by name: the last ones.
pub const MAX_YES: usize = 8;
/// The most stopped keys that a list names: the last ones.
pub const MAX_STOPPED: usize = 64;
/// The most stopped keys that a server remembers.
const MOST_REMEMBERED: usize = 1_024;
/// The most servers of a site.
pub const MAX_SERVERS: usize = crate::visitor::access::MAX_SERVERS;
/// The most characters of the name of a key.
pub const MAX_NAME: usize = 40;
/// How long a key is good for when nobody says how long, and the longest.
pub const DEFAULT_DAYS: u64 = 90;
pub const MOST_DAYS: u64 = 366;
/// The previews of a key that are open at the same moment.
pub const DEFAULT_PREVIEWS: u64 = 4;
pub const MOST_PREVIEWS: u64 = 8;
/// The MiB that a key uploads in 24 hours.
pub const DEFAULT_MB_DAY: u64 = 1024;
pub const MOST_MB_DAY: u64 = 64 * 1024;

fn malformed(text: impl Into<String>) -> Refusal {
    Refusal::new("deploy-malformed", text)
}

/// What a key may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    /// Previews, which only a browser with their link sees.
    Preview,
    /// Previews, and versions that wait until a person lets them live.
    Ask,
    /// All of it, and versions that are live at once.
    Live,
}

/// Every word, from the least to the most.
pub static MAY: [(May, &str); 3] = [(May::Preview, "preview"), (May::Ask, "ask"), (May::Live, "live")];

impl May {
    #[must_use]
    pub fn word(self) -> &'static str {
        MAY.iter().find(|(may, _)| *may == self).map_or("preview", |(_, word)| word)
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<May> {
        MAY.iter().find(|(_, known)| *known == word).map(|(may, _)| *may)
    }

    /// Whether a key with this right may ask for `what`.
    #[must_use]
    pub fn allows(self, what: Do) -> bool {
        match what {
            Do::Look | Do::Preview => true,
            Do::Ask => self != May::Preview,
            Do::Live | Do::Setup => self == May::Live,
        }
    }

    /// What a key with this right does when nobody says what.
    #[must_use]
    pub fn most(self) -> Do {
        match self {
            May::Preview => Do::Preview,
            May::Ask => Do::Ask,
            May::Live => Do::Live,
        }
    }
}

/// One key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// The publisher id of the key.
    pub id: [u8; 32],
    pub name: String,
    pub may: May,
    pub made: u64,
    /// Seconds since 1970 when it ends.
    pub until: u64,
    pub previews: u64,
    pub mb_day: u64,
    /// The id of the account that made it; empty for the owner. Never an address: every server of the site reads the list.
    pub by: String,
}

/// Whether `by` is the id of an account, or nothing.
#[must_use]
pub fn valid_by(by: &str) -> bool {
    by.len() <= MAX_BY && by.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
}

/// The longest id of an account.
pub const MAX_BY: usize = 96;

/// Whether `name` is a name for a key: one line that a person reads in a list.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.trim() == name && name.chars().count() <= MAX_NAME && !name.chars().any(|c| c.is_control() || azlin_sdt::text::is_format_mark(c))
}

/// A build that a person let live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Yes {
    pub build: [u8; 32],
    /// The digest of what the person was shown that it asks for ([`super::take::asks_digest`]).
    pub asks: [u8; 32],
}

/// The keys of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keys {
    pub site: String,
    /// The servers that the list is for.
    pub servers: Vec<ForServer>,
    pub serial: u64,
    pub issued: u64,
    pub keys: Vec<Key>,
    /// The builds that a person let live.
    pub yes: Vec<Yes>,
    /// The ids of the keys that the owner stopped last.
    pub stopped: Vec<[u8; 32]>,
}

impl Keys {
    /// Whether the server with this fingerprint is one of those that the list is for, whatever network it was in.
    #[must_use]
    pub fn names(&self, id: &str) -> bool {
        self.servers.iter().any(|server| server.id == id)
    }

    /// The key with this id.
    #[must_use]
    pub fn key(&self, id: &[u8; 32]) -> Option<&Key> {
        self.keys.iter().find(|key| key.id == *id)
    }

    /// The yes to this build.
    #[must_use]
    pub fn yes_to(&self, build: &[u8; 32]) -> Option<&Yes> {
        self.yes.iter().find(|yes| yes.build == *build)
    }

    /// The one key that `word` names: its name, or the start of its id (at least 8 digits).
    ///
    /// # Errors
    ///
    /// `deploy-no-key` when there is none or more than one.
    pub fn find(&self, word: &str) -> Result<&Key, Refusal> {
        match self.named(word).as_slice() {
            [one] => Ok(one),
            [] => Err(Refusal::new("deploy-no-key", format!("{} has no deploy key {word:?}: azproxy deploy-key list --site {} names them", self.site, self.site))),
            _ => Err(Refusal::new("deploy-no-key", format!("{word:?} names more than one deploy key of {}: use the id", self.site))),
        }
    }

    /// The keys that `word` names: by the name, or by the first eight or more digits of the id.
    #[must_use]
    pub fn named(&self, word: &str) -> Vec<&Key> {
        let by_id = |key: &&Key| word.len() >= 8 && hex(&key.id).starts_with(word);
        self.keys.iter().filter(|key| key.name == word || by_id(key)).collect()
    }

    /// Whether this list takes the place of `other`: by the serial, the time and the hash, so that every server decides the same.
    #[must_use]
    pub fn replaces(&self, other: &Keys) -> bool {
        let rank = |keys: &Keys| (keys.serial, keys.issued, blake3_256(keys.body().as_bytes()));
        rank(self) > rank(other)
    }

    /// The signed part of the file.
    #[must_use]
    pub fn body(&self) -> String {
        let text = |text: &str| Json::Str(text.to_string());
        let keys = self.keys.iter().map(|key| {
            let mut members = vec![
                ("id".to_string(), Json::Str(hex(&key.id))),
                ("name".to_string(), text(&key.name)),
                ("may".to_string(), text(key.may.word())),
                ("made".to_string(), Json::Int(key.made)),
                ("until".to_string(), Json::Int(key.until)),
                ("previews".to_string(), Json::Int(key.previews)),
                ("mb_day".to_string(), Json::Int(key.mb_day)),
            ];
            if !key.by.is_empty() {
                members.push(("by".to_string(), text(&key.by)));
            }
            Json::Obj(members)
        });
        let line = json::to_text(&Json::Obj(vec![
            ("v".to_string(), Json::Int(1)),
            ("site".to_string(), text(&self.site)),
            ("servers".to_string(), Json::Arr(self.servers.iter().map(|server| Json::Str(server.to_string())).collect())),
            ("serial".to_string(), Json::Int(self.serial)),
            ("issued".to_string(), Json::Int(self.issued)),
            ("keys".to_string(), Json::Arr(keys.collect())),
            ("yes".to_string(), Json::Arr(self.yes.iter().map(|yes| Json::Obj(vec![("build".to_string(), Json::Str(hex(&yes.build))), ("asks".to_string(), Json::Str(hex(&yes.asks)))])).collect())),
            ("stopped".to_string(), Json::Arr(self.stopped.iter().map(|id| Json::Str(hex(id))).collect())),
        ]));
        format!("{HEADER}\n{line}\n")
    }

    /// Reads the signed part. It must be written the one way [`Keys::body`] writes it.
    ///
    /// # Errors
    ///
    /// `deploy-malformed`, and `deploy-unsupported` for a version that this program does not know.
    pub fn parse_body(text: &str) -> Result<Keys, Refusal> {
        let line = text.strip_prefix(HEADER).and_then(|rest| rest.strip_prefix('\n')).and_then(|rest| rest.strip_suffix('\n')).ok_or_else(|| malformed("this is no list of deploy keys"))?;
        let value = json::parse(line.as_bytes(), MAX_BYTES).map_err(|error| malformed(format!("the list of deploy keys is no strict JSON: {}", error.detail)))?;
        let int = |from: &Json, name: &str| from.get(name).and_then(Json::as_int).ok_or_else(|| malformed(format!("the list of deploy keys has no whole number {name:?}")));
        let words = |from: &Json, name: &str| from.get(name).and_then(Json::as_str).map(str::to_string).ok_or_else(|| malformed(format!("the list of deploy keys has no text {name:?}")));
        let list = |name: &str, most: usize| value.get(name).and_then(Json::as_arr).filter(|list| list.len() <= most).ok_or_else(|| malformed(format!("{name:?} of the deploy keys is a list of at most {most}")));
        if int(&value, "v")? != 1 {
            return Err(Refusal::new("deploy-unsupported", "this program reads version 1 of the list of deploy keys"));
        }
        let site = words(&value, "site")?;
        if !crate::store::valid_site_name(&site) {
            return Err(malformed(format!("{site:?} is no host name")));
        }
        let servers: Vec<ForServer> = list("servers", MAX_SERVERS)?.iter().filter_map(Json::as_str).filter_map(ForServer::of_word).collect();
        if servers.is_empty() {
            return Err(malformed("the list of deploy keys names no server that it is for"));
        }
        let mut keys: Vec<Key> = Vec::new();
        for item in list("keys", MAX_KEYS)? {
            let id = unhex::<32>(&words(item, "id")?).ok_or_else(|| malformed("the id of a deploy key is 64 hexadecimal digits"))?;
            let may = May::from_word(&words(item, "may")?).ok_or_else(|| malformed("a deploy key may preview, ask or live"))?;
            let key = Key { id, name: words(item, "name")?, may, made: int(item, "made")?, until: int(item, "until")?, previews: int(item, "previews")?, mb_day: int(item, "mb_day")?, by: item.get("by").and_then(Json::as_str).unwrap_or_default().to_string() };
            if !valid_name(&key.name) || !valid_by(&key.by) || key.previews > MOST_PREVIEWS || key.mb_day > MOST_MB_DAY || key.until > key.made.saturating_add(MOST_DAYS * 86_400) {
                return Err(malformed("a deploy key has a name or a limit that is none"));
            }
            if keys.iter().any(|other| other.id == key.id || other.name == key.name) {
                return Err(malformed("two deploy keys have the same name or the same id"));
            }
            keys.push(key);
        }
        let digits = |item: &Json| item.as_str().and_then(unhex::<32>).ok_or_else(|| malformed("a build and a key are 64 hexadecimal digits"));
        let yes = list("yes", MAX_YES)?.iter().map(|item| Ok(Yes { build: digits(item.get("build").unwrap_or(&Json::Null))?, asks: digits(item.get("asks").unwrap_or(&Json::Null))? })).collect::<Result<Vec<_>, Refusal>>()?;
        let stopped = list("stopped", MAX_STOPPED)?.iter().map(digits).collect::<Result<Vec<_>, _>>()?;
        let read = Keys { site, servers, serial: int(&value, "serial")?, issued: int(&value, "issued")?, keys, yes, stopped };
        if read.body() != text {
            return Err(malformed("the list of deploy keys is not written the one way it is written"));
        }
        Ok(read)
    }
}

/// The signed text of `keys`.
///
/// # Errors
///
/// `deploy-too-large` over the cap, `deploy-signature` when the signature role refuses.
pub fn sign(keys: &Keys, control: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<String, Refusal> {
    let body = keys.body();
    if body.len() > MAX_BYTES - MAX_SIGNATURE_HEX {
        return Err(Refusal::new("deploy-too-large", format!("a list of deploy keys is at most {} bytes", MAX_BYTES - MAX_SIGNATURE_HEX)));
    }
    let set = sig::sign(&Policy::strongest().at(now), control, DOMAIN, body.as_bytes(), rng).map_err(|error| Refusal::new("deploy-signature", format!("the list of deploy keys could not be signed: {error:?}")))?;
    Ok(format!("{body}sig {}\n", hex(&set.to_bytes())))
}

/// The signed part of a text and its signature.
fn halves(text: &str) -> Option<(&str, &str)> {
    let at = text.rfind("\nsig ")?;
    Some((&text[..=at], text[at + 5..].strip_suffix('\n')?))
}

/// The signed part of a text, for a comparison: two signatures of the same list differ, and neither is newer.
#[must_use]
pub fn unsigned(text: &str) -> &str {
    halves(text).map_or(text, |(body, _)| body)
}

/// Checks the signature of `text` against the control key of the owner, then reads it.
///
/// # Errors
///
/// `deploy-signature`, `deploy-future` for one that is dated more than a day ahead, and the refusals of [`Keys::parse_body`].
pub fn open(owner: &VerifyKeys, text: &str, now: u64) -> Result<Keys, Refusal> {
    let refused = || Refusal::new("deploy-signature", "the signature of the deploy keys does not verify against the owner key this server trusts");
    if text.len() > MAX_BYTES {
        return Err(Refusal::new("deploy-too-large", format!("a list of deploy keys is at most {MAX_BYTES} bytes")));
    }
    let (body, signature) = halves(text).ok_or_else(|| malformed("the list of deploy keys has no signature"))?;
    let policy = Policy::strongest().at(now);
    let set = unhex_vec(signature).filter(|_| signature.len() <= MAX_SIGNATURE_HEX).and_then(|bytes| SigSet::from_bytes(&bytes, &policy.limits).ok()).ok_or_else(refused)?;
    if set.suite != owner.suite || !sig::verify(&policy, owner, DOMAIN, body.as_bytes(), &set).is_verified() {
        return Err(refused());
    }
    let keys = Keys::parse_body(body)?;
    if keys.issued > now.saturating_add(MAX_SKEW_SECONDS) {
        return Err(Refusal::new("deploy-future", "the list of deploy keys is dated more than a day ahead of the clock of this server"));
    }
    Ok(keys)
}

/// The folder of the deploy keys of a site. It goes with the site when the site is taken away.
#[must_use]
pub fn dir(site: &Store) -> PathBuf {
    site.root().join("deploy")
}

/// The list of the site whose folder is `site`.
#[must_use]
pub fn file(site: &Store) -> PathBuf {
    dir(site).join("keys.txt")
}

/// The signed text that the site holds, `None` when it holds none.
///
/// # Errors
///
/// A failure for a file that is open to others or cannot be read.
pub fn held_text(site: &Store) -> Result<Option<String>, Failure> {
    let path = file(site);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        Ok(_) => {}
    }
    perm::check_private(&path, "the list of the deploy keys of a site")?;
    let bytes = perm::read_capped(&path, MAX_BYTES as u64)?;
    String::from_utf8(bytes).map(Some).map_err(|_| Failure::config("deploy-keys", "the list of the deploy keys is no text"))
}

/// The control key that the proxy of `store` (the proxy or one of its sites) trusts.
fn owner_of(store: &Store) -> Result<VerifyKeys, Failure> {
    control::read_trusted(&store.proxy())?.ok_or_else(|| Failure::new(exit::REFUSED, "no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner"))
}

fn stopped_file(site: &Store) -> PathBuf {
    dir(site).join("stopped.txt")
}

/// The keys that this server saw stopped, the oldest first.
///
/// # Errors
///
/// A failure for a file that is there and cannot be read: no key works then, or one that was stopped could be among them.
pub fn stopped_here(site: &Store) -> Result<Vec<[u8; 32]>, Failure> {
    let path = stopped_file(site);
    if std::fs::symlink_metadata(&path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) {
        return Ok(Vec::new());
    }
    let bad = || Failure::config("deploy-stopped", "the list of the stopped deploy keys is damaged");
    let text = String::from_utf8(perm::read_capped(&path, MOST_REMEMBERED as u64 * 80)?).map_err(|_| bad())?;
    text.lines().map(|line| unhex::<32>(line).ok_or_else(bad)).collect()
}

/// The list that the site holds, checked again, without the keys that this server saw stopped.
///
/// # Errors
///
/// A failure for a list that is damaged or that the owner of now did not sign: no key works then.
pub fn held(site: &Store, now: u64) -> Result<Option<Keys>, Failure> {
    let Some(mut keys) = as_signed(site, now)? else { return Ok(None) };
    let stopped = stopped_here(site)?;
    keys.keys.retain(|key| !stopped.contains(&key.id));
    Ok(Some(keys))
}

/// The keys that the list of the site still names and that this server saw stopped: the owner's computer that signed the list did not know of the
/// stop.
///
/// # Errors
///
/// As [`held`].
pub fn over(site: &Store, now: u64) -> Result<Vec<[u8; 32]>, Failure> {
    let Some(keys) = as_signed(site, now)? else { return Ok(Vec::new()) };
    let stopped = stopped_here(site)?;
    Ok(keys.keys.iter().map(|key| key.id).filter(|id| stopped.contains(id)).collect())
}

/// Another server of the site saw the keys `ids` stopped: the ones that the list of this server names are over here too, and their names are the
/// answer. The others are passed by, so that no server fills what this one remembers.
///
/// # Errors
///
/// As [`held`]; an IO failure (74).
pub fn stop_too(site: &Store, ids: &[[u8; 32]], now: u64) -> Result<Vec<String>, Failure> {
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&file(site))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let Some(keys) = as_signed(site, now)? else { return Ok(Vec::new()) };
    let mut stopped = stopped_here(site)?;
    let new: Vec<&Key> = keys.keys.iter().filter(|key| ids.contains(&key.id) && !stopped.contains(&key.id)).collect();
    if new.is_empty() {
        return Ok(Vec::new());
    }
    stopped.extend(new.iter().map(|key| key.id));
    remember(site, &stopped)?;
    Ok(new.into_iter().map(|key| key.name.clone()).collect())
}

/// Writes the keys that are over, the newest [`MOST_REMEMBERED`] of them.
fn remember(site: &Store, stopped: &[[u8; 32]]) -> Result<(), Failure> {
    let lines: String = stopped.iter().skip(stopped.len().saturating_sub(MOST_REMEMBERED)).map(|id| format!("{}\n", hex(id))).collect();
    perm::write_file(&stopped_file(site), lines.as_bytes(), 0o600, true)
}

/// The list as the owner signed it.
fn as_signed(site: &Store, now: u64) -> Result<Option<Keys>, Failure> {
    let Some(text) = held_text(site)? else { return Ok(None) };
    let keys = open(&owner_of(site)?, &text, now).map_err(|refusal| Failure::new(exit::CONFIG, refusal.code, refusal.text))?;
    if site.site_name().is_some_and(|name| name != keys.site) {
        return Err(Failure::new(exit::CONFIG, "deploy-site", format!("the deploy keys are the ones of {}", keys.site)));
    }
    Ok(Some(keys))
}

/// What a server did with a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub site: String,
    pub serial: u64,
    /// Whether it is a new one; `false` for the one the server held already.
    pub new: bool,
}

impl Taken {
    #[must_use]
    pub fn line(&self) -> String {
        let word = if self.new { "taken" } else { "held already" };
        format!("deploy keys of {}: {word}, serial {}", self.site, self.serial)
    }
}

/// Checks a signed list and keeps it when it is newer than the one held.
///
/// # Errors
///
/// A refusal (2): no owner key, a signature that does not verify, a list that is not for this server (`deploy-not-here`), a site this server
/// does not have (`deploy-no-site`), that was taken away after the list was made (`deploy-gone`) or that follows a link (`deploy-follows`), an
/// older list (`deploy-older`); an IO failure (74).
pub fn accept(proxy: &Store, text: &str, now: u64) -> Result<Taken, Failure> {
    let refuse = |code: &'static str, words: String| Failure::new(exit::REFUSED, code, words);
    let owner = owner_of(proxy)?;
    let keys = open(&owner, text, now).map_err(|refusal| refuse(refusal.code, refusal.text))?;
    match not_for(&keys.servers, &crate::serverlist::here(proxy)?) {
        None => {}
        Some(NotFor::OtherServers) => return Err(refuse("deploy-not-here", format!("the deploy keys of {} are for other servers", keys.site))),
        Some(NotFor::OtherNetwork) => return Err(refuse("deploy-network", format!("the deploy keys of {} are for this server in another network than it is in now: make new ones (azproxy deploy-key add NAME --site {})", keys.site, keys.site))),
    }
    if !proxy.site_names().contains(&keys.site) {
        return Err(refuse("deploy-no-site", format!("this server has no site {}: put its first version there (azproxy deploy FOLDER)", keys.site)));
    }
    if keys.issued < crate::released::marks(proxy, &keys.site).take {
        return Err(refuse("deploy-gone", format!("these deploy keys of {} are from before the site was taken away here: make new ones", keys.site)));
    }
    let site = proxy.site(&keys.site)?;
    if !keys.keys.is_empty() && Store::is_there(&site.place_file())? {
        return Err(refuse("deploy-follows", format!("{} follows a link, and a deploy key would take turns with it: put a version there yourself first (azproxy deploy FOLDER)", keys.site)));
    }
    let path = file(&site);
    perm::make_private_dir(&dir(&site))?;
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    // A list that cannot be read is replaced by any that the owner signed; one that is good by a newer one only.
    let before = as_signed(&site, now).ok().flatten();
    if let Some(before) = &before {
        if *before == keys {
            return Ok(Taken { site: keys.site, serial: keys.serial, new: false });
        }
        if !keys.replaces(before) {
            return Err(refuse("deploy-older", format!("the deploy keys of {} (serial {}) are older than the ones this server holds (serial {}): read them again and change them again", keys.site, keys.serial, before.serial)));
        }
    }
    // First what is over: a stop between the two leaves a key too few and never one too many.
    let mut stopped = stopped_here(&site)?;
    let gone = before.iter().flat_map(|before| &before.keys).map(|key| key.id).filter(|id| keys.key(id).is_none());
    for id in gone.chain(keys.stopped.iter().copied()) {
        if !stopped.contains(&id) {
            stopped.push(id);
        }
    }
    remember(&site, &stopped)?;
    perm::write_file(&path, text.as_bytes(), 0o600, true)?;
    let names: Vec<&str> = keys.keys.iter().map(|key| key.name.as_str()).collect();
    let more = if names.is_empty() { "none".to_string() } else { names.join(", ") };
    crate::changes::note_or_say(proxy.base_root(), now, &crate::changes::Change { who: &crate::changes::owner(&owner), what: crate::changes::what::DEPLOY_KEYS, site: &keys.site, name: &format!("number {}", keys.serial), more: &more });
    Ok(Taken { site: keys.site, serial: keys.serial, new: true })
}

#[cfg(all(test, unix))]
#[path = "list_test.rs"]
mod tests;
