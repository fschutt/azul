//! A server of a network that was off when a version was deployed takes it from a peer, so it does not stay behind until the next
//! deploy. Each server keeps the signed file of each version it took (`signed.sdt` beside the version, [`keep_signed`]). The
//! servers of a network ask each other, with the round of the proxy list ([`crate::proxylist::ListPuller`]):
//!
//! 1. `GET /.well-known/azproxy-peer/NETWORK/KEY/live`: which version of each site is live there.
//! 2. `GET /.well-known/azproxy-peer/NETWORK/KEY/file/HOST/VERSION`: the signed file of that live version.
//! 3. `GET .../releases` and `GET .../release/HOST`: what the owner released on the network ([`crate::released`]), so that a version that waits
//!    here for a rollout (the mode staged) is live when the owner made it live for the network.
//! 4. `GET .../sites` and `GET .../site/HOST`: which sites the owner put on the network ([`crate::netsite`]). A server that does not have one of
//!    them makes it and takes its live version.
//! 5. `GET .../deploys/HOST` and `GET .../build/HOST/ROOT`: the deploy keys of a site and the versions that they brought
//!    ([`crate::deploykey::share`]).
//! 6. `GET .../certificate/HOST`: the certificate of a site of the network with its key ([`crate::certshare`]), for a server that has none, or
//!    whose own ends soon.
//!
//! `KEY` is the public key of the server that asks, in hexadecimal. The server that answers takes the question only when the
//! fingerprint of `KEY` is a member of its signed list of `NETWORK` (signed by the owner) and the question comes from an address of
//! that member, and it seals the answer to `KEY`: only that member opens it. The member then takes the file as a push is taken
//! ([`crate::push::accept`]): the signature, and the publisher that the site is pinned to. A peer can hold a server back by not
//! answering, never give it a file that the owner's publisher did not sign. Only sites that the asking server has or that the owner put on the
//! network are taken, only a version newer than its live one, and never for a site that follows a link (it asks the link itself).
//!
//! That is what a server can do with its key by this way. What the servers of a network trust each other with besides is in
//! [`crate::peers`].

use std::{
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    text::{hex, unhex, unhex_vec},
    Suite,
};
use azul_crypto::Rng;
use azul_storage::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};

use crate::{
    certshare,
    deploykey::ticket::Signed,
    http,
    limits::Limits,
    netsite,
    proxylist::{self, Member, ProxyList},
    records::fingerprint,
    released,
    store::{is_version_name, Store},
};

/// The path under which a server answers its peers.
pub static PREFIX: &str = "/.well-known/azproxy-peer/";
/// The name of the signed file beside a version.
pub const SIGNED_FILE: &str = "signed.sdt";
/// The largest file that is handed to a peer (it is sealed in memory).
pub const MOST_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// The largest list of live versions.
pub const MOST_LIVE_BYTES: u64 = 256 * 1024;
/// The seconds a peer has to send a file.
pub const FILE_SECONDS: u64 = 300;
/// The seconds after which a peer is asked for no further file in one look: the other peers, and the list of the network, have their turn.
/// What is left comes with the next look.
pub const PEER_LOOK_SECONDS: u64 = 60;
/// A number that is another one at every look, also when the looks come every full minute.
fn turn(now: u64) -> usize {
    let hash = azul_crypto::hash::blake3_256(&now.to_be_bytes());
    usize::from(u16::from_be_bytes([hash[0], hash[1]]))
}

/// The bytes of the nonce of the seal.
const NONCE: usize = azlin_sdt::suite::NONCE_BYTES;

/// Keeps the signed file `file` beside the version folder `version` (`<version>/signed.sdt`), once. A copy that fails costs only
/// the catch-up of a peer, so it is not an error of the adoption.
pub fn keep_signed(file: &Path, version: &Path) {
    let target = version.join(SIGNED_FILE);
    if target.is_file() {
        return;
    }
    let part = version.join(format!("{SIGNED_FILE}.part"));
    if fs::copy(file, &part).is_ok() {
        let _ = fs::rename(&part, &target);
    }
    let _ = fs::remove_file(&part);
}

/// The live version of a site: its number and the folder name.
#[must_use]
pub fn live_of(site: &Store) -> Option<(u64, String)> {
    let dir = site.current().ok().flatten()?;
    let name = dir.file_name()?.to_str()?.to_string();
    if !is_version_name(&name) {
        return None;
    }
    Some((name.split_once('-')?.0.parse().ok()?, name))
}

/// Whether this server keeps the signed file of the version `version` of the owner already, live or not (a preview of a deploy key may have the
/// same number and is another one): a version that waits for a rollout (the mode staged) or that
/// was rolled back here is not asked for at every look.
fn keeps(site: &Store, version: u64) -> bool {
    let Ok(entries) = fs::read_dir(site.versions_dir()) else { return false };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| is_version_name(name)) else { return false };
        name.split_once('-').and_then(|(number, _)| number.parse::<u64>().ok()) == Some(version) && entry.path().join(SIGNED_FILE).is_file() && !crate::deploykey::take::is_of_key(&entry.path())
    })
}

/// The words that bind a seal to its network and question.
fn info(network: &str, question: &str) -> Vec<u8> {
    format!("azproxy-peer-1|{network}|{question}").into_bytes()
}

