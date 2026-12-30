//! A site that the owner paused: every server of the network answers its visitors with a short page and 503 until he lets it go on. His word
//! is one small signed text for each site and network, like a release ([`crate::released`]), so a server that was off hears it from the
//! others and does not go on showing a site that is paused.
//!
//! ```text
//! azproxy-pause 1
//! network main
//! origin <the id of the network, 32 hexadecimal digits>
//! site pages.example.org
//! paused yes
//! issued 1800000000
//! sig HEX
//! ```
//!
//! * The signature is the one of the control key, over every byte before the line `sig`, with the domain [`DOMAIN`]. Who hands the text on
//!   does not matter: a server that a stranger took over can hold it back and never make one.
//! * A server keeps the one that was issued last for each network (`<state>/pauses/NETWORK/HOST.txt`; the latest of them counts), also
//!   before it has the site: a new server gets the word before the first version, so it never shows a paused site for a moment.
//! * Neither a pause nor its end gets old: a server that was off for months hears of both. An old text that somebody kept takes nothing
//!   back, because the later one counts, and every server hands on the last one.
//! * It says nothing about versions: a deploy, a share and the mode of the site go on under a pause and are there when it ends.
//!
//! What stays open: the preview links of the owner ([`crate::rollout::turned_away`] asks here) and the uploads with a deploy key.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex, unhex_vec};
use azul_crypto::{
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, Rng,
};

use crate::{
    control,
    records::{Refusal, MAX_SIGNATURE_HEX, MAX_SKEW_SECONDS},
    serverlist::{self, Origin, ServerList},
    store::{valid_site_name, Store},
};

/// The first line of the text.
pub const HEADER: &str = "azproxy-pause 1";
/// The domain of the signature: a signature of a pause is no signature of a release, a list, a record or a file.
pub const DOMAIN: &str = "azproxy-pause-1";
/// The most bytes of the text with its signature.
pub const MAX_BYTES: usize = 40 * 1024;
/// The seconds after which a visitor's browser or a search engine may ask again.
pub const RETRY_SECONDS: u64 = 600;
/// Says that a 503 is the page of a pause and no fault of the server: a browser that keeps the site (`sw.js`) shows it then as well, and not what it kept.
pub const PAUSED_HEADER: &str = "Azl-Paused";

/// Whether a site is paused on the servers of a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pause {
    pub network: String,
    /// The id of the network ([`crate::serverlist::ServerList::origin`]): the name alone does not say which one is meant.
    pub origin: Origin,
    pub host: String,
    pub paused: bool,
    /// Seconds since 1970 when the owner signed it, or one second after the one before it, when the clock was ahead then.
    pub issued: u64,
}

fn malformed(text: impl Into<String>) -> Refusal {
    Refusal::new("pause-malformed", text)
}

impl Pause {
    /// The text that is signed: everything before the line `sig`.
    #[must_use]
    pub fn body(&self) -> String {
        format!("{HEADER}\nnetwork {}\norigin {}\nsite {}\npaused {}\nissued {}\n", self.network, hex(&self.origin), self.host, if self.paused { "yes" } else { "no" }, self.issued)
    }

    /// Reads a body. Nothing is checked of a signature here.
    ///
    /// # Errors
    ///
    /// `pause-malformed` for a text that is not exactly this shape.
    pub fn parse_body(text: &str) -> Result<Pause, Refusal> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err(malformed(format!("a pause starts with the line {HEADER:?}")));
        }
        let mut field = |name: &str| -> Result<&str, Refusal> { lines.next().and_then(|line| line.strip_prefix(name)).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| malformed(format!("the next line of a pause is {name:?}"))) };
        let network = field("network")?.to_string();
        let origin = unhex::<16>(field("origin")?).ok_or_else(|| malformed("the id of a network is 32 hexadecimal digits"))?;
        let host = field("site")?.to_string();
        let paused = match field("paused")? {
            "yes" => true,
            "no" => false,
            _ => return Err(malformed("a site is paused: yes or no")),
        };
        let issued = field("issued")?.parse::<u64>().map_err(|_| malformed("the time of signing is a whole number"))?;
        if !crate::home::valid_name(&network) || !valid_site_name(&host) {
            return Err(malformed(format!("{network:?} and {host:?} do not name a network and a site")));
        }
        let pause = Pause { network, origin, host, paused, issued };
        // The one way to write it: a number with a zero in front or a line more is refused.
        if pause.body() != text {
            return Err(malformed("the pause is not written the one way a pause is written"));
        }
        Ok(pause)
    }
}

