//! Signed records: how the owner changes a running proxy after the install.
//!
//! A record is one line of strict JSON (the parser of `azlin-sdt`). It is signed with the owner's control key
//! (the signature role of `azlin-crypto`, suite 3: Ed25519 and ML-DSA-87 together). A bundle of records is a text
//! file, one record and one signature after each other:
//!
//! ```text
//! azproxy-records 1
//! {"v":1,"kind":"page","proxy":"<32 hex digits>@<32 hex digits>","seq":7,"issued":1800000000,"host":"pages.example.org","state":"removed"}
//! sig <hex digits of the signature set>
//! ```
//!
//! The signature is over the bytes of the record line as they stand, so there is no second way to write the same
//! record. Every record names the proxy it is for ([`fingerprint`] of the public key of the proxy) and the network that the
//! proxy is in ([`ForServer`]), a counter that only rises (`seq`) and the time it was issued, so a record cannot be played
//! again, or played to another proxy, or to this one after it went into another network. A record is
//! valid for the setting `record-days` of the proxy (30 days unless the owner changed it), or until the end the record
//! names in `until` (from one hour to 366 days after it was issued); a proxy that does not know `until` refuses the record.
//!
//! This module only reads, writes and checks the text. What a proxy does with a record is in [`crate::control`].
//!
//! The kinds are `page` (the state of a site: `live` is the mode auto, `staged` the mode staged, `removed` takes the site
//! away), `proxy` (the settings), `rollout` (the share of the visitors that gets a new version), `preview` (the browsers
//! that may see a version before it is live), `pin` (a site that stays in memory), `client` (what the browsers that keep a site are told) and
//! `setup` (a one-off order with secrets: its values are sealed to the key of the proxy, so a public link shows ciphertext only).
//!
//! What is not here yet: sealing the other kinds in the same way, the kind `keys` (a new owner key signed by the old one), and the page state `paused`.

use std::fmt;

use azlin_sdt::{
    json::{self, Json},
    text::{hex, unhex, unhex_vec},
};
use azrun::words::Do;
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, Rng,
};
use zeroize::Zeroizing;

use crate::{
    firstrun::Sealed,
    plan::{HASH_BYTES, MAX_GRANTS, MAX_GRANT_SECONDS, MIN_GRANT_SECONDS},
    serverlist::Origin,
    webclient::switch::Order,
};

/// The first line of a bundle.
pub const BUNDLE_HEADER: &str = "azproxy-records 1";
/// The first line of the file that holds the public key of the owner's control key.
pub const PUBLIC_HEADER: &str = "azproxy-control-public 1";
/// The first line of the file that holds the control key of the owner (kept in the keyring of the owner's computer).
pub const SECRET_HEADER: &str = "azproxy-control-key 1";
/// The domain of the signatures: a signature of a record is no signature of anything else.
pub const DOMAIN: &str = "azproxy-record-1";
/// The version of the record line.
pub const RECORD_VERSION: u64 = 1;
/// The most bytes of a bundle (an estimate of what 64 records need, not a measurement).
pub const MAX_BUNDLE_BYTES: usize = 256 * 1024;
/// The most records of a bundle.
pub const MAX_RECORDS: usize = 64;
/// The most bytes of one record line.
pub const MAX_RECORD_BYTES: usize = 8 * 1024;
/// The most hexadecimal digits of one signature.
pub const MAX_SIGNATURE_HEX: usize = 32 * 1024;
/// How far ahead of the clock of the proxy a record may be dated (the same slack as a certificate).
pub const MAX_SKEW_SECONDS: u64 = 86_400;
/// The shortest time a record may be valid when it names its own end (`until`): one hour.
pub const MIN_VALID_SECONDS: u64 = 3_600;
/// The longest time a record may be valid when it names its own end: 366 days.
pub const MAX_VALID_SECONDS: u64 = 366 * 86_400;
/// The most settings a `proxy` record carries.
pub const MAX_SETTINGS: usize = 64;
/// The digits of the fingerprint of a proxy.
pub const FINGERPRINT_DIGITS: usize = 32;

/// What is wrong with a record or a bundle, with a short code for the logs and the status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub text: String,
}