/// Seals `plain` to the public key `key`: the wrapped key, the nonce, the sealed bytes.
///
/// # Errors
///
/// The words of the crypto that refused.
pub fn seal(key: &[u8], network: &str, question: &str, plain: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, String> {
    seal_bound(key, &info(network, question), plain, rng)
}

/// [`seal`], bound to the words `bound`.
pub(crate) fn seal_bound(key: &[u8], bound: &[u8], plain: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, String> {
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

/// Opens what [`seal`] made for the secret `secret`.
///
/// # Errors
///
/// A short sentence: the bytes are too short, or they were not sealed to this key for this question.
pub fn open(secret: &[u8; azlin_sdt::suite::KEY_BYTES], network: &str, question: &str, bytes: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
    open_bound(secret, &info(network, question), bytes)
}

/// Opens what [`seal_bound`] made.
pub(crate) fn open_bound(secret: &[u8; azlin_sdt::suite::KEY_BYTES], bound: &[u8], bytes: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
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

/// A question of a peer, read from the path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub network: String,
    pub key: Vec<u8>,
    /// `live`, `file|HOST|VERSION`, `releases` or `release|HOST`.
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Live,
    File { host: String, version: u64 },
    /// The access settings, the sign-outs and the passkeys of a site ([`crate::visitor::share`]).
    Access { host: String },
    /// The sites with a release of the network, and when each was issued.
    Releases,
    /// The signed release of one site.
    Release { host: String },
    /// The sites with a word of the owner about a pause, and when each was issued.
    Pauses,
    /// That word for one site, signed ([`crate::pause`]).
    Pause { host: String },
    /// The deploy keys of a site and the tickets of their versions ([`crate::deploykey::share`]).
    Deploys { host: String },
    /// The package of one version of a deploy key, by its root.
    Build { host: String, root: String },
    /// The sites of the network, and when the owner signed each.
    Sites,
    /// The signed text of one of them.
    Site { host: String },
    /// The certificate of a site, with its key.
    Certificate { host: String },
}

impl What {
    fn words(&self) -> String {
        match self {
            What::Live => "live".to_string(),
            What::File { host, version } => format!("file|{host}|{version}"),
            What::Access { host } => format!("access|{host}"),
            What::Releases => "releases".to_string(),
            What::Release { host } => format!("release|{host}"),
            What::Pauses => "pauses".to_string(),
            What::Pause { host } => format!("pause|{host}"),
            What::Deploys { host } => format!("deploys|{host}"),
            What::Build { host, root } => format!("build|{host}|{root}"),
            What::Sites => "sites".to_string(),
            What::Site { host } => format!("site|{host}"),
            What::Certificate { host } => format!("certificate|{host}"),
        }
    }
}

/// The question in `path`, `None` when the path is not under [`PREFIX`] or is not a question.
#[must_use]
pub fn question(path: &str) -> Option<Question> {
    let rest = path.strip_prefix(PREFIX)?;
    let parts: Vec<&str> = rest.split('/').collect();
    let (network, key) = (parts.first()?, parts.get(1)?);
    if network.is_empty() || network.len() > 64 || !network.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    if key.len() != Suite::DEFAULT.slot_public_bytes() * 2 {
        return None;
    }
    let key = unhex_vec(key)?;
    let what = match &parts[2..] {
        ["live"] => What::Live,
        ["file", host, version] if crate::store::valid_site_name(host) => What::File { host: (*host).to_string(), version: version.parse().ok()? },
        ["access", host] if crate::store::valid_site_name(host) => What::Access { host: (*host).to_string() },
        ["releases"] => What::Releases,
        ["release", host] if crate::store::valid_site_name(host) => What::Release { host: (*host).to_string() },
        ["pauses"] => What::Pauses,
        ["pause", host] if crate::store::valid_site_name(host) => What::Pause { host: (*host).to_string() },
        ["deploys", host] if crate::store::valid_site_name(host) => What::Deploys { host: (*host).to_string() },
        ["build", host, root] if crate::store::valid_site_name(host) && unhex::<32>(root).is_some() => What::Build { host: (*host).to_string(), root: (*root).to_string() },
        ["sites"] => What::Sites,
        ["site", host] if crate::store::valid_site_name(host) => What::Site { host: (*host).to_string() },
        ["certificate", host] if crate::store::valid_site_name(host) => What::Certificate { host: (*host).to_string() },
        _ => return None,
    };
    Some(Question { network: (*network).to_string(), key, what })
}

/// The answer of the redirect listener to a peer: `None` when the path is no question of a peer; 403 for a key that is no member of
/// the network or an address that is not the member's; 404 for a site or a version this server does not hold live; else the sealed
/// answer.
pub fn answer(proxy: &Store, path: &str, client: Option<IpAddr>, rng: &mut dyn Rng, now: u64) -> Option<http::Response> {
    if !path.starts_with(PREFIX) {
        return None;
    }
    let Some(asked) = question(path) else { return Some(http::plain(404, "not found", now)) };
    let Ok(Some(list)) = proxylist::held(proxy.root(), &asked.network) else { return Some(http::plain(404, "not found", now)) };
    if !is_member_at(&list, &asked.key, client) {
        return Some(http::plain(403, "this key is not a server of this network at this address", now));
    }
    let plain = match &asked.what {
        What::Live => {
            let mut text = live_text(proxy, &fingerprint(&asked.key), now);
            if let Some(limits) = limits_of(proxy) {
                text.extend(proxy.site_names().iter().filter_map(|host| certshare::line(proxy, host, &asked.network, &limits)));
            }
            text.into_bytes()
        }
        What::File { host, version } => match signed_file(proxy, host, *version) {
            Some(bytes) => bytes,
            None => return Some(http::plain(404, "not found", now)),
        },
        What::Access { host } => match proxy.site(host).ok().and_then(|site| crate::visitor::share::export(&site, &fingerprint(&asked.key), now)) {
            Some(bytes) => bytes,
            None => return Some(http::plain(404, "not found", now)),
        },
        What::Releases => released::list_text(proxy, &asked.network).into_bytes(),
        // Only a release of the network that the question is about: a member of one network learns nothing of another one.
        What::Release { host } => match released::held(proxy.root(), host).filter(|release| release.network == asked.network).and_then(|_| released::held_text(proxy.root(), host)) {
            Some(text) => text.into_bytes(),
            None => return Some(http::plain(404, "not found", now)),
        },
        What::Pauses => crate::pause::list_text(proxy, &asked.network).into_bytes(),
        What::Pause { host } => match crate::pause::held_text(proxy.root(), &asked.network, host) {
            Some(text) => text.into_bytes(),
            None => return Some(http::plain(404, "not found", now)),
        },
        What::Deploys { host } => match proxy.site(host).ok().and_then(|site| crate::deploykey::share::export(&site, &fingerprint(&asked.key), now)) {
            Some(bytes) => bytes,
            None => return Some(http::plain(404, "not found", now)),
        },
        What::Build { host, root } => match proxy.site(host).ok().and_then(|site| crate::deploykey::share::package(&site, &fingerprint(&asked.key), &unhex(root)?, now)) {
            Some(bytes) => bytes,
            None => return Some(http::plain(404, "not found", now)),
        },
        What::Sites => netsite::list_text(proxy, &asked.network).into_bytes(),
        What::Site { host } => match netsite::held_text(proxy.root(), &asked.network, host) {
            Ok(Some(text)) => text.into_bytes(),
            // one that cannot be read is said by the look of this server
            Ok(None) | Err(_) => return Some(http::plain(404, "not found", now)),
        },
        What::Certificate { host } => {
            let own = proxy.bridge_public().ok().and_then(|key| { let id = fingerprint(&key); list.members.iter().find(|member| member.id == id).cloned() });
            match limits_of(proxy).and_then(|limits| certshare::export(proxy, host, &asked.network, own.as_ref(), &limits, now)) {
                // It is wiped after it was sealed.
                Some(bytes) => return Some(match certshare::signed(proxy, &asked.network, host, &asked.key, &bytes, rng, now) {
                    Ok(bytes) => sealed(&asked, &bytes, rng, now),
                    Err(failure) => http::plain(500, &failure.message, now),
                }),
                None => return Some(http::plain(404, "not found", now)),
            }
        }
    };
    Some(sealed(&asked, &plain, rng, now))
}

/// The settings of this server; `None` when they cannot be read. It names and hands out no certificate then.
fn limits_of(proxy: &Store) -> Option<Limits> {
    let mut limits = Limits::default();
    crate::control::load_limits(proxy, &mut limits).ok()?;
    Some(limits)
}

/// The answer that only the server that asked opens.
fn sealed(asked: &Question, plain: &[u8], rng: &mut dyn Rng, now: u64) -> http::Response {
    match seal(&asked.key, &asked.network, &asked.what.words(), plain, rng) {
        Ok(sealed) => http::bytes(200, sealed, now),
        Err(why) => http::plain(500, &format!("the answer could not be sealed: {why}"), now),
    }
}

/// Whether `key` is a member of `list` (not this server is checked by the caller) and `client` is one of its addresses.
fn is_member_at(list: &ProxyList, key: &[u8], client: Option<IpAddr>) -> bool {
    let id = fingerprint(key);
    list.members.iter().any(|member| member.id == id && client.is_some_and(|ip| member.addresses.contains(&ip)))
}

/// `HOST VERSION` for each site with a live version whose signed file is kept, one line each, and `access HOST DIGEST` for each site with
/// access settings that are for the server `asker` too, `closed HOST` for one whose settings do not name that server, and
/// `deploys HOST DIGEST` for each with deploy keys (a server that does not know them reads no version in such a line and goes on). While a version of a deploy key is live, `HOST VERSION` is the last one of the owner: the other one is signed by the
/// key, and what the owner let comes before it.
#[must_use]
pub fn live_text(proxy: &Store, asker: &str, now: u64) -> String {
    let mut text = String::new();
    for host in proxy.site_names() {
        let Ok(site) = proxy.site(&host) else { continue };
        if let Some(bytes) = crate::visitor::share::export(&site, asker, now) {
            text.push_str(&format!("access {host} {}\n", crate::visitor::share::digest(&bytes)));
        } else if !matches!(crate::visitor::access::held_text(&site), Ok(None)) {
            text.push_str(&format!("closed {host}\n"));
        }
        if let Some(bytes) = crate::deploykey::share::export(&site, asker, now) {
            text.push_str(&format!("deploys {host} {}\n", crate::deploykey::share::digest(&bytes)));
        }
        let Some((version, name)) = crate::deploykey::take::of_owner(&site) else { continue };
        if site.versions_dir().join(&name).join(SIGNED_FILE).is_file() {
            text.push_str(&format!("{host} {version}\n"));
        }
    }
    text
}

/// The signed file of the version `version` of `host`, when it is the one that is offered and is kept, and not too big.
fn signed_file(proxy: &Store, host: &str, version: u64) -> Option<Vec<u8>> {
    let site = proxy.site(host).ok()?;
    let (offered, name) = crate::deploykey::take::of_owner(&site)?;
    if offered != version {
        return None;
    }
    let path = site.versions_dir().join(name).join(SIGNED_FILE);
    if fs::metadata(&path).ok()?.len() > MOST_FILE_BYTES {
        return None;
    }
    fs::read(path).ok()
}

/// The address of a question to a peer at `address` and `port` (its redirect listener).
#[must_use]
pub fn peer_url(address: IpAddr, port: Option<u16>, question: &Question) -> String {
    let what = match &question.what {
        What::Live => "live".to_string(),
        What::File { host, version } => format!("file/{host}/{version}"),
        What::Access { host } => format!("access/{host}"),
        What::Releases => "releases".to_string(),
        What::Release { host } => format!("release/{host}"),
        What::Pauses => "pauses".to_string(),
        What::Pause { host } => format!("pause/{host}"),
        What::Deploys { host } => format!("deploys/{host}"),
        What::Build { host, root } => format!("build/{host}/{root}"),
        What::Sites => "sites".to_string(),
        What::Site { host } => format!("site/{host}"),
        What::Certificate { host } => format!("certificate/{host}"),
    };
    format!("{}{PREFIX}{}/{}/{what}", proxylist::peer_base(address, port), question.network, hex(&question.key))
}

/// The catch-up of one server: asks its peers and takes what is newer.
pub struct CatchUp<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    pub transport: &'a dyn Transport,
}

/// What came of a file that a peer was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Came {
    Taken,
    Refused,
    Nothing,
}

/// A version that was refused is asked for again after this many seconds: what stood against it (no app runner, no room, no approval) may be
/// gone then, and a large file is not sent every minute until that.
const REFUSED_SECONDS: u64 = 6 * 3600;

/// The most lines of a peer that are read for certificates.
const MOST_SITES_TOLD: usize = 4 * netsite::MOST;

fn refused_file(site: &Store) -> PathBuf {
    site.state_dir().join("peer-refused")
}

fn note_refused(site: &Store, version: u64, now: u64) {
    // The owner may have taken the site away while the file came: no folder is made for it again.
    if !site.state_dir().is_dir() {
        return;
    }
    // A note that cannot be written costs only that the file is sent again.
    let _ = azdrive_cli::tools::perm::write_file(&refused_file(site), format!("{version} {now}\n").as_bytes(), 0o600, true);
}

fn was_refused(site: &Store, version: u64, now: u64) -> bool {
    let text = fs::read_to_string(refused_file(site)).unwrap_or_default();
    let Some((seen, at)) = text.trim().split_once(' ') else { return false };
    seen.parse() == Ok(version) && at.parse::<u64>().is_ok_and(|at| now.abs_diff(at) < REFUSED_SECONDS)
}

/// What a peer said in one look.
struct Heard<'a> {
    network: &'a str,
    peer: &'a Member,
    address: IpAddr,
    /// The lines of its answer, the site whose turn it is first.
    told: Vec<String>,
    /// The sites whose settings it named and did not hand over: nothing else of them is taken from it in this look, and from no other server
    /// as long as this one has no settings of them.
    shut: Vec<String>,
}

