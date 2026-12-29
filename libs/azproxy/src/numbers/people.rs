//! What a visitor is counted by, which requests are robots, and which names of pages and other sites may be kept.
//!
//! A visitor is a hash of the network address and the name of the browser, made with the key of the day and the site ([`super::key`]). The
//! key is on no disk and gone after the day, so nobody can ask the numbers later whether an address was there, also not the owner of the
//! server. The same visitor on two sites, or on two days, gives two hashes that have nothing in common.

use std::net::IpAddr;

use azlin_metrics::tally::{
    sketch::{mark, Mark},
    top::NAME_BYTES,
};
use azul_crypto::kdf;

use super::key::SiteKey;

/// The most bytes of the name of a browser that are looked at.
const AGENT_BYTES: usize = 512;

/// A visitor of one site and one day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    /// What the visitor does to the registers.
    pub mark: Mark,
    /// Tells the networks apart that asked for one page, in memory only. The browser is not in it: one computer has as many names of browsers
    /// as it likes, and could bring a page over the border alone.
    pub tag: u32,
    pub robot: bool,
}

/// The part of an address that stands for a visitor: the whole of an IPv4 address, the network (64 bits) of an IPv6 address, because the
/// rest changes by itself.
fn part_of(address: IpAddr) -> ([u8; 9], usize) {
    let mut out = [0u8; 9];
    match address.to_canonical() {
        IpAddr::V4(v4) => {
            out[0] = 4;
            out[1..5].copy_from_slice(&v4.octets());
            (out, 5)
        }
        IpAddr::V6(v6) => {
            out[0] = 6;
            out[1..].copy_from_slice(&v6.octets()[..8]);
            (out, 9)
        }
    }
}

/// The visitor at `address` with the browser `agent`; `None` when the hash cannot be made.
#[must_use]
pub fn face(key: &SiteKey, address: IpAddr, agent: &str) -> Option<Face> {
    let (part, length) = part_of(address);
    let agent = &agent.as_bytes()[..agent.len().min(AGENT_BYTES)];
    let mut words = Vec::with_capacity(length + agent.len());
    // The first byte says how long the address is, so no address and browser can be taken for another pair.
    words.extend_from_slice(&part[..length]);
    words.extend_from_slice(agent);
    let hash = kdf::mac(&key.key[..], &words).ok()?;
    // For IPv6 48 bits: a line at home has many networks of 64 bits.
    let mut place = vec![0u8];
    place.extend_from_slice(&part[..length.min(7)]);
    let tag = kdf::mac(&key.key[..], &place).ok()?;
    Some(Face { mark: mark(u64::from_be_bytes(*hash.first_chunk::<8>()?)), tag: u32::from_be_bytes(*tag.first_chunk::<4>()?), robot: is_robot(agent) })
}

/// Words in the names of programs that read pages by themselves and call themselves a browser at the start of their name.
static ROBOT_WORDS: [&[u8]; 16] = [b"bot", b"crawl", b"spider", b"slurp", b"headless", b"lighthouse", b"preview", b"monitor", b"scan", b"archiver", b"fetcher", b"validator", b"facebookexternalhit", b"pagespeed", b"python", b"+http"];

/// Whether a request comes from a program that is no browser. Every browser calls itself `Mozilla/` (or `Opera/`); a program that takes such
/// a name and hides what it is counts as a person, and nobody can tell from the outside.
#[must_use]
pub fn is_robot(agent: &[u8]) -> bool {
    if !agent.starts_with(b"Mozilla/") && !agent.starts_with(b"Opera/") {
        return true;
    }
    let lower = agent.to_ascii_lowercase();
    // CUBOT makes phones.
    let is_phone = lower.windows(5).any(|five| five == b"cubot");
    ROBOT_WORDS.iter().any(|word| !(is_phone && *word == b"bot") && lower.windows(word.len()).any(|part| part == *word))
}

/// [`is_robot`] for a browser as it came: no more than the first bytes are looked at, as for the hash.
#[must_use]
pub fn is_robot_of(agent: &str) -> bool {
    is_robot(&agent.as_bytes()[..agent.len().min(AGENT_BYTES)])
}

/// Whether an answer is a page that a person opens, and no picture, script or answer for a program. An answer without a type (a 304) is told
/// by its path.
#[must_use]
pub fn is_page(get: bool, status: u16, kind: Option<&str>, path: &str) -> bool {
    if !get || !matches!(status, 200 | 304) || path.starts_with("/_azl/") || path.starts_with("/.well-known/") {
        return false;
    }
    match kind {
        Some(kind) => kind.split(';').next().is_some_and(|kind| matches!(kind.trim().to_ascii_lowercase().as_str(), "text/html" | "application/xhtml+xml")),
        None => {
            let last = path.rsplit('/').next().unwrap_or("");
            !last.contains('.') || [".html", ".htm", ".php", ".xhtml"].iter().any(|end| last.ends_with(end))
        }
    }
}