impl Refusal {
    pub(crate) fn new(code: &'static str, text: impl Into<String>) -> Refusal {
        Refusal { code, text: text.into() }
    }

    fn malformed(text: impl Into<String>) -> Refusal {
        Refusal::new("record-malformed", text)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.text, self.code)
    }
}

/// The fingerprint of a proxy: the first 16 bytes of the hash of its public key, in hexadecimal. A record carries it, so
/// it is made for one proxy.
#[must_use]
pub fn fingerprint(proxy_public: &[u8]) -> String {
    hex(&azul_crypto::hash::blake3_256(proxy_public)[..16])
}

/// The server that a signed text is for, and the network in which the text holds. The owner's computer knows the network from the list that it signed. A server that
/// went into another network takes no text that was made for it in the one before: such a text may have been held back by somebody.
///
/// Example: `00112233445566778899aabbccddeeff@5b1f..(32 digits)`, and only the first 32 digits for a server that is in no network.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ForServer {
    /// The fingerprint of the server ([`fingerprint`]).
    pub id: String,
    /// The id of its network ([`crate::serverlist::ServerList::origin`]); `None` for a server that is in no network.
    pub network: Option<Origin>,
}

impl ForServer {
    /// A server that is in no network.
    #[must_use]
    pub fn alone(id: impl Into<String>) -> ForServer {
        ForServer { id: id.into(), network: None }
    }

    #[must_use]
    pub fn in_network(id: impl Into<String>, network: Origin) -> ForServer {
        ForServer { id: id.into(), network: Some(network) }
    }

    /// Reads what [`fmt::Display`] writes; `None` for anything else.
    #[must_use]
    pub fn of_word(word: &str) -> Option<ForServer> {
        let (id, network) = match word.split_once('@') {
            None => (word, None),
            Some((id, network)) => (id, Some(unhex::<16>(network)?)),
        };
        let is_id = id.len() == FINGERPRINT_DIGITS && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let server = ForServer { id: id.to_string(), network };
        // One way to write it: capital digits are refused.
        (is_id && server.to_string() == word).then_some(server)
    }
}

impl fmt::Display for ForServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.id)?;
        self.network.map_or(Ok(()), |network| write!(f, "@{}", hex(&network)))
    }
}

/// Why a server does not take a text that names it, `None` when it does. `here` is the server and the network that it is in.
#[must_use]
pub fn not_for(servers: &[ForServer], here: &ForServer) -> Option<NotFor> {
    if servers.contains(here) {
        return None;
    }
    Some(if servers.iter().any(|server| server.id == here.id) { NotFor::OtherNetwork } else { NotFor::OtherServers })
}

/// See [`not_for`].
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotFor {
    /// It names other servers.
    OtherServers,
    /// It names this server as one of another network, or as one that is in none.
    OtherNetwork,
}

/// A host name of a record.
fn host_of(host: &str) -> Result<String, Refusal> {
    if crate::store::valid_site_name(host) {
        Ok(host.to_string())
    } else {
        Err(Refusal::malformed(format!("{host:?} is no host name: lower case letters, digits, - and .")))
    }
}

/// What a `page` record says about the site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageState {
    /// The mode auto: a new verified file goes live at once.
    Live,
    /// The mode staged: a new verified file is kept, and goes live when a rollout names it.
    Staged,
    Removed,
}

impl PageState {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            PageState::Live => "live",
            PageState::Staged => "staged",
            PageState::Removed => "removed",
        }
    }
}