/// The pause signed: its body and the line `sig HEX`.
///
/// # Errors
///
/// `pause-signature` when the signature role refuses (the random source, the policy).
pub fn sign(pause: &Pause, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<String, Refusal> {
    let body = pause.body();
    let set = sig::sign(&Policy::strongest().at(now), keys, DOMAIN, body.as_bytes(), rng).map_err(|error| Refusal::new("pause-signature", format!("the pause could not be signed: {error:?}")))?;
    Ok(format!("{body}sig {}\n", hex(&set.to_bytes())))
}

fn split_signed(text: &str) -> Result<(&str, &str), Refusal> {
    if text.len() > MAX_BYTES {
        return Err(malformed(format!("a pause is at most {MAX_BYTES} bytes")));
    }
    let trimmed = text.strip_suffix('\n').ok_or_else(|| malformed("a pause ends with a line break"))?;
    let at = trimmed.rfind('\n').map_or(0, |at| at + 1);
    let signature = trimmed[at..].strip_prefix("sig ").filter(|hex| !hex.is_empty() && hex.len() <= MAX_SIGNATURE_HEX).ok_or_else(|| malformed("the last line of a pause is \"sig HEX\""))?;
    Ok((&text[..at], signature))
}

/// Checks the signature against the owner key, then reads the text.
///
/// # Errors
///
/// `pause-signature` for a signature that does not verify, `pause-future` for a text dated more than a day ahead of `now`, and the refusals
/// of [`Pause::parse_body`].
pub fn open(owner: &VerifyKeys, text: &str, now: u64) -> Result<Pause, Refusal> {
    let (body, signature) = split_signed(text)?;
    let policy = Policy::strongest().at(now);
    let wrong = || Refusal::new("pause-signature", "the signature does not verify against the owner key this server trusts");
    let set = unhex_vec(signature).and_then(|bytes| SigSet::from_bytes(&bytes, &policy.limits).ok()).ok_or_else(wrong)?;
    if set.suite != owner.suite || !sig::verify(&policy, owner, DOMAIN, body.as_bytes(), &set).is_verified() {
        return Err(wrong());
    }
    let pause = Pause::parse_body(body)?;
    if pause.issued > now.saturating_add(MAX_SKEW_SECONDS) {
        return Err(Refusal::new("pause-future", format!("the pause is dated {} seconds ahead of the clock of this server (the most is {MAX_SKEW_SECONDS})", pause.issued - now)));
    }
    Ok(pause)
}

fn dir(root: &Path) -> PathBuf {
    root.join("pauses")
}

fn file(root: &Path, network: &str, host: &str) -> Option<PathBuf> {
    (crate::home::valid_name(network) && valid_site_name(host)).then(|| dir(root).join(network).join(format!("{host}.txt")))
}

/// The names in a folder; none when it is not there. A folder that cannot be read is said in the log: until it can, the sites in it are
/// served as if nobody had paused them.
fn names(folder: &Path) -> Vec<String> {
    let read = std::fs::read_dir(folder).and_then(|entries| entries.map(|entry| entry.map(|entry| entry.file_name())).collect::<std::io::Result<Vec<_>>>());
    match read {
        Ok(names) => names.into_iter().filter_map(|name| name.into_string().ok()).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            // Not `eprintln!`: it panics when nobody reads the standard error any more, and a panic ends the service.
            // drop: a log that nobody reads has no other place to say it
            let _ = writeln!(std::io::stderr(), "azproxy: the paused sites in {} cannot be read: {error}", folder.display());
            Vec::new()
        }
    }
}

/// The networks of which the server holds a word.
fn networks(root: &Path) -> Vec<String> {
    names(&dir(root))
}

