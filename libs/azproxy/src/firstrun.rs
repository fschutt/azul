//! The one-off orders of the owner for the app of a site: its setup with the first admin, and a new password for an admin.
//!
//! The values and the secrets go from the owner's computer to the server in a signed record ([`crate::records::Body::Setup`]), sealed to the
//! key of that server: whoever carries the record (a control link, a log of ssh) reads nothing of it. The server keeps the order sealed in
//! `state/setup.sealed` until the runner has carried it out ([`follow`]), for a day at most, and writes how it went to `state/setup.txt`.
//! What it means that a site is set up, and that this happens once, is in [`azrun::setup`].

use std::path::PathBuf;

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    text::{hex, unhex, unhex_vec},
    Suite,
};
pub use azrun::words::{Do, For, Silence, Stage, Why};
use azul_crypto::Rng;
use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use crate::{control, store::Store, strict::Lines};

#[cfg(feature = "server")]
mod carry;
#[cfg(feature = "server")]
pub(crate) use carry::{expire, follow, Stand};

static SEALED_HEADER: &str = "azproxy-setup-sealed 1";
static OUTCOME_HEADER: &str = "azproxy-setup 1";
/// How long an order is good for, from the moment it was signed.
pub const KEEP_SECONDS: u64 = 86_400;
/// The bytes of an order before it is sealed: with the wrapped key and the longest host it fits into a record.
pub const MOST_PLAIN: usize = 1_800;
/// The most characters of the sentence of an outcome.
const MOST_SAID: usize = 400;

/// The number of an order: the same on every server that gets it.
pub type Id = [u8; 16];

/// What the owner orders, with the values in the clear.
#[derive(Clone, PartialEq, Eq)]
pub struct Wish {
    /// The app waits for a database that the relay of the site hands to it: without it a site that can also live on a file would be set
    /// up on the file.
    pub outside: bool,
    pub values: Vec<(String, String)>,
    pub secrets: Vec<(String, String)>,
}

impl std::fmt::Debug for Wish {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Wish").field("outside", &self.outside).finish_non_exhaustive()
    }
}

fn object(pairs: &[(String, String)]) -> Value {
    Value::Object(pairs.iter().map(|(name, value)| (name.clone(), Value::String(value.clone()))).collect::<Map<_, _>>())
}

impl Wish {
    pub(crate) fn to_json(&self) -> Zeroizing<String> {
        Zeroizing::new(json!({ "outside": self.outside, "values": object(&self.values), "secrets": object(&self.secrets) }).to_string())
    }

    pub(crate) fn from_json(bytes: &[u8]) -> Option<Wish> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let pairs = |name: &str| value.get(name)?.as_object()?.iter().map(|(key, value)| Some((key.clone(), value.as_str()?.to_string()))).collect::<Option<Vec<_>>>();
        Some(Wish { outside: value.get("outside")?.as_bool()?, values: pairs("values")?, secrets: pairs("secrets")? })
    }
}

/// An order as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub what: Do,
    pub id: Id,
    pub bytes: Vec<u8>,
}

/// The bytes of the nonce of the seal.
const NONCE: usize = azlin_sdt::suite::NONCE_BYTES;