/// What a record says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// The state of one site.
    Page { host: String, state: PageState },
    /// Settings of the proxy: names of [`crate::limits::SETTINGS`] (or of the container) and their values.
    Proxy { limits: Vec<(String, u64)> },
    /// The share of the visitors of a site that gets the version `new`; the rest gets `old`. `old` is `None` only at 100
    /// percent (the first release of a site).
    Rollout { host: String, new: [u8; 32], old: Option<[u8; 32]>, percent: u8 },
    /// The browsers that may see a version of a site before it is live. The grants replace all grants of the site; no grant
    /// takes them all back.
    Preview { host: String, grants: Vec<PreviewGrant> },
    /// Whether a site is pinned in memory (static index and body buffers kept hot and exempt from eviction).
    Pin { host: String, pinned: bool },
    /// What the browsers that keep a site are told ([`crate::webclient::switch`]).
    Client { host: String, order: Order },
    /// The build of a site that an admin approved ([`crate::approval`]). `None`: the site needs no approval.
    Approval { host: String, build: Option<ApprovedBuild> },
    /// Nothing new of this publisher goes live on the site without an approval: what is live stays ([`crate::approval::ask_again`]). It names
    /// no build, so it can only close: whoever signs it needs to know nothing of what the server holds.
    AskAgain { host: String, publisher: [u8; 32] },
    /// The one-off setup of the app of a site, or a new password for its admin, sealed to the server ([`crate::firstrun`]).
    Setup { host: String, order: Sealed },
}

/// What an admin approved: one build of one publisher, and whether later builds of it that ask for nothing new may follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovedBuild {
    /// The id of the publisher that signed the build.
    pub publisher: [u8; 32],
    /// The root of the build ([`azlin_sdt::sdtfile::SdtFile::build_id`]).
    pub root: [u8; 32],
    pub later: bool,
}

/// One browser that may see one version: the hash of its token (never the token) and the time the grant ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewGrant {
    pub root: [u8; 32],
    pub token: [u8; HASH_BYTES],
    pub until: u64,
}

/// One record, as the owner issues it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The proxy it is for.
    pub proxy: ForServer,
    /// A counter that only rises, for each kind (and each host, for a `page` record).
    pub seq: u64,
    /// Seconds since 1970 when it was made.
    pub issued: u64,
    /// Seconds since 1970 when it stops being valid, when the owner named an end. A record with no end is valid for the
    /// setting `record-days` of the proxy. A proxy that does not know the member refuses the record (`record-malformed`).
    pub until: Option<u64>,
    pub body: Body,
}

/// Bytes as hexadecimal digits in a record: a text of a record has at most [`json::MAX_STRING_BYTES`] bytes, so more digits are more texts.
fn pieces_of(bytes: &[u8]) -> Vec<Json> {
    bytes.chunks(json::MAX_STRING_BYTES / 2).map(|piece| Json::Str(hex(piece))).collect()
}

/// The bytes that [`pieces_of`] wrote.
fn joined(pieces: &[Json]) -> Option<Vec<u8>> {
    let read: Option<Vec<Vec<u8>>> = pieces.iter().map(|piece| piece.as_str().and_then(unhex_vec)).collect();
    read.map(|parts| parts.concat())
}