/// Whether any site of this server is paused.
#[must_use]
pub fn any(root: &Path) -> bool {
    networks(root).iter().any(|network| {
        names(&dir(root).join(network)).iter().filter_map(|name| name.strip_suffix(".txt")).any(|host| since(root, host).is_some())
    })
}

/// The signed text that the server holds for `host` in `network`.
#[must_use]
pub fn held_text(root: &Path, network: &str, host: &str) -> Option<String> {
    String::from_utf8(perm::read_capped(&file(root, network, host)?, MAX_BYTES as u64).ok()?).ok()
}

/// [`held`], when it is a word about the network of `list` and not about another one with the same name.
#[must_use]
pub fn held_in(root: &Path, list: &ServerList, host: &str) -> Option<Pause> {
    held(root, &list.network, host).filter(|pause| list.is_of(&pause.network, &pause.origin))
}

/// What the server holds for `host` in `network` (the signature was checked when it was taken).
#[must_use]
pub fn held(root: &Path, network: &str, host: &str) -> Option<Pause> {
    let text = held_text(root, network, host)?;
    Pause::parse_body(split_signed(&text).ok()?.0).ok()
}

/// Since when `host` is paused here; `None` for a site that is shown.
#[must_use]
pub fn since(root: &Path, host: &str) -> Option<u64> {
    networks(root).iter().filter_map(|network| held(root, network, host)).max_by_key(|pause| (pause.issued, pause.paused)).filter(|pause| pause.paused).map(|pause| pause.issued)
}

/// `HOST ISSUED` for each text of the network of `list` that is held here, one line each, at most [`crate::released::MOST_RELEASES`].
#[must_use]
pub fn list_text(proxy: &Store, list: &ServerList) -> String {
    let of_network = proxy.site_names().iter().filter_map(|host| held_in(proxy.root(), list, host)).take(crate::released::MOST_RELEASES).map(|pause| format!("{} {}\n", pause.host, pause.issued)).collect::<Vec<_>>();
    of_network.concat()
}

/// Checks a signed text and keeps it when it was issued after the one that is held. Read, compared and written under a lock. `None`: it is the
/// one that is held already.
///
/// # Errors
///
/// A refusal (2) for a server that trusts no owner key, a text that does not verify, one of a network this server is no member of, one older
/// than the one held (`pause-older`); an IO failure (74).
pub fn accept(store: &Store, text: &str, now: u64) -> Result<Option<Pause>, Failure> {
    let refused = |code: &'static str, words: String| Failure::new(exit::REFUSED, code, words);
    let owner = control::read_trusted(store)?.ok_or_else(|| refused("no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner".to_string()))?;
    let pause = open(&owner, text, now).map_err(|refusal| Failure::new(exit::REFUSED, refusal.code, refusal.text))?;
    serverlist::has_to_be_in(store, &pause.network, &pause.origin, "pause-network")?;
    // A site that was taken away and comes back is a new one: no word from before counts for it.
    if pause.issued < crate::released::marks(store.root(), &pause.host).take {
        return Err(refused("pause-older", format!("the pause of {} is not taken: the site was taken away after it", pause.host)));
    }
    let path = file(store.root(), &pause.network, &pause.host).ok_or_else(|| refused("pause-malformed", "it names no network and no site".to_string()))?;
    perm::make_private_dir(&dir(store.root()))?;
    perm::make_private_dir(&dir(store.root()).join(&pause.network))?;
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    // The word about another network with this name gives way: the two were signed on different computers, and their times say nothing.
    if let Some(before) = held(store.root(), &pause.network, &pause.host).filter(|before| before.origin == pause.origin) {
        if before == pause {
            return Ok(None);
        }
        // Two different words of one second: neither can be told to be the last one, and the site stays as it is.
        if before.issued >= pause.issued {
            return Err(refused("pause-older", format!("the pause of {} is not taken: this server holds a later word, dated {}", pause.host, before.issued)));
        }
    }
    perm::write_file(&path, text.as_bytes(), 0o600, true)?;
    let change = crate::changes::Change { who: &crate::changes::owner(&owner), what: crate::changes::what::PAUSE, site: &pause.host, name: if pause.paused { "on" } else { "off" }, more: &format!("signed {}", crate::http::http_date(pause.issued)) };
    crate::changes::note_or_say(store.proxy_root(), now, &change);
    Ok(Some(pause))
}