/// Seals `plain` to the public key `key`, bound to the words `bound`: the wrapped key, the nonce, the sealed bytes.
fn seal_bound(key: &[u8], bound: &[u8], plain: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, String> {
    let suite = Suite::DEFAULT;
    let mut file_key = zeroize::Zeroizing::new([0u8; azlin_sdt::suite::KEY_BYTES]);
    suite.random(rng, &mut *file_key).map_err(|error| error.detail)?;
    let mut nonce = [0u8; NONCE];
    suite.random(rng, &mut nonce).map_err(|error| error.detail)?;
    let wrap = suite.wrap_key(key, bound, &file_key, rng).map_err(|error| error.detail)?;
    let sealed = suite.seal(&file_key, &nonce, bound, plain).map_err(|error| error.detail)?;
    let mut out = Vec::with_capacity(wrap.len() + NONCE + sealed.len());
    out.extend_from_slice(&wrap);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Opens what [`seal_bound`] made.
fn open_bound(secret: &[u8; azlin_sdt::suite::KEY_BYTES], bound: &[u8], bytes: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
    let suite = Suite::DEFAULT;
    let wrap_len = suite.wrap_bytes();
    if bytes.len() < wrap_len + NONCE {
        return Err("the answer is too short".to_string());
    }
    let (wrap, rest) = bytes.split_at(wrap_len);
    let (nonce, sealed) = rest.split_at(NONCE);
    let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| "the nonce".to_string())?;
    let file_key = suite.unwrap_key(secret, bound, wrap).map_err(|_| "the answer was not sealed to this server".to_string())?;
    suite.open(&file_key, &nonce, bound, sealed).map_err(|_| "the answer does not open".to_string())
}

/// The words that bind a seal to its server, its site and its order.
fn bound(fingerprint: &str, host: &str, what: Do, id: &Id) -> Vec<u8> {
    format!("azproxy-setup-1|{fingerprint}|{host}|{}|{}", what.word(), hex(id)).into_bytes()
}

/// Seals `wish` to the server with the public key `public`.
///
/// # Errors
///
/// A usage failure (64) for values that are too long, a failure of the random source.
pub fn seal(public: &[u8], host: &str, what: Do, id: Id, wish: &Wish, rng: &mut dyn Rng) -> Result<Sealed, Failure> {
    let plain = wish.to_json();
    if plain.len() > MOST_PLAIN {
        return Err(Failure::usage(format!("the values of the setup are {} bytes, and at most {MOST_PLAIN} fit", plain.len())));
    }
    let bytes = seal_bound(public, &bound(&crate::records::fingerprint(public), host, what, &id), plain.as_bytes(), rng).map_err(|why| Failure::new(exit::FAILED, "setup-seal", why))?;
    Ok(Sealed { what, id, bytes })
}

fn unseal(site: &Store, host: &str, sealed: &Sealed) -> Result<Wish, String> {
    let key = site.bridge_key().map_err(|failure| failure.message)?;
    let fingerprint = control::proxy_fingerprint(site).map_err(|failure| failure.message)?;
    let plain = open_bound(&key.slot_secret, &bound(&fingerprint, host, sealed.what, &sealed.id), &sealed.bytes).map_err(|_| "the order was not sealed to this server".to_string())?;
    Wish::from_json(&plain).ok_or_else(|| "the order cannot be read".to_string())
}

fn sealed_file(site: &Store) -> PathBuf {
    site.state_dir().join("setup.sealed")
}

fn outcome_file(site: &Store) -> PathBuf {
    site.state_dir().join("setup.txt")
}

/// An order that waits on this server.
struct Waiting {
    issued: u64,
    sealed: Sealed,
}

/// What the server keeps for the site.
enum Kept {
    Nothing,
    Order(Waiting),
    /// A file that is no order any more.
    Damaged,
    /// The file is there, and the disk does not give it.
    Unreadable(String),
}

fn waiting(site: &Store) -> Kept {
    let path = sealed_file(site);
    match path.try_exists() {
        Ok(true) => {}
        Ok(false) => return Kept::Nothing,
        Err(error) => return Kept::Unreadable(error.to_string()),
    }
    match Store::read_text(&path) {
        Ok(text) => read_order(&text).map_or(Kept::Damaged, Kept::Order),
        // Another look took it away in the meantime.
        Err(failure) if failure.code == "file-missing" => Kept::Nothing,
        Err(failure) => Kept::Unreadable(failure.message),
    }
}

fn read_order(text: &str) -> Option<Waiting> {
    let mut lines = Lines::new("the setup that waits", text, SEALED_HEADER).ok()?;
    let issued = lines.line("issued").ok()?.parse().ok()?;
    let what = Do::from_word(lines.line("do").ok()?)?;
    let id = unhex::<16>(lines.line("id").ok()?)?;
    let bytes = unhex_vec(lines.line("sealed").ok()?)?;
    lines.end().ok()?;
    Some(Waiting { issued, sealed: Sealed { what, id, bytes } })
}

/// Who gives an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Giver {
    /// The owner: his order takes the place of one that still waits.
    Owner,
    /// A deploy key: never in the place of an order that waits or runs, which may be the owner's.
    Key,
}