impl Record {
    /// The name of the kind.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self.body {
            Body::Page { .. } => "page",
            Body::Proxy { .. } => "proxy",
            Body::Rollout { .. } => "rollout",
            Body::Preview { .. } => "preview",
            Body::Pin { .. } => "pin",
            Body::Client { .. } => "client",
            Body::Approval { .. } => "approval",
            Body::AskAgain { .. } => "ask-again",
            Body::Setup { .. } => "setup",
        }
    }

    /// What the counter of this record counts by: `proxy`, `page:HOST`, `rollout:HOST`, `preview:HOST`, `pin:HOST` or `client:HOST`. Two sites have two
    /// counters, so a bundle that has a record for each of them is taken whole.
    #[must_use]
    pub fn counter(&self) -> String {
        match &self.body {
            Body::Page { host, .. } => format!("page:{host}"),
            Body::Proxy { .. } => "proxy".to_string(),
            Body::Rollout { host, .. } => format!("rollout:{host}"),
            Body::Preview { host, .. } => format!("preview:{host}"),
            Body::Pin { host, .. } => format!("pin:{host}"),
            Body::Client { host, .. } => format!("client:{host}"),
            // one counter: an approval that was held back never opens again what was closed after it
            Body::Approval { host, .. } | Body::AskAgain { host, .. } => format!("approval:{host}"),
            Body::Setup { host, .. } => format!("setup:{host}"),
        }
    }

    /// The line of the record, the way it is signed.
    #[must_use]
    pub fn to_line(&self) -> String {
        let mut members = vec![
            ("v".to_string(), Json::Int(RECORD_VERSION)),
            ("kind".to_string(), Json::Str(self.kind().to_string())),
            ("proxy".to_string(), Json::Str(self.proxy.to_string())),
            ("seq".to_string(), Json::Int(self.seq)),
            ("issued".to_string(), Json::Int(self.issued)),
        ];
        if let Some(until) = self.until {
            members.push(("until".to_string(), Json::Int(until)));
        }
        match &self.body {
            Body::Page { host, state } => {
                members.push(("host".to_string(), Json::Str(host.clone())));
                members.push(("state".to_string(), Json::Str(state.word().to_string())));
            }
            Body::Proxy { limits } => {
                members.push(("limits".to_string(), Json::Obj(limits.iter().map(|(name, value)| (name.clone(), Json::Int(*value))).collect())));
            }
            Body::Rollout { host, new, old, percent } => {
                members.push(("host".to_string(), Json::Str(host.clone())));
                members.push(("new".to_string(), Json::Str(hex(new))));
                members.push(("old".to_string(), Json::Str(old.map_or_else(String::new, |old| hex(&old)))));
                members.push(("percent".to_string(), Json::Int(u64::from(*percent))));
            }
            Body::Preview { host, grants } => {
                members.push(("host".to_string(), Json::Str(host.clone())));
                let list = grants.iter().map(|grant| Json::Obj(vec![("root".to_string(), Json::Str(hex(&grant.root))), ("token".to_string(), Json::Str(hex(&grant.token))), ("until".to_string(), Json::Int(grant.until))])).collect();
                members.push(("grants".to_string(), Json::Arr(list)));
            }
            Body::Pin { host, pinned } => {
                members.push(("host".to_string(), Json::Str(host.clone())));
                members.push(("pinned".to_string(), Json::Bool(*pinned)));
            }
            Body::Client { host, order } => {
                members.push(("host".to_string(), Json::Str(host.clone())));
                members.push(("switch".to_string(), Json::Str(order.word().to_string())));
            }
            Body::Approval { host, build } => {
                let digits = |pick: fn(&ApprovedBuild) -> &[u8; 32]| Json::Str(build.as_ref().map_or_else(String::new, |build| hex(pick(build))));
                members.push(("host".to_string(), Json::Str(host.clone())));
                members.push(("publisher".to_string(), digits(|build| &build.publisher)));
                members.push(("build".to_string(), digits(|build| &build.root)));
                members.push(("later".to_string(), Json::Bool(build.as_ref().is_some_and(|build| build.later))));
            }
            Body::AskAgain { host, publisher } => {
                members.push(("host".to_string(), Json::Str(host.clone())));
                members.push(("publisher".to_string(), Json::Str(hex(publisher))));
            }
            Body::Setup { host, order } => {
                members.push(("host".to_string(), Json::Str(host.clone())));
                members.push(("do".to_string(), Json::Str(order.what.word().to_string())));
                members.push(("id".to_string(), Json::Str(hex(&order.id))));
                members.push(("sealed".to_string(), Json::Arr(pieces_of(&order.bytes))));
            }
        }
        json::to_text(&Json::Obj(members))
    }

    /// Reads a record line.
    ///
    /// # Errors
    ///
    /// `record-malformed` for text that is no record: it is no strict JSON, a member is missing or one is not known, a
    /// value is of the wrong kind, a host is no host name, a setting has a bad name. `record-unsupported` for another
    /// version.
    pub fn from_line(line: &str) -> Result<Record, Refusal> {
        if line.len() > MAX_RECORD_BYTES {
            return Err(Refusal::new("record-too-large", format!("a record is at most {MAX_RECORD_BYTES} bytes")));
        }
        let value = json::parse(line.as_bytes(), MAX_RECORD_BYTES).map_err(|error| Refusal::malformed(format!("the record is no strict JSON: {}", error.detail)))?;
        let members = value.as_obj().ok_or_else(|| Refusal::malformed("a record is an object"))?;
        let int = |name: &str| value.get(name).and_then(Json::as_int).ok_or_else(|| Refusal::malformed(format!("the record has no whole number {name:?}")));
        let text = |name: &str| value.get(name).and_then(Json::as_str).ok_or_else(|| Refusal::malformed(format!("the record has no text {name:?}")));
        let version = int("v")?;
        if version != RECORD_VERSION {
            return Err(Refusal::new("record-unsupported", format!("a record of version {version}: this program reads version {RECORD_VERSION}")));
        }
        let kind = text("kind")?;
        let proxy = ForServer::of_word(text("proxy")?).ok_or_else(|| Refusal::malformed(format!("the proxy of a record is {FINGERPRINT_DIGITS} hexadecimal digits, and after an @ the {FINGERPRINT_DIGITS} digits of its network")))?;
        let (seq, issued) = (int("seq")?, int("issued")?);
        let until = match value.get("until") {
            None => None,
            Some(end) => {
                let end = end.as_int().ok_or_else(|| Refusal::malformed("the end \"until\" of a record is a whole number"))?;
                if end < issued.saturating_add(MIN_VALID_SECONDS) || end > issued.saturating_add(MAX_VALID_SECONDS) {
                    return Err(Refusal::malformed(format!("a record is valid from {MIN_VALID_SECONDS} seconds (1 hour) to {MAX_VALID_SECONDS} seconds (366 days) after it was issued")));
                }
                Some(end)
            }
        };
        let body = match kind {
            "page" => {
                let host = text("host")?.to_string();
                if !crate::store::valid_site_name(&host) {
                    return Err(Refusal::malformed(format!("{host:?} is no host name: lower case letters, digits, - and .")));
                }
                let state = match text("state")? {
                    "live" => PageState::Live,
                    "staged" => PageState::Staged,
                    "removed" => PageState::Removed,
                    other => return Err(Refusal::malformed(format!("the state {other:?} of a page is live, staged, paused or removed"))),
                };
                Body::Page { host, state }
            }
            "proxy" => {
                let object = value.get("limits").and_then(Json::as_obj).ok_or_else(|| Refusal::malformed("a proxy record has an object \"limits\""))?;
                if object.len() > MAX_SETTINGS {
                    return Err(Refusal::malformed(format!("a proxy record has at most {MAX_SETTINGS} settings")));
                }
                let mut limits: Vec<(String, u64)> = Vec::with_capacity(object.len());
                for (name, setting) in object {
                    let number = setting.as_int().ok_or_else(|| Refusal::malformed(format!("the setting {name:?} is a whole number")))?;
                    if limits.iter().any(|(seen, _)| seen == name) {
                        return Err(Refusal::malformed(format!("the setting {name:?} is there twice")));
                    }
                    limits.push((name.clone(), number));
                }
                Body::Proxy { limits }
            }
            "rollout" => {
                let host = host_of(text("host")?)?;
                let root = |name: &str| unhex::<32>(text(name).unwrap_or("")).ok_or_else(|| Refusal::malformed(format!("the member {name:?} of a rollout is a root: 64 hexadecimal digits")));
                let new = root("new")?;
                let old = match text("old")? {
                    "" => None,
                    _ => Some(root("old")?),
                };
                let percent = u8::try_from(int("percent")?).ok().filter(|percent| *percent <= 100).ok_or_else(|| Refusal::malformed("the share of a rollout is a whole number from 0 to 100"))?;
                if old == Some(new) {
                    return Err(Refusal::malformed("the new and the old version of a rollout are the same"));
                }
                if old.is_none() && percent != 100 {
                    return Err(Refusal::malformed("a rollout with no old version is at 100 percent: the first release of a site"));
                }
                Body::Rollout { host, new, old, percent }
            }
            "preview" => {
                let host = host_of(text("host")?)?;
                let list = value.get("grants").and_then(Json::as_arr).ok_or_else(|| Refusal::malformed("a preview record has a list \"grants\""))?;
                if list.len() > MAX_GRANTS {
                    return Err(Refusal::malformed(format!("a preview record has at most {MAX_GRANTS} grants")));
                }
                let mut grants = Vec::with_capacity(list.len());
                for item in list {
                    let members = item.as_obj().ok_or_else(|| Refusal::malformed("a grant is an object"))?;
                    if members.len() != 3 || members.iter().any(|(name, _)| !matches!(name.as_str(), "root" | "token" | "until")) {
                        return Err(Refusal::malformed("a grant has a root, a token and an end, and nothing else"));
                    }
                    let root = item.get("root").and_then(Json::as_str).and_then(unhex::<32>).ok_or_else(|| Refusal::malformed("the root of a grant is 64 hexadecimal digits"))?;
                    let token = item.get("token").and_then(Json::as_str).and_then(unhex::<HASH_BYTES>).ok_or_else(|| Refusal::malformed("the token of a grant is the hash of a token: 96 hexadecimal digits"))?;
                    let until = item.get("until").and_then(Json::as_int).ok_or_else(|| Refusal::malformed("the end of a grant is a whole number"))?;
                    if until < issued.saturating_add(MIN_GRANT_SECONDS) || until > issued.saturating_add(MAX_GRANT_SECONDS) {
                        return Err(Refusal::malformed(format!("a grant lasts from {MIN_GRANT_SECONDS} seconds (1 minute) to {MAX_GRANT_SECONDS} seconds (7 days)")));
                    }
                    grants.push(PreviewGrant { root, token, until });
                }
                Body::Preview { host, grants }
            }
            "pin" => {
                let host = host_of(text("host")?)?;
                let pinned = value.get("pinned").and_then(Json::as_bool).ok_or_else(|| Refusal::malformed("the record has no boolean \"pinned\""))?;
                Body::Pin { host, pinned }
            }
            "client" => {
                let host = host_of(text("host")?)?;
                let order = Order::of_word(text("switch")?).ok_or_else(|| Refusal::malformed("the switch of a client record is on, reload, off or clean"))?;
                Body::Client { host, order }
            }
            "approval" => {
                let host = host_of(text("host")?)?;
                let later = value.get("later").and_then(Json::as_bool).ok_or_else(|| Refusal::malformed("the record has no boolean \"later\""))?;
                let build = match (text("publisher")?, text("build")?) {
                    ("", "") if !later => None,
                    (publisher, root) => {
                        let id = |name: &str, digits: &str| unhex::<32>(digits).ok_or_else(|| Refusal::malformed(format!("the member {name:?} of an approval is 64 hexadecimal digits")));
                        Some(ApprovedBuild { publisher: id("publisher", publisher)?, root: id("build", root)?, later })
                    }
                };
                Body::Approval { host, build }
            }
            "ask-again" => {
                let host = host_of(text("host")?)?;
                let publisher = unhex::<32>(text("publisher")?).ok_or_else(|| Refusal::malformed("the publisher of the record is 64 hexadecimal digits"))?;
                Body::AskAgain { host, publisher }
            }
            "setup" => {
                let host = host_of(text("host")?)?;
                let what = Do::from_word(text("do")?).ok_or_else(|| Refusal::malformed("the member \"do\" of a setup record is setup or password"))?;
                let id = unhex::<16>(text("id")?).ok_or_else(|| Refusal::malformed("the number of a setup record is 32 hexadecimal digits"))?;
                let bytes = value.get("sealed").and_then(Json::as_arr).and_then(joined).ok_or_else(|| Refusal::malformed("the sealed order of a setup record is a list of hexadecimal digits"))?;
                Body::Setup { host, order: Sealed { what, id, bytes } }
            }
            other => return Err(Refusal::new("record-unsupported", format!("a record of kind {other:?}: this program reads page, proxy, rollout, preview, pin, approval, client, ask-again and setup"))),
        };
        let known: &[&str] = match body {
            Body::Page { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "state"],
            Body::Proxy { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "limits"],
            Body::Rollout { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "new", "old", "percent"],
            Body::Preview { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "grants"],
            Body::Pin { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "pinned"],
            Body::Client { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "switch"],
            Body::Approval { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "publisher", "build", "later"],
            Body::AskAgain { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "publisher"],
            Body::Setup { .. } => &["v", "kind", "proxy", "seq", "issued", "until", "host", "do", "id", "sealed"],
        };
        if let Some((name, _)) = members.iter().find(|(name, _)| !known.contains(&name.as_str())) {
            return Err(Refusal::malformed(format!("the record has a member {name:?} that its kind does not have")));
        }
        let record = Record { proxy, seq, issued, until, body };
        if record.to_line() != line {
            return Err(Refusal::malformed("the record is not written the one way a record is written (members in order, no space)"));
        }
        Ok(record)
    }
}