/// The site was taken away: its pause goes with it.
///
/// # Errors
///
/// An IO failure (74).
pub fn forget(store: &Store, host: &str) -> Result<(), Failure> {
    for path in networks(store.root()).iter().filter_map(|network| file(store.root(), network, host)) {
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(Failure::io(&path.display().to_string(), &error)),
            _ => {}
        }
    }
    Ok(())
}

/// Whether visitors of a site get the page of a pause: the host is paused, or another host that its live version names, because that is the
/// same site under another name.
#[must_use]
pub fn holds(root: &Path, host: &str, site: Option<&crate::site::Site>) -> bool {
    let named = site.and_then(|site| site.meta.as_ref()).map(|meta| meta.site.hosts.as_slice()).unwrap_or_default();
    since(root, host).is_some() || named.iter().any(|name| name != host && since(root, name).is_some())
}

/// What a visitor of a paused site gets.
#[cfg(feature = "server")]
pub struct TurnedAway {
    pub page: crate::http::Response,
    /// The request is for the door of the deploy keys: that one may take it, and nothing behind it.
    pub may_upload: bool,
}

/// The answer for a visitor of a paused site, before anything else looks at the request: the sockets, the memory, the sign-in, the database,
/// the functions and the app come after it. `None` for a site that is shown, for whoever holds an open preview link of the owner
/// ([`crate::rollout::turned_away`] was asked before), and for an upload with a deploy key.
#[cfg(feature = "server")]
#[must_use]
pub fn turned_away(head: &[u8], mode: &crate::server::Mode, sites: &crate::sites::Sites, server_name: Option<&str>, now: u64) -> Option<TurnedAway> {
    // Nearly every request ends here.
    if matches!(mode, crate::server::Mode::Redirect { .. }) || !sites.has_paused() {
        return None;
    }
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split('\n').map(str::trim_end);
    let mut words = lines.next()?.split(' ');
    let (method, target) = (words.next()?, words.next().unwrap_or(""));
    let named = lines.filter_map(|line| line.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case("host"));
    let host = named.and_then(|(_, value)| value.split(':').next()).map(|host| host.trim().to_ascii_lowercase());
    let shared = match mode {
        crate::server::Mode::Tls { .. } => sites.get(server_name?)?,
        _ => match sites.route_plain(host.as_deref()) {
            crate::sites::Route::Site(shared) => shared,
            _ => return None,
        },
    };
    if !shared.is_paused() {
        return None;
    }
    let may_upload = target.split('?').next() == Some(crate::deploykey::PATH);
    let extras = crate::http::extras(head);
    let query = target.split('#').next().and_then(|target| target.split_once('?')).map(|(_, query)| query);
    if crate::rollout::has_open_preview(&shared, query, extras.cookie.as_deref(), now) {
        return None;
    }
    let language = text.split('\n').skip(1).filter_map(|line| line.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case("accept-language")).map(|(_, value)| value.trim());
    Some(TurnedAway { page: page(language, method == "HEAD", now), may_upload })
}

/// What a new server hears of a site before anything of it goes there: paused, shown, or nothing when nobody ever paused it. `last` is the word
/// that this computer signed last: its end of a pause goes along too, so that no older text counts there. `says` is a server that calls the
/// site paused. What a server says is never signed: it may be broken into, so a pause that this computer does not know waits for the owner.
///
/// # Errors
///
/// `pause-unknown` for a pause that only a server knows.
pub fn to_bring(last: Option<&Pause>, says: Option<&str>, network: &str, host: &str) -> Result<Option<bool>, Failure> {
    match (last, says) {
        (Some(word), _) => Ok(Some(word.paused)),
        (None, None) => Ok(None),
        (None, Some(server)) => Err(Failure::new(exit::REFUSED, "pause-unknown", format!("{server} says that {host} is paused, and this computer did not pause it. Say it here first: azproxy site pause {host} --network {network}, or site go-on"))),
    }
}

/// The line of `azproxy apply` and of the log.
#[must_use]
pub fn line(pause: &Pause) -> String {
    if pause.paused { format!("{} is paused: visitors get a short page and 503", pause.host) } else { format!("{} goes on", pause.host) }
}