/// Whether a part of a path looks made for one person or one case: a key, a telephone number, an address of a mail. The rule that at least
/// three visitors must have opened a page does not help there: the programs that check mails open every link in them.
pub(crate) fn is_personal(part: &str) -> bool {
    let lower = part.to_ascii_lowercase();
    if part.contains('@') || lower.contains("%40") {
        return true;
    }
    let digits = |text: &str| text.bytes().filter(u8::is_ascii_digit).count();
    let letters = |text: &str| text.bytes().filter(u8::is_ascii_alphabetic).count();
    // A UUID, or a hash with marks between its groups.
    let plain: String = lower.chars().filter(|c| !matches!(c, '-' | '_')).collect();
    if plain.len() >= 32 && plain.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return true;
    }
    // A number in groups (a telephone, a card, `RE-2024-00123`), and a key whose alphabet has the marks in it (URL-safe base64).
    let whole: String = part.chars().filter(|c| !matches!(c, '-' | '_' | '.' | '=' | '~' | ',' | '+' | ':' | ' ')).collect();
    if digits(&whole) >= 9 && letters(&whole) <= 3 || is_scrambled(part, whole.len()) {
        return true;
    }
    lower.split(['-', '_', '.', '=', '~', ',', '+', ':']).any(|word| digits(word) >= 9 && letters(word) == 0 || word.len() >= 16 && digits(word) >= 2 && letters(word) >= 2 || word.len() >= 40)
}

/// Whether a text of `length` letters and digits changes between small letters, capitals and digits as often as a random one and not as words.
fn is_scrambled(part: &str, length: usize) -> bool {
    let changes = part.as_bytes().windows(2).filter(|two| two[0].is_ascii_lowercase() && two[1].is_ascii_uppercase() || two[0].is_ascii_alphabetic() && two[1].is_ascii_digit() || two[0].is_ascii_digit() && two[1].is_ascii_alphabetic()).count();
    length >= 10 && changes * 4 >= length || length >= 16 && changes * 6 >= length
}

/// The words in a path after which a person, a case, a key or what somebody searched for is named, however short it is.
static BEFORE_ONE: [&str; 43] = [
    "account", "activate", "bestellung", "bestellungen", "buchung", "claim", "confirm", "customer", "customers", "einladung", "gutschein", "i", "invite", "invitation", "invoice", "invoices", "join", "konto", "kunde", "kunden", "member", "members",
    "order", "orders", "profil", "profile", "rechnung", "rechnungen", "reset", "s", "search", "share", "suche", "teilen", "ticket", "tickets", "token", "u", "unsubscribe", "user", "users", "verify", "voucher",
];

/// The most bytes of a path that are looked at.
const PATH_BYTES: usize = 4 * NAME_BYTES;

/// The query of an address that several visitors asked for, as the owner may see it: with `*` for a value that looks made for one person.
pub fn query_name(query: &str) -> String {
    let part = |part: &str| match part.split_once('=') {
        Some((name, value)) if is_personal(value) || BEFORE_ONE.iter().any(|word| name.eq_ignore_ascii_case(word)) => format!("{name}=*"),
        Some(_) => part.to_string(),
        None if is_personal(part) => "*".to_string(),
        None => part.to_string(),
    };
    query.split('&').map(part).collect::<Vec<_>>().join("&")
}

/// The name of a page as it may be kept: the path without what follows a `;`, and with `*` for every part that looks made for one person.
/// `None` for a path that is too long.
#[must_use]
pub fn page_name(path: &str) -> Option<String> {
    let path = path.split(['?', '#', ';']).next().unwrap_or("");
    if !path.starts_with('/') || path.len() > PATH_BYTES || path.chars().any(char::is_control) {
        return None;
    }
    let mut name = String::with_capacity(path.len());
    let mut is_named = false;
    for (at, part) in path.split('/').enumerate() {
        if at > 0 {
            name.push('/');
        }
        name.push_str(if !part.is_empty() && (is_named || is_personal(part)) { "*" } else { part });
        is_named = BEFORE_ONE.iter().any(|word| part.eq_ignore_ascii_case(word));
    }
    Some(name).filter(|name| name.len() <= NAME_BYTES)
}

/// The site a visitor came from: the host of the `Referer` header, never its path or its question. `None` for a page of the site itself, for
/// an address in numbers and for a name inside a house network, which would name a person's own machine.
#[must_use]
pub fn came_from(referrer: &str, own: &str) -> Option<String> {
    let rest = referrer.strip_prefix("https://").or_else(|| referrer.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // A name and a password in front of the host are nobody's business.
    let host = authority.rsplit('@').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    let bare = |host: &str| host.strip_prefix("www.").unwrap_or(host).to_string();
    let is_name = host.len() <= 100 && host.contains('.') && host.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.')) && host.rsplit('.').next().is_some_and(|last| last.bytes().any(|byte| byte.is_ascii_alphabetic()));
    let is_inside = [".local", ".lan", ".internal", ".home", ".localhost", ".corp", ".home.arpa", ".in-addr.arpa", ".ip6.arpa", ".fritz.box", ".intranet", ".intern", ".intra", ".private", ".localdomain", ".ts.net", ".nip.io", ".sslip.io"].iter().any(|end| host.ends_with(end));
    let is_personal_host = host.split('.').any(is_personal);
    (is_name && !is_inside && !is_personal_host && bare(&host) != bare(own)).then_some(host)
}

#[cfg(test)]
#[path = "people_test.rs"]
mod tests;