/// A record line and the signature after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub line: String,
    pub signature: String,
}

/// The text of a bundle.
#[must_use]
pub fn bundle_text(entries: &[Entry]) -> String {
    let mut out = format!("{BUNDLE_HEADER}\n");
    for entry in entries {
        out.push_str(&entry.line);
        out.push('\n');
        out.push_str("sig ");
        out.push_str(&entry.signature);
        out.push('\n');
    }
    out
}

/// Reads the text of a bundle into its entries. Nothing is checked of the signatures yet.
///
/// # Errors
///
/// `record-too-large` over a cap, `record-malformed` for a header that is none, a record with no signature, a signature
/// with no record, or a line that is neither.
pub fn parse_bundle(text: &str) -> Result<Vec<Entry>, Refusal> {
    if text.len() > MAX_BUNDLE_BYTES {
        return Err(Refusal::new("record-too-large", format!("a bundle is at most {MAX_BUNDLE_BYTES} bytes")));
    }
    let mut lines = text.lines();
    if lines.next() != Some(BUNDLE_HEADER) {
        return Err(Refusal::malformed(format!("a bundle starts with the line {BUNDLE_HEADER:?}")));
    }
    let mut entries = Vec::new();
    while let Some(line) = lines.next() {
        if entries.len() == MAX_RECORDS {
            return Err(Refusal::new("record-too-large", format!("a bundle has at most {MAX_RECORDS} records")));
        }
        if line.len() > MAX_RECORD_BYTES {
            return Err(Refusal::new("record-too-large", format!("a record is at most {MAX_RECORD_BYTES} bytes")));
        }
        if line.starts_with("sig ") || line.is_empty() {
            return Err(Refusal::malformed("a record line is expected here"));
        }
        let signature = lines.next().and_then(|next| next.strip_prefix("sig ")).ok_or_else(|| Refusal::malformed("every record is followed by one line \"sig HEX\""))?;
        if signature.len() > MAX_SIGNATURE_HEX {
            return Err(Refusal::new("record-too-large", format!("a signature is at most {MAX_SIGNATURE_HEX} hexadecimal digits")));
        }
        entries.push(Entry { line: line.to_string(), signature: signature.to_string() });
    }
    Ok(entries)
}