static ENGLISH: [&str; 2] = ["Back soon", "This website is taking a break. Please try again later."];
static GERMAN: [&str; 2] = ["Gleich wieder da", "Diese Website macht gerade eine Pause. Bitte versuchen Sie es später noch einmal."];

/// The page of a paused site, whatever was asked for: 503, not to be kept by anybody.
#[must_use]
pub fn page(accept_language: Option<&str>, head_only: bool, now: u64) -> crate::http::Response {
    let first = accept_language.unwrap_or("").split([',', ';', '-']).next().unwrap_or("").trim();
    let (language, [title, text]) = if first.eq_ignore_ascii_case("de") { ("de", &GERMAN) } else { ("en", &ENGLISH) };
    let page = format!("<!doctype html><html lang=\"{language}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title}</title><style>body{{font:1.1rem/1.5 system-ui,sans-serif;max-width:34rem;margin:18vh auto;padding:0 1.5rem}}h1{{font-size:1.5rem}}</style></head><body><h1>{title}</h1><p>{text}</p></body></html>");
    let mut response = crate::http::html(503, page.into_bytes(), now);
    response.headers.push(("Retry-After", RETRY_SECONDS.to_string()));
    response.headers.push((PAUSED_HEADER, "1".to_string()));
    crate::http::never_stored(&mut response);
    response.send_body = !head_only;
    response
}

#[cfg(feature = "install")]
pub use owner::{last, tell};

#[cfg(feature = "install")]
mod owner {
    use std::io::Write;

    use azdrive_cli::tools::{
        exit::{self, Failure},
        perm,
    };
    use azul_crypto::Rng;
    use azworkspace_core::ssh::SshTransport;

    use super::{sign, Pause, MAX_BYTES, MAX_SKEW_SECONDS};
    use crate::{
        home::Home,
        outcome::{self, Answers},
    };

    fn note(home: &Home, network: &str, host: &str) -> std::path::PathBuf {
        home.dir().join("pauses").join(network).join(format!("{host}.txt"))
    }

    /// The word about `host` in `network` that this computer signed last.
    #[must_use]
    pub fn last(home: &Home, network: &str, host: &str) -> Option<Pause> {
        let bytes = perm::read_capped(&note(home, network, host), MAX_BYTES as u64).ok()?;
        Pause::parse_body(&String::from_utf8(bytes).ok()?).ok()
    }

    /// Signs the word of the owner about `host` and gives it to `servers`, one after the other. A server that does not take it hears it
    /// from the others when it is back.
    ///
    /// Its time is after the one of the word before it that this computer signed, also when the clock was ahead then.
    ///
    /// # Errors
    ///
    /// A failure when it cannot be signed or written down.
    #[allow(clippy::too_many_arguments)]
    pub fn tell(ssh: &dyn SshTransport, home: &Home, network: &str, host: &str, paused: bool, servers: &[String], now: u64, rng: &mut dyn Rng) -> Result<Answers<()>, Failure> {
        let keys = home.control_keys(false)?;
        let origin = crate::serverlist::origin_of(home, network)?;
        let path = note(home, network, host);
        let before = last(home, network, host).map(|pause| pause.issued);
        let issued = before.filter(|before| *before <= now.saturating_add(MAX_SKEW_SECONDS)).map_or(now, |before| now.max(before.saturating_add(1)));
        let pause = Pause { network: network.to_string(), origin, host: host.to_string(), paused, issued };
        let text = sign(&pause, &keys.keys, now, rng).map_err(|refusal| Failure::new(exit::FAILED, refusal.code, refusal.text))?;
        perm::make_private_dir(&home.dir().join("pauses"))?;
        perm::make_private_dir(&home.dir().join("pauses").join(network))?;
        perm::write_file(&path, pause.body().as_bytes(), 0o600, true)?;
        Ok(Answers::ask(servers, |name| {
            let (mut said, mut quiet): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
            outcome::of(crate::issue::deliver(ssh, home, name, &text, false, rng, &mut said as &mut dyn Write, &mut quiet).map(|_| ()))
        }))
    }
}

#[cfg(test)]
#[path = "pause_test.rs"]
mod tests;