impl CatchUp<'_> {
    #[allow(clippy::too_many_arguments)]
    fn ask(&self, address: IpAddr, port: Option<u16>, question: &Question, secret: &[u8; azlin_sdt::suite::KEY_BYTES], max: u64, seconds: u64) -> Option<zeroize::Zeroizing<Vec<u8>>> {
        let call = HttpCall {
            method: Method::Get,
            url: peer_url(address, port, question),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(seconds)), answer: ExpectedBody::Stream { max } },
        };
        let reply = self.transport.send(&call).ok()?;
        if reply.status != 200 || reply.body.len() as u64 > max.saturating_add(4096) {
            return None;
        }
        open(secret, &question.network, &question.what.words(), &reply.body).ok()
    }

    /// One round: for each network, each peer, the live versions; a site this server holds (and does not follow a link for) whose
    /// live version there is newer is taken from that peer. One line for each version taken and each one refused.
    #[must_use]
    pub fn look(&self, now: u64) -> Vec<String> {
        self.look_and_tell(now, &mut |_| {})
    }

    /// [`CatchUp::look`], which tells `spoke` each site of which another server said what it knows of its deploy keys.
    #[must_use]
    pub fn look_and_tell(&self, now: u64, spoke: &mut dyn FnMut(&str)) -> Vec<String> {
        let mut lines = Vec::new();
        let Ok(key) = self.store.bridge_key() else { return lines };
        let Ok(public) = key.announced_public() else { return lines };
        let own = fingerprint(&public);
        let mut done: Vec<String> = Vec::new();
        // The sites of which a release was taken in this look.
        let mut released: Vec<String> = Vec::new();
        let lists: Vec<ProxyList> = proxylist::networks(self.store.root()).iter().filter_map(|network| proxylist::held(self.store.root(), network).ok().flatten()).collect();
        // First the words of all peers: who may see a site, and what the owner released. A peer that a stranger took over can hold back a version that
        // the owner withdrew; the others name the later release, and it holds before the first file is fetched or shown.
        let mut heard: Vec<Heard<'_>> = Vec::new();
        // The sites that a server says are for some visitors only.
        let mut closed: Vec<String> = Vec::new();
        for list in &lists {
            let network = &list.network;
            'peers: for peer in list.members.iter().filter(|member| member.id != own) {
                let live = Question { network: network.clone(), key: public.clone(), what: What::Live };
                let Some((address, text)) = peer.addresses.iter().find_map(|address| self.ask(*address, peer.port, &live, &key.slot_secret, MOST_LIVE_BYTES, proxylist::PEER_SECONDS).map(|text| (*address, text))) else { continue };
                let text = String::from_utf8_lossy(&text).to_string();
                let mut settings: Vec<&str> = Vec::new();
                // The sites whose settings this peer names and did not hand over: nothing else of them is taken from it in this look.
                let mut shut: Vec<&str> = Vec::new();
                let since = Instant::now();
                // Each look begins at another site, so that a large one whose file never comes in time does not keep its turn from the rest.
                let mut told: Vec<&str> = text.lines().collect();
                let sites = told.len().max(1);
                told.rotate_left(turn(now) % sites);
                lines.extend(self.sites(&live, peer, address, &key.slot_secret, since, now));
                closed.extend(told.iter().filter_map(|line| line.strip_prefix("closed ").or_else(|| line.strip_prefix("access ")?.split(' ').next())).map(str::to_string));
                // Who may see a site is asked before its versions, for all sites: a version is not shown before the rule that closes it.
                for line in &told {
                    let Some((host, digest)) = line.strip_prefix("access ").and_then(|rest| rest.split_once(' ')) else { continue };
                    if settings.contains(&host) {
                        continue;
                    }
                    if since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                        lines.push(format!("{} took over {PEER_LOOK_SECONDS} seconds: the rest waits for the next look", peer.name));
                        continue 'peers;
                    }
                    settings.push(host);
                    match self.access(network, &public, &key.slot_secret, peer, address, host, digest, now) {
                        Ok(said) => lines.extend(said),
                        Err(why) => {
                            lines.push(format!("{why}. Its versions are not taken from {} until that works: they could be for some visitors only", peer.name));
                            shut.push(host);
                        }
                    }
                }
                lines.extend(self.pauses(&live, peer, address, &key.slot_secret, now));
                lines.extend(self.releases(&live, peer, address, &key.slot_secret, &shut, since, now, &mut released));
                let (told, shut) = (told.into_iter().map(str::to_string).collect(), shut.into_iter().map(str::to_string).collect());
                heard.push(Heard { network, peer, address, told, shut });
            }
        }
        lines.extend(released::settle_all(self.store));
        let unsettled: Vec<&String> = heard.iter().flat_map(|told| &told.shut).filter(|host| self.store.site(host).is_ok_and(|site| matches!(crate::visitor::access::held_text(&site), Ok(None)))).collect();
        lines.extend(netsite::settle_all(self.store, self.limits, now));
        // Which keys are good is asked of all peers before the first file as well: a key that was stopped is over before a large file has come. And
        // after the releases of all: a version that waited here and was let live and taken back meanwhile does not go live.
        let mut wanted: Vec<Vec<Signed>> = Vec::new();
        for Heard { network, peer, address, told, shut } in &heard {
            let live = Question { network: (*network).to_string(), key: public.clone(), what: What::Live };
            let shut: Vec<&str> = shut.iter().chain(unsettled.iter().copied()).map(String::as_str).collect();
            wanted.push(self.deploy_lists(&live, peer, *address, &key.slot_secret, &own, told, &shut, now, spoke, &mut lines));
        }
        lines.extend(self.firsts(&heard, &closed, &key.slot_secret, &public, &mut done, now));
        lines.extend(self.certificates(&heard, &key.slot_secret, &public, now));
        for Heard { network, peer, address, told, shut } in &heard {
            // Each site once for each peer, whether its file came or not, so that a peer cannot hold this loop with one name said often.
            let mut asked: Vec<&str> = Vec::new();
            let since = Instant::now();
            for line in told.iter().map(String::as_str) {
                let Some((host, version)) = line.split_once(' ') else { continue };
                let Ok(version) = version.parse::<u64>() else { continue };
                if asked.contains(&host) || shut.iter().any(|name| name == host) || unsettled.iter().any(|name| *name == host) {
                    continue;
                }
                if done.iter().any(|seen| seen == host) || !self.store.site_names().iter().any(|name| name == host) {
                    continue;
                }
                let Ok(site) = self.store.site(host) else { continue };
                if site.place().is_ok() || live_of(&site).is_some_and(|(have, _)| have >= version) || keeps(&site, version) || netsite::waits_for_first(&site) || was_refused(&site, version, now) {
                    continue;
                }
                // A peer brings new versions of a site, never the first word on whose site it is.
                asked.push(host);
                let Ok(Some(pinned)) = crate::status::load_publisher(&site) else {
                    lines.push(format!("{host}: version {version} of {} is not taken: no publisher is pinned to this site yet", peer.name));
                    continue;
                };
                if since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                    lines.push(format!("{} took over {PEER_LOOK_SECONDS} seconds: its other versions wait for the next look", peer.name));
                    break;
                }
                let (came, line) = self.fetch(network, peer, *address, &key.slot_secret, &public, &site, host, version, pinned, now);
                if came != Came::Nothing {
                    done.push(host.to_string());
                }
                lines.push(line);
            }
            // After each peer, so that a slow one does not hold up what the one before it brought.
            lines.extend(released::settle_all(self.store));
        }
        // After the versions of the owner from all peers, and what he released of them: the ones of the keys are held against his newest one.
        for (Heard { network, peer, address, .. }, wanted) in heard.iter().zip(&wanted) {
            let live = Question { network: (*network).to_string(), key: public.clone(), what: What::Live };
            lines.extend(self.deploy_versions(&live, peer, *address, &key.slot_secret, wanted, Instant::now(), now));
        }
        lines.extend(released::settle_all(self.store));
        lines.extend(released.iter().filter_map(|host| released::waits(self.store, host)));
        lines
    }

    /// Asks a peer that answered the question `live` which sites the owner put on the network, and takes the texts that are newer than the ones
    /// held here. What they say is done at once: who may see a site is asked after it, before any file.
    fn sites(&self, live: &Question, peer: &Member, address: IpAddr, secret: &[u8; azlin_sdt::suite::KEY_BYTES], since: Instant, now: u64) -> Vec<String> {
        let of = |what: What| Question { network: live.network.clone(), key: live.key.clone(), what };
        let Some(text) = self.ask(address, peer.port, &of(What::Sites), secret, MOST_LIVE_BYTES, proxylist::PEER_SECONDS) else { return Vec::new() };
        let text = String::from_utf8_lossy(&text).to_string();
        let mut lines = Vec::new();
        let mut asked: Vec<&str> = Vec::new();
        let mut refused: Vec<String> = Vec::new();
        for line in text.lines().take(netsite::MOST) {
            let Some((host, issued)) = line.split_once(' ') else { continue };
            let Ok(issued) = issued.parse::<u64>() else { continue };
            if asked.contains(&host) || !crate::store::valid_site_name(host) {
                continue;
            }
            match netsite::is_wanted(self.store.root(), &live.network, host, issued) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(failure) => {
                    lines.extend(netsite::say_once(self.store, host, format!("{host}: the word of the network is not followed: {}", failure.message)));
                    continue;
                }
            }
            if since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                lines.push(format!("{} took over {PEER_LOOK_SECONDS} seconds: its other sites wait for the next look", peer.name));
                break;
            }
            asked.push(host);
            let Some(bytes) = self.ask(address, peer.port, &of(What::Site { host: host.to_string() }), secret, released::MAX_RELEASE_BYTES as u64, proxylist::PEER_SECONDS) else { continue };
            let taken = String::from_utf8(bytes.to_vec()).map_err(|_| "it is not text".to_string()).and_then(|text| netsite::accept(self.store, &text, now).map_err(|failure| failure.message));
            match taken {
                Ok(netsite::Taken::Same(_)) => {}
                Ok(taken) => lines.push(format!("{}, from {}", taken.line(), peer.name)),
                Err(why) => refused.push(format!("{host}: {why}")),
            }
        }
        if let Some(first) = refused.first() {
            lines.push(format!("sites of {} that are refused: {}. {first}", peer.name, refused.len()));
        }
        lines.extend(netsite::settle_all(self.store, self.limits, now));
        lines
    }

    /// The first version of each site that is new here: the highest one that a server shows, or the next one when that does not come. A server that
    /// a stranger took over must not bring a new server an old version while the others show a newer one.
    fn firsts(&self, heard: &[Heard<'_>], closed: &[String], secret: &[u8; azlin_sdt::suite::KEY_BYTES], public: &[u8], done: &mut Vec<String>, now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        let mut waiting: Vec<(&str, u64, &Heard<'_>)> = Vec::new();
        for told in heard {
            let mut seen: Vec<&str> = Vec::new();
            for line in &told.told {
                let Some((host, version)) = line.split_once(' ') else { continue };
                let Ok(version) = version.parse::<u64>() else { continue };
                if seen.contains(&host) || told.shut.iter().any(|name| name == host) || !self.store.site(host).is_ok_and(|site| netsite::waits_for_first(&site) && !keeps(&site, version) && !was_refused(&site, version, now)) {
                    continue;
                }
                seen.push(host);
                waiting.push((host, version, told));
            }
        }
        waiting.sort_by(|left, right| right.1.cmp(&left.1));
        // Each server has its own time: one that names a high version and sends it slowly holds up nobody but itself.
        let mut spent: Vec<(&str, Duration)> = Vec::new();
        for (host, version, told) in waiting {
            if done.iter().any(|name| name == host) {
                continue;
            }
            if let Some(why) = netsite::not_yet(self.store, host, closed.iter().any(|name| name == host)) {
                lines.extend(netsite::say_once(self.store, host, why));
                continue;
            }
            let peer = told.peer.id.as_str();
            if spent.iter().filter(|(id, _)| *id == peer).map(|(_, time)| *time).sum::<Duration>() > Duration::from_secs(PEER_LOOK_SECONDS) {
                lines.push(format!("{host}: {} took over {PEER_LOOK_SECONDS} seconds: this site waits for the next look, or for another server", told.peer.name));
                continue;
            }
            let Ok(site) = self.store.site(host) else { continue };
            let Ok(Some(pinned)) = crate::status::load_publisher(&site) else { continue };
            let since = Instant::now();
            let (came, line) = self.fetch(told.network, told.peer, told.address, secret, public, &site, host, version, pinned, now);
            spent.push((peer, since.elapsed()));
            lines.push(line);
            if came == Came::Taken {
                done.push(host.to_string());
                lines.extend(netsite::settle(self.store, self.limits, host, now).unwrap_or_else(|failure| Some(format!("{host}: {}", failure.message))));
            }
        }
        lines
    }

    /// Asks a peer for the file of one version and takes it. The line for the log says what came of it.
    #[allow(clippy::too_many_arguments)]
    fn fetch(&self, network: &str, peer: &Member, address: IpAddr, secret: &[u8; azlin_sdt::suite::KEY_BYTES], public: &[u8], site: &Store, host: &str, version: u64, publisher: [u8; 32], now: u64) -> (Came, String) {
        let file = Question { network: network.to_string(), key: public.to_vec(), what: What::File { host: host.to_string(), version } };
        let max = MOST_FILE_BYTES.min(self.limits.sdt.container_bytes);
        let Some(bytes) = self.ask(address, peer.port, &file, secret, max, FILE_SECONDS) else {
            return (Came::Nothing, format!("{host}: version {version} of {} did not come", peer.name));
        };
        match self.take(site, &bytes, publisher, now) {
            Ok(words) => (Came::Taken, format!("{host}: version {version} taken from {} ({words})", peer.name)),
            Err(failure) => {
                note_refused(site, version, now);
                (Came::Refused, format!("{host}: version {version} of {} refused: {}", peer.name, failure.message))
            }
        }
    }

    /// The certificates that this server lacks, or that end later on another one: from the server whose certificate ends last.
    fn certificates(&self, heard: &[Heard<'_>], secret: &[u8; azlin_sdt::suite::KEY_BYTES], public: &[u8], now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        let mut offers: Vec<(&str, u64, &Heard<'_>)> = heard.iter().flat_map(|told| told.told.iter().take(MOST_SITES_TOLD).filter_map(|line| certshare::read_line(line)).filter(|(host, digest, end)| crate::store::valid_site_name(host) && certshare::wants(self.store, host, told.network, digest, *end, now)).map(move |(host, _, end)| (host, end, told))).collect();
        offers.sort_by(|left, right| right.1.cmp(&left.1));
        let mut done: Vec<&str> = Vec::new();
        let since = Instant::now();
        for (host, _, told) in offers {
            if done.contains(&host) || since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                continue;
            }
            let question = Question { network: told.network.to_string(), key: public.to_vec(), what: What::Certificate { host: host.to_string() } };
            let Some(bytes) = self.ask(told.address, told.peer.port, &question, secret, certshare::most_bytes(self.limits), proxylist::PEER_SECONDS) else { continue };
            match certshare::opened(&bytes, &told.peer.link, told.network, host, public, now).and_then(|bytes| certshare::take(self.store, host, told.network, bytes, self.limits, now)) {
                Ok(shared) => {
                    done.push(host);
                    match shared {
                        certshare::Shared::Taken(line) => lines.push(format!("{line}, from {}", told.peer.name)),
                        certshare::Shared::OursIsAsGood => {}
                    }
                }
                // The next server that has one is asked.
                Err(failure) => lines.extend(netsite::say_once(self.store, host, format!("{host}: the certificate of {} is refused: {}", told.peer.name, failure.message))),
            }
        }
        lines
    }

    /// Asks a peer for the pauses it knows of, and takes those that were said after the ones held here.
    fn pauses(&self, live: &Question, peer: &Member, address: IpAddr, secret: &[u8; azlin_sdt::suite::KEY_BYTES], now: u64) -> Vec<String> {
        let of = |what: What| Question { network: live.network.clone(), key: live.key.clone(), what };
        let Some(text) = self.ask(address, peer.port, &of(What::Pauses), secret, MOST_LIVE_BYTES, proxylist::PEER_SECONDS) else { return Vec::new() };
        let (text, here, since) = (String::from_utf8_lossy(&text).to_string(), self.store.site_names(), Instant::now());
        let mut lines = Vec::new();
        let mut asked: Vec<&str> = Vec::new();
        for (host, issued) in text.lines().take(released::MOST_RELEASES).filter_map(|line| line.split_once(' ')) {
            let Ok(issued) = issued.parse::<u64>() else { continue };
            let old = issued < released::marks(self.store.root(), host).take;
            if old || asked.contains(&host) || !here.iter().any(|name| name == host) || crate::pause::held(self.store.root(), &live.network, host).is_some_and(|held| held.issued >= issued) {
                continue;
            }
            if since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                break;
            }
            asked.push(host);
            let Some(bytes) = self.ask(address, peer.port, &of(What::Pause { host: host.to_string() }), secret, crate::pause::MAX_BYTES as u64, proxylist::PEER_SECONDS) else { continue };
            match String::from_utf8(bytes.to_vec()).map_err(|_| "it is not text".to_string()).and_then(|text| crate::pause::accept(self.store, &text, now).map_err(|failure| failure.message)) {
                Ok(Some(pause)) => lines.push(format!("{}, heard from {}", crate::pause::line(&pause), peer.name)),
                Ok(None) => {}
                Err(why) => lines.push(format!("{host}: the pause that {} names is refused: {why}", peer.name)),
            }
        }
        lines
    }

    /// Asks a peer that answered the question `live` for the releases it holds, and takes those that are newer than the ones held here. Each site
    /// once, and nothing more when the time of the peer is over.
    #[allow(clippy::too_many_arguments)]
    fn releases(&self, live: &Question, peer: &Member, address: IpAddr, secret: &[u8; azlin_sdt::suite::KEY_BYTES], shut: &[&str], since: Instant, now: u64, released: &mut Vec<String>) -> Vec<String> {
        let of = |what: What| Question { network: live.network.clone(), key: live.key.clone(), what };
        let Some(text) = self.ask(address, peer.port, &of(What::Releases), secret, MOST_LIVE_BYTES, proxylist::PEER_SECONDS) else { return Vec::new() };
        let text = String::from_utf8_lossy(&text).to_string();
        let here = self.store.site_names();
        let mut lines = Vec::new();
        let mut asked: Vec<&str> = Vec::new();
        // One line for all that is refused, whatever the peer sends.
        let mut refused: Vec<String> = Vec::new();
        for line in text.lines().take(released::MOST_RELEASES) {
            let Some((host, issued, database)) = released::read_line(line) else { continue };
            // One that is too old to be taken is not asked for at every look.
            let over = now > issued.saturating_add(self.limits.record_days.saturating_mul(86_400));
            if over || asked.contains(&host) || shut.contains(&host) || !here.iter().any(|name| name == host) {
                continue;
            }
            if issued < released::marks(self.store.root(), host).take || released::held(self.store.root(), host).is_some_and(|held| held.issued >= issued) {
                self.note_database(host, issued, database, &mut lines);
                continue;
            }
            if since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                lines.push(format!("{} took over {PEER_LOOK_SECONDS} seconds: its other releases wait for the next look", peer.name));
                break;
            }
            asked.push(host);
            let Some(bytes) = self.ask(address, peer.port, &of(What::Release { host: host.to_string() }), secret, released::MAX_RELEASE_BYTES as u64, proxylist::PEER_SECONDS) else { continue };
            let taken = String::from_utf8(bytes.to_vec()).map_err(|_| "it is not text".to_string()).and_then(|text| released::accept(self.store, &text, now, self.limits.record_days).map_err(|failure| failure.message));
            self.note_database(host, issued, database, &mut lines);
            match taken {
                // it named a later one and handed over the one that is here: nothing to say, whatever it names in the next look
                Ok(released::Taken::Same(_)) => {}
                Ok(taken) => {
                    lines.push(format!("{}, from {}", taken.line(), peer.name));
                    released.push(taken.release().host.clone());
                }
                Err(why) => refused.push(format!("{host}: {why}")),
            }
        }
        if let Some(first) = refused.first() {
            lines.push(format!("releases of {} that are refused: {}. {first}", peer.name, refused.len()));
        }
        lines
    }

    /// Remembers what a peer says about the database of `host` beside its release.
    fn note_database(&self, host: &str, issued: u64, database: released::Database, lines: &mut Vec<String>) {
        match database {
            released::Database::OnAFile => {}
            released::Database::NotOnAFile => {
                if let Err(failure) = released::note_address(self.store, host, issued) {
                    lines.push(format!("{host}: that its database is at an address was not kept: {}", failure.message));
                }
            }
        }
    }

    /// Asks a peer for the deploy keys of the sites where it holds something else than this server, and takes the newer lists. Gives the tickets of
    /// the versions that the peer has. Each site once.
    #[allow(clippy::too_many_arguments)]
    fn deploy_lists(&self, live: &Question, peer: &Member, address: IpAddr, secret: &[u8; azlin_sdt::suite::KEY_BYTES], own: &str, told: &[String], shut: &[&str], now: u64, spoke: &mut dyn FnMut(&str), lines: &mut Vec<String>) -> Vec<Signed> {
        let since = Instant::now();
        let here = self.store.site_names();
        let mut asked: Vec<&str> = Vec::new();
        let mut tickets = Vec::new();
        for line in told {
            let Some((host, digest)) = line.strip_prefix("deploys ").and_then(|rest| rest.split_once(' ')) else { continue };
            if asked.contains(&host) || shut.contains(&host) || !here.iter().any(|name| name == host) {
                continue;
            }
            let Ok(site) = self.store.site(host) else { continue };
            asked.push(host);
            if crate::deploykey::share::export(&site, own, now).is_some_and(|ours| crate::deploykey::share::digest(&ours) == digest) {
                spoke(host);
                continue;
            }
            if since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                lines.push(format!("{} took over {PEER_LOOK_SECONDS} seconds: its other deploy keys wait for the next look", peer.name));
                break;
            }
            let question = Question { network: live.network.clone(), key: live.key.clone(), what: What::Deploys { host: host.to_string() } };
            let Some(bytes) = self.ask(address, peer.port, &question, secret, crate::deploykey::share::MOST_BYTES, FILE_SECONDS) else { continue };
            match crate::deploykey::share::take(self.store, host, &bytes, self.limits, now) {
                Ok((said, found)) => {
                    spoke(host);
                    lines.extend(said.into_iter().map(|line| format!("{line} (from {})", peer.name)));
                    tickets.extend(found);
                }
                Err(failure) => lines.push(format!("deploy keys of {host}: what {} gave is refused: {}", peer.name, failure.message)),
            }
        }
        tickets
    }

    /// Fetches from a peer the versions of deploy keys that this server wants.
    #[allow(clippy::too_many_arguments)]
    fn deploy_versions(&self, live: &Question, peer: &Member, address: IpAddr, secret: &[u8; azlin_sdt::suite::KEY_BYTES], tickets: &[Signed], since: Instant, now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        for signed in tickets {
            let (host, version) = (signed.ticket.site.as_str(), signed.ticket.version);
            let Ok(site) = self.store.site(host) else { continue };
            match crate::deploykey::share::wants(&site, signed, now) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(failure) => {
                    lines.push(format!("{host}: the versions of deploy keys are not looked at: {}", failure.message));
                    continue;
                }
            }
            if since.elapsed() > Duration::from_secs(PEER_LOOK_SECONDS) {
                lines.push(format!("{} took over {PEER_LOOK_SECONDS} seconds: its other versions of deploy keys wait for the next look", peer.name));
                break;
            }
            if let Err(failure) = crate::deploykey::share::fits(&site, signed, self.limits, now) {
                lines.push(format!("{host}: version {version} of {}, uploaded with a deploy key, is not fetched: {}", peer.name, failure.message));
                continue;
            }
            let max = signed.ticket.bytes.min(MOST_FILE_BYTES).min(self.limits.sdt.container_bytes);
            let build = What::Build { host: host.to_string(), root: hex(&signed.ticket.build) };
            let question = Question { network: live.network.clone(), key: live.key.clone(), what: build };
            let Some(bytes) = self.ask(address, peer.port, &question, secret, max.saturating_add(4096), FILE_SECONDS) else {
                lines.push(format!("{host}: version {version} of {}, uploaded with a deploy key, did not come", peer.name));
                continue;
            };
            lines.push(match crate::deploykey::share::take_package(&site, &bytes, signed, self.limits, now) {
                Ok(words) => format!("{host}: from {}, uploaded with a deploy key: {words}", peer.name),
                Err(failure) => format!("{host}: version {version} of {}, uploaded with a deploy key, is refused: {}", peer.name, failure.message),
            });
        }
        lines
    }

    /// Asks a peer for the access settings, sign-outs and passkeys of a site when its digest is not the one of this server. The error is a line
    /// for the log: this server does not know who may see the site by the word of that peer.
    #[allow(clippy::too_many_arguments)]
    fn access(&self, network: &str, public: &[u8], secret: &[u8; azlin_sdt::suite::KEY_BYTES], peer: &proxylist::Member, address: IpAddr, host: &str, digest: &str, now: u64) -> Result<Vec<String>, String> {
        if !self.store.site_names().iter().any(|name| name == host) {
            return Ok(Vec::new());
        }
        let ours = self.store.site(host).ok().and_then(|site| crate::visitor::share::export(&site, &fingerprint(public), now)).map(|bytes| crate::visitor::share::digest(&bytes));
        if ours.as_deref() == Some(digest) {
            return Ok(Vec::new());
        }
        let question = Question { network: network.to_string(), key: public.to_vec(), what: What::Access { host: host.to_string() } };
        let Some(bytes) = self.ask(address, peer.port, &question, secret, crate::visitor::share::MOST_BYTES, FILE_SECONDS) else {
            return Err(format!("access of {host}: {} did not answer", peer.name));
        };
        match crate::visitor::share::take(self.store, host, &bytes, now) {
            Ok(taken) => Ok(taken.into_iter().map(|line| format!("{line} (from {})", peer.name)).collect()),
            Err(failure) => Err(format!("access of {host}: what {} gave is refused: {}", peer.name, failure.message)),
        }
    }

    /// Takes the bytes of a signed file into the site as a push is taken, when the site is still the one that the file was asked for. The folder
    /// of the site is never made here: it is gone when the owner removed the site while the peer was sending.
    fn take(&self, site: &Store, bytes: &[u8], publisher: [u8; 32], now: u64) -> Result<String, Failure> {
        if !site.root().is_dir() {
            return Err(Failure::new(exit::REFUSED, "site-gone", "the site was taken away while the file was on its way"));
        }
        let path: PathBuf = site.incoming_dir().join(format!("catchup-{}.sdt", std::process::id()));
        if !site.incoming_dir().is_dir() {
            fs::create_dir(site.incoming_dir()).map_err(|error| Failure::io(&site.incoming_dir().display().to_string(), &error))?;
        }
        fs::write(&path, bytes).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
        // In the mode auto a version is live as soon as it is taken, and a server that a stranger took over still has the one that went.
        let gone = site.site_name().and_then(|host| released::held(self.store.root(), &host)).filter(|release| release.percent == 0).map(|release| release.new);
        let auto = || crate::plan::Plan::load(site).is_ok_and(|plan| plan.mode == crate::plan::Mode::Auto);
        let taken = if gone.is_some() && auto() && crate::push::root_of(&path, self.limits) == gone {
            Err(Failure::new(exit::REFUSED, "taken-back", "the owner took this version back"))
        } else {
            crate::push::accept_from_peer(site, self.limits, now, &path, publisher)
        };
        let _ = fs::remove_file(&path);
        taken.map(|accepted| crate::push::describe(&accepted))
    }
}

#[cfg(test)]
#[path = "catchup_test.rs"]
mod tests;