/// Signs a record with the control key.
///
/// # Errors
///
/// `record-signature` when the signature role refuses (the random source, the policy).
pub fn sign(keys: &SigningKeys, record: &Record, now: u64, rng: &mut dyn Rng) -> Result<Entry, Refusal> {
    let line = record.to_line();
    let set = sig::sign(&Policy::strongest().at(now), keys, DOMAIN, line.as_bytes(), rng).map_err(|error| Refusal::new("record-signature", format!("the record could not be signed: {error:?}")))?;
    Ok(Entry { line, signature: hex(&set.to_bytes()) })
}

/// Checks the signature of an entry against the owner's public key and reads the record.
///
/// # Errors
///
/// `record-signature` for a signature that is no signature set, is of a suite the policy does not take, or does not
/// verify; then the errors of [`Record::from_line`].
pub fn open(owner: &VerifyKeys, now: u64, entry: &Entry) -> Result<Record, Refusal> {
    let policy = Policy::strongest().at(now);
    let bytes = azlin_sdt::text::unhex_vec(&entry.signature).ok_or_else(|| Refusal::new("record-signature", "the signature is not hexadecimal text"))?;
    let set = SigSet::from_bytes(&bytes, &policy.limits).map_err(|_| Refusal::new("record-signature", "the signature is not a signature set"))?;
    if set.suite != owner.suite || !sig::verify(&policy, owner, DOMAIN, entry.line.as_bytes(), &set).is_verified() {
        return Err(Refusal::new("record-signature", "the signature does not verify against the owner key this proxy trusts"));
    }
    Record::from_line(&entry.line)
}