/// Takes the order of a signed record or of a deploy key for the site.
///
/// # Errors
///
/// A refusal for an order that is over a day old or that this server cannot open, and for one of a key while another waits; an IO failure (74).
pub(crate) fn take(site: &Store, host: &str, sealed: &Sealed, giver: Giver, issued: u64, now: u64) -> Result<String, Failure> {
    let refused = |why: String| Failure::new(exit::REFUSED, "setup-order", why);
    if now > issued.saturating_add(KEEP_SECONDS) {
        return Err(refused("an order for the setup is good for a day, and this one is older: give it again".to_string()));
    }
    unseal(site, host, sealed).map_err(refused)?;
    site.ensure()?;
    let _alone = lock(site)?;
    let is_free = match giver {
        Giver::Owner => true,
        Giver::Key => matches!(waiting(site), Kept::Nothing) && Outcome::load(site).is_none_or(|last| last.state.is_over()),
    };
    if !is_free {
        return Err(refused("an order for this site waits already or runs now".to_string()));
    }
    Outcome { at: now, id: hex(&sealed.id), what: sealed.what, state: Stage::Waits(For::Version), said: String::new() }.write(site)?;
    let text = format!("{SEALED_HEADER}\nissued {issued}\ndo {}\nid {}\nsealed {}\n", sealed.what.word(), hex(&sealed.id), hex(&sealed.bytes));
    if let Err(failure) = perm::write_file(&sealed_file(site), text.as_bytes(), 0o600, true) {
        // A full disk: no note stays of an order that is not there. An order that waited before is noted again at the next look.
        std::fs::remove_file(outcome_file(site)).map_err(|error| Failure::io("setup.txt", &error))?;
        return Err(failure);
    }
    Ok(match sealed.what {
        Do::Setup => format!("site {host}: its setup is here, and runs before the first visitor"),
        Do::Password => format!("site {host}: the new password of the admin is here"),
    })
}

fn lock(site: &Store) -> Result<std::fs::File, Failure> {
    azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&sealed_file(site))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))
}

/// How the last order of a site went, or how far it is. It holds no value of the order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub at: u64,
    pub id: String,
    pub what: Do,
    pub state: Stage,
    pub said: String,
}

impl Outcome {
    /// What the server has written down; `None` for a site that never had an order. A file that cannot be read is an outcome that is not known.
    #[must_use]
    pub fn load(site: &Store) -> Option<Outcome> {
        let path = outcome_file(site);
        if matches!(path.try_exists(), Ok(false)) {
            return None;
        }
        let read = Store::read_text(&path).ok().and_then(|text| Outcome::parse(&text));
        Some(read.unwrap_or_else(|| Outcome { at: 0, id: String::new(), what: Do::Setup, state: Stage::NotKnown, said: "the note of the last order cannot be read".to_string() }))
    }

    fn parse(text: &str) -> Option<Outcome> {
        let mut lines = Lines::new("the setup of a site", text, OUTCOME_HEADER).ok()?;
        let at = lines.line("at").ok()?.parse().ok()?;
        let id = lines.line("id").ok()?.to_string();
        let what = Do::from_word(lines.line("do").ok()?)?;
        let state = Stage::from_word(lines.line("state").ok()?);
        let said = lines.line("said").ok()?;
        Some(Outcome { at, id, what, state, said: if said == "-" { String::new() } else { said.to_string() } })
    }

    fn write(&self, site: &Store) -> Result<(), Failure> {
        let clean: String = self.said.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MOST_SAID).collect();
        let said = if clean.trim().is_empty() { "-" } else { clean.trim() };
        let text = format!("{OUTCOME_HEADER}\nat {}\nid {}\ndo {}\nstate {}\nsaid {said}\n", self.at, self.id, self.what.word(), self.state.word());
        perm::write_file(&outcome_file(site), text.as_bytes(), 0o600, true)
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "at": self.at, "id": self.id, "do": self.what.word(), "state": self.state.word(), "said": self.said })
    }

    #[must_use]
    pub fn from_json(value: &Value) -> Option<Outcome> {
        let word = |name: &str| value.get(name).and_then(Value::as_str);
        Some(Outcome { at: value.get("at")?.as_u64()?, id: word("id")?.to_string(), what: Do::from_word(word("do")?)?, state: Stage::from_word(word("state")?), said: word("said")?.to_string() })
    }
}

#[cfg(test)]
#[path = "firstrun_test.rs"]
mod tests;