/// A new control key: its public half and its secret half. Suite 3 (Ed25519 and ML-DSA-87).
///
/// # Errors
///
/// `record-signature` when the random source fails.
pub fn generate_control_key(rng: &mut dyn Rng) -> Result<(VerifyKeys, SigningKeys), Refusal> {
    sig::sig_keygen(SUITE_STRONG_1024, rng).map_err(|error| Refusal::new("record-signature", format!("the control key could not be made: {error:?}")))
}

/// The text of the public key of the control key (what a proxy trusts).
#[must_use]
pub fn public_text(keys: &VerifyKeys) -> String {
    format!("{PUBLIC_HEADER}\nsuite {}\nkey {}\n", keys.suite.0, hex(&keys.to_bytes()))
}

/// Reads [`public_text`].
///
/// # Errors
///
/// `record-malformed` for a text that is none, `record-unsupported` for a suite the policy does not write.
pub fn public_from_text(text: &str) -> Result<VerifyKeys, Refusal> {
    let (suite, key) = two_lines(text, PUBLIC_HEADER, "suite", "key")?;
    let suite = suite_of(suite)?;
    let bytes = azlin_sdt::text::unhex_vec(key).ok_or_else(|| Refusal::malformed("the key is not hexadecimal text"))?;
    VerifyKeys::from_bytes(suite, &bytes).map_err(|_| Refusal::malformed("the key has not the size of a key of its suite"))
}

/// The text of the control key (secret). Zeroed when dropped.
#[must_use]
pub fn secret_text(keys: &SigningKeys) -> Zeroizing<String> {
    seed_text(SECRET_HEADER, keys)
}

/// The text of a signing key (secret) under its own first line, so that no key is taken for another one. Zeroed when dropped.
#[must_use]
pub fn seed_text(header: &str, keys: &SigningKeys) -> Zeroizing<String> {
    Zeroizing::new(format!("{header}\nsuite {}\nseed {}\n", keys.suite().0, hex(&keys.to_bytes())))
}

/// Reads [`secret_text`].
///
/// # Errors
///
/// As [`public_from_text`].
pub fn secret_from_text(text: &str) -> Result<SigningKeys, Refusal> {
    seed_from_text(SECRET_HEADER, text)
}

/// Reads [`seed_text`].
///
/// # Errors
///
/// As [`public_from_text`].
pub fn seed_from_text(header: &str, text: &str) -> Result<SigningKeys, Refusal> {
    let (suite, seed) = two_lines(text, header, "suite", "seed")?;
    let suite = suite_of(suite)?;
    let bytes = Zeroizing::new(azlin_sdt::text::unhex_vec(seed).ok_or_else(|| Refusal::malformed("the seed is not hexadecimal text"))?);
    SigningKeys::from_bytes(suite, &bytes).map_err(|_| Refusal::malformed("the seed has not the size of a key of its suite"))
}

fn suite_of(digits: &str) -> Result<azul_crypto::SuiteId, Refusal> {
    let number: u16 = digits.parse().map_err(|_| Refusal::malformed("the suite is a number"))?;
    let suite = azul_crypto::SuiteId(number);
    if suite != SUITE_STRONG_1024 {
        return Err(Refusal::new("record-unsupported", format!("the suite {number}: this program takes suite 3 for the control key")));
    }
    Ok(suite)
}

/// The two named lines after a header, and nothing else.
fn two_lines<'a>(text: &'a str, header: &str, first: &str, second: &str) -> Result<(&'a str, &'a str), Refusal> {
    let mut lines = text.lines();
    if lines.next() != Some(header) {
        return Err(Refusal::malformed(format!("the file starts with the line {header:?}")));
    }
    let mut value = |name: &str| -> Result<&'a str, Refusal> {
        lines.next().and_then(|line| line.strip_prefix(name)).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| Refusal::malformed(format!("the next line is \"{name} VALUE\"")))
    };
    let one = value(first)?;
    let two = value(second)?;
    if lines.next().is_some() {
        return Err(Refusal::malformed("the file has more lines than it should"));
    }
    Ok((one, two))
}

#[cfg(test)]
#[path = "records_test.rs"]
mod tests;
