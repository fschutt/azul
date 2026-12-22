//! Whether the domain of a mail's sender stands behind the mail.
//!
//! [`check`] looks at a mail once, when it arrives. A signature of the sender's domain over the mail (DKIM, RFC 6376 and
//! 8463), checked here with the key out of that domain's DNS, says that the domain sent it ([`Vouch::Sent`]). The key is
//! asked of this computer's own DNS servers (`azlin-dns`).
//!
//! It says nothing about the person, and nothing about whether the domain is the one somebody means: `paypa1.com` signs
//! its mail as well.
//!
//! What the header `Authentication-Results` says is never taken for a yes. A forger writes that line himself; on a server
//! that writes none, or in a mailbox whose mail was copied from another one, it stands where the true one would, and
//! twenty mails of his make it look like the habit of the server. Nor does the server say what the signature covers. A no
//! of the account's own server is believed ([`Vouch::Denied`]): nobody forges a line against himself.
//!
//! Never call this when a mail is opened. The sender chooses the names that are looked up, so a lookup then would tell
//! him that the mail is being read.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use azul_crypto::{
    compat::{ed25519_verify_strict, sha256, Rs256Key},
    hash::sha256_parts,
};
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::head::{Head, Sender};

/// The most signatures of a mail that are looked at, and the most of them that are checked: each asks DNS.
const MAX_SEEN: usize = 16;
const MAX_CHECKED: usize = 4;
/// The most names in a signature's list of signed fields.
const MAX_SIGNED: usize = 100;
/// The longest signature field and the longest key record that are read.
const MAX_FIELD: usize = 16 * 1024;
/// How far a signature may be ahead of this computer's clock, in seconds.
const CLOCK: i64 = 24 * 60 * 60;

/// What a look at the sender's domain found. It is kept with the mail and never looked up again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Vouch {
    /// This domain signed the mail: it was really sent there.
    Sent(String),
    /// This domain says that such mail is false, and the account's mail server found it so.
    Denied(String),
    /// Nothing can be said.
    Nothing,
}

/// DNS as this module needs it: the TXT records at a name, each with its strings joined. `Ok` and empty for a name
/// that has none, `Err` when nobody answered.
pub trait Txt {
    /// The records at `name`.
    ///
    /// # Errors
    ///
    /// Nobody answered in time.
    fn txt(&mut self, name: &str) -> Result<Vec<String>, NoAnswer>;
}

pub use azlin_dns::{Network, NoAnswer};

/// The questions of one Send/Receive to this computer's DNS: each name is asked once, a domain whose servers are silent
/// is left alone, and all of it has an end. A name can be made to hang, and the mail behind it must not wait for that.
pub struct Dns {
    asked: azlin_dns::Dns,
    known: HashMap<String, Result<Vec<String>, NoAnswer>>,
    /// How often the names of a domain got no answer.
    silent: HashMap<String, usize>,
    until: Instant,
}

/// How often the names of one domain may get no answer, the most names one Send/Receive asks for, and how long all the
/// questions may take together.
const MAX_SILENT: usize = 2;
const MAX_NAMES: usize = 1_000;
const PATIENCE: Duration = Duration::from_secs(10);

impl Dns {
    /// Asks this computer's DNS, or the servers of `--dns-servers`. `network` is the one in use on Android; without it
    /// nothing is asked there.
    #[must_use]
    pub fn new(network: Option<Network>) -> Dns {
        let asked = azlin_dns::Dns::of_this_computer(network).with_servers(crate::dkim::named_servers());
        Dns { asked, known: HashMap::new(), silent: HashMap::new(), until: Instant::now() + PATIENCE }
    }
}

impl Txt for Dns {
    fn txt(&mut self, name: &str) -> Result<Vec<String>, NoAnswer> {
        if let Some(known) = self.known.get(name) {
            return known.clone();
        }
        // `k._domainkey.shop.example` and `_dmarc.shop.example` are names of shop.example.
        let domain = name.rsplit_once("_domainkey.").or(name.rsplit_once("_dmarc.")).map_or(name, |(_, domain)| domain).to_string();
        let silent = self.silent.get(&domain).copied().unwrap_or(0);
        if silent >= MAX_SILENT || self.known.len() >= MAX_NAMES || Instant::now() >= self.until {
            return Err(NoAnswer);
        }
        let answer = self.asked.txt(name);
        if answer.is_err() {
            self.silent.insert(domain, silent + 1);
        }
        self.known.insert(name.to_string(), answer.clone());
        answer
    }
}

/// Looks at the mail `bytes`. `complete`: the text is there, not the header alone. `host` is the server the account's mail
/// is fetched from (empty when there is none), `now` the time of arrival in seconds since 1970.
#[must_use]
pub fn check(bytes: &[u8], complete: bool, host: &str, now: i64, dns: &mut dyn Txt) -> Vouch {
    let head = Head::read(bytes);
    // A mark never stands beside a sender, a subject or a date that programs read differently. A name that only lacks its
    // quotes hides nobody once the domain is proved.
    let (Sender::One(address) | Sender::Unquoted(address)) = head.sender() else {
        return Vouch::Nothing;
    };
    let Some(domain) = domain_of(&address).filter(|_| !head.has_unclear()) else {
        return Vouch::Nothing;
    };
    if complete && is_signed(&head, bytes, &domain, now, dns) {
        return Vouch::Sent(domain);
    }
    if judgement(&head, host).is_some_and(|results| is_denied(&head, &results, &domain, dns)) {
        return Vouch::Denied(domain);
    }
    Vouch::Nothing
}

/// A mail by its own bytes, to know it again after a move: its fields as they stand and its text, without what AzMail
/// writes into the file itself.
#[must_use]
pub fn identity(bytes: &[u8]) -> String {
    let head = Head::read(bytes);
    let mut whole = Vec::with_capacity(bytes.len() + 8);
    for (_, raw) in head.raw_fields().filter(|(name, _)| !name.starts_with("x-azlin-")) {
        whole.extend_from_slice(raw);
    }
    // How long the header is stands in front, so that nothing passes from it into the text.
    let length = (whole.len() as u64).to_be_bytes();
    whole.extend_from_slice(bytes.get(head.body_at()..).unwrap_or_default());
    sha256_parts(&[&length, &whole])[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// The domain of an address as DNS writes it; `None` when it cannot be looked up as it stands.
fn domain_of(address: &str) -> Option<String> {
    address.rsplit_once('@').and_then(|(_, domain)| host_name(domain))
}

/// A name with at least one dot, in lower case; `None` for anything DNS has no such name for.
fn host_name(name: &str) -> Option<String> {
    let label = |l: &str| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (name.len() <= 253 && name.contains('.') && name.split('.').all(label)).then(|| name.to_ascii_lowercase())
}

/// Whether `low` is `high` or a name below it.
fn is_under(low: &str, high: &str) -> bool {
    low.strip_suffix(high).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

// ==== the signature ====

/// Whether one of the mail's signatures is of the sender's domain and right.
fn is_signed(head: &Head<'_>, bytes: &[u8], domain: &str, now: i64, dns: &mut dyn Txt) -> bool {
    let fields: Vec<(&str, &[u8])> = head.raw_fields().collect();
    let signatures: Vec<Signature<'_>> = fields
        .iter()
        .filter(|(name, _)| *name == "dkim-signature")
        .take(MAX_SEEN)
        .filter_map(|(_, raw)| Signature::read(raw))
        .filter(|s| s.speaks_for(domain) && s.is_in_time(now) && s.covers(&fields))
        .take(MAX_CHECKED)
        .collect();
    let body = bytes.get(head.body_at()..).unwrap_or_default();
    // The text is looked at first: a signature over another text asks nobody.
    signatures.iter().any(|s| sha256(&s.text.body(body))[..] == s.text_hash[..] && s.is_right(&fields, dns))
}

/// How a signature reads the mail (RFC 6376, section 3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// As it stands.
    Simple,
    /// Blanks do not count.
    Relaxed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Rsa,
    Ed25519,
}

/// A `DKIM-Signature` field that is whole and written as the standard says.
struct Signature<'a> {
    /// The field as it stands.
    raw: &'a [u8],
    algorithm: Algorithm,
    header: Reading,
    text: Reading,
    domain: String,
    selector: String,
    /// The domain of `i=`: the one that signs, or one below it.
    identity: String,
    signed: Vec<String>,
    text_hash: Vec<u8>,
    value: Vec<u8>,
    made: Option<i64>,
    ends: Option<i64>,
}

impl<'a> Signature<'a> {
    /// Reads the field `raw`; `None` when anything in it is missing, doubled or unknown.
    fn read(raw: &'a [u8]) -> Option<Signature<'a>> {
        let raw = Some(raw).filter(|raw| raw.len() <= MAX_FIELD)?;
        let colon = raw.iter().position(|b| *b == b':')?;
        let tags = Tags::read(std::str::from_utf8(raw.get(colon + 1..)?).ok()?)?;
        // `l=` signs only the beginning of the text: anybody could write more under it.
        if tags.get("v") != Some("1") || tags.get("l").is_some() {
            return None;
        }
        let algorithm = match tags.get("a")?.to_ascii_lowercase().as_str() {
            "rsa-sha256" => Algorithm::Rsa,
            "ed25519-sha256" => Algorithm::Ed25519,
            _ => return None,
        };
        let reading = |word: &str| match word {
            "simple" => Some(Reading::Simple),
            "relaxed" => Some(Reading::Relaxed),
            _ => None,
        };
        let forms = tags.get("c").unwrap_or("simple/simple").to_ascii_lowercase();
        let (header, text) = forms.split_once('/').unwrap_or((&forms, "simple"));
        if tags.get("q").is_some_and(|q| !q.split(':').any(|way| way.trim().eq_ignore_ascii_case("dns/txt"))) {
            return None;
        }
        let domain = host_name(tags.get("d")?)?;
        let selector = tags.get("s")?;
        host_name(&format!("{selector}._domainkey.{domain}"))?;
        let identity = match tags.get("i") {
            None => domain.clone(),
            Some(i) => host_name(i.rsplit_once('@')?.1).filter(|i| is_under(i, &domain))?,
        };
        let signed: Vec<String> = tags.get("h")?.split(':').map(|name| name.trim().to_ascii_lowercase()).collect();
        if signed.len() > MAX_SIGNED {
            return None;
        }
        let time = |tag: &str| tags.get(tag).map(|t| t.parse::<i64>().ok().filter(|t| *t >= 0));
        // A time that is there and is none makes the signature none.
        let (made, ends) = (time("t"), time("x"));
        if made == Some(None) || ends == Some(None) {
            return None;
        }
        Some(Signature {
            raw,
            algorithm,
            header: reading(header)?,
            text: reading(text)?,
            selector: selector.to_string(),
            identity,
            signed,
            text_hash: base64_of(tags.get("bh")?)?,
            value: base64_of(tags.get("b")?)?,
            domain,
            made: made.flatten(),
            ends: ends.flatten(),
        })
    }

    /// Whether the signature is of the sender's own domain or of one above it, whose owner says who gets the names
    /// below. Never of one below: under `dyndns.example` anybody can have a name.
    fn speaks_for(&self, sender: &str) -> bool {
        is_under(sender, &self.domain)
    }

    fn is_in_time(&self, now: i64) -> bool {
        self.made.is_none_or(|made| made <= now.saturating_add(CLOCK))
            && self.ends.is_none_or(|ends| ends > now && self.made.is_none_or(|made| ends > made))
    }

    /// Whether every field is signed that a person is shown or answers to, or that says how the text is read. One that is
    /// not could have been changed on the way, or put into a mail that the domain sent to somebody else. A field that
    /// stands there twice is signed when the signature names it twice.
    fn covers(&self, fields: &[(&str, &[u8])]) -> bool {
        const SEEN: [&str; 9] =
            ["from", "subject", "date", "reply-to", "to", "cc", "content-type", "content-transfer-encoding", "content-disposition"];
        let signed = |name: &str| self.signed.iter().filter(|s| *s == name).count();
        signed("from") > 0 && SEEN.into_iter().all(|name| signed(name) >= fields.iter().filter(|(n, _)| *n == name).count())
    }

    /// Whether the key in the DNS of the domain made this signature over these fields.
    fn is_right(&self, fields: &[(&str, &[u8])], dns: &mut dyn Txt) -> bool {
        let Ok(records) = dns.txt(&format!("{}._domainkey.{}", self.selector, self.domain)) else {
            return false;
        };
        // More than one key at a name: nobody can say which one counts.
        let mut keys = records.iter().filter_map(|record| self.key_of(record));
        let (Some(key), None) = (keys.next(), keys.next()) else {
            return false;
        };
        let signed = self.signed_text(fields);
        match self.algorithm {
            Algorithm::Rsa => Rs256Key::verify(&key, &signed, &self.value),
            Algorithm::Ed25519 => match (<[u8; 32]>::try_from(key.as_slice()), <[u8; 64]>::try_from(self.value.as_slice())) {
                (Ok(key), Ok(value)) => ed25519_verify_strict(&key, &sha256(&signed), &value),
                _ => false,
            },
        }
    }

    /// The key in a DNS record, when it may be used for this signature (RFC 6376, section 3.6.1).
    fn key_of(&self, record: &str) -> Option<Vec<u8>> {
        let record = Some(record).filter(|record| record.len() <= MAX_FIELD)?;
        let tags = Tags::read(record)?;
        let kind = match self.algorithm {
            Algorithm::Rsa => "rsa",
            Algorithm::Ed25519 => "ed25519",
        };
        let names = |tag: &str, word: &str| tags.get(tag).is_some_and(|list| list.split(':').any(|w| w.trim().eq_ignore_ascii_case(word)));
        let fits = tags.get("v").is_none_or(|v| v == "DKIM1")
            && tags.get("k").unwrap_or("rsa").eq_ignore_ascii_case(kind)
            && (tags.get("h").is_none() || names("h", "sha256"))
            && (tags.get("s").is_none() || names("s", "*") || names("s", "email"))
            // The domain is only trying it out.
            && !names("t", "y")
            && (!names("t", "s") || self.identity == self.domain);
        // An empty key was taken back.
        base64_of(tags.get("p")?).filter(|key| fits && !key.is_empty())
    }

    /// What the signature is over (RFC 6376, section 3.7): the signed fields, then the signature's own field without
    /// its value and without its line end.
    fn signed_text(&self, fields: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut used = vec![false; fields.len()];
        for name in &self.signed {
            // Of several fields of a name the last one first; one that is not there counts as nothing.
            let found = (0..fields.len()).rev().find(|at| !used[*at] && fields[*at].0 == name);
            if let Some(at) = found {
                used[at] = true;
                self.header.field(fields[at].1, &mut out);
            }
        }
        let mut own = Vec::new();
        self.header.field(&without_value(self.raw), &mut own);
        out.extend_from_slice(own.strip_suffix(b"\r\n").unwrap_or(&own));
        out
    }
}

/// The signature field with the value of its `b=` taken out.
fn without_value(raw: &[u8]) -> Vec<u8> {
    let colon = raw.iter().position(|b| *b == b':').map_or(0, |at| at + 1);
    let (name, value) = raw.split_at(colon);
    let mut out = name.to_vec();
    for (at, tag) in value.split(|b| *b == b';').enumerate() {
        if at > 0 {
            out.push(b';');
        }
        match tag.iter().position(|b| *b == b'=') {
            Some(equals) if tag[..equals].trim_ascii() == b"b" => out.extend_from_slice(&tag[..=equals]),
            _ => out.extend_from_slice(tag),
        }
    }
    if raw.ends_with(b"\n") && !out.ends_with(b"\n") {
        out.extend_from_slice(b"\r\n");
    }
    out
}

impl Reading {
    /// Writes a field as the signature reads it, with one line end.
    fn field(self, raw: &[u8], out: &mut Vec<u8>) {
        match self {
            Reading::Simple => {
                for line in text_lines(raw) {
                    out.extend_from_slice(line);
                    out.extend_from_slice(b"\r\n");
                }
            }
            Reading::Relaxed => {
                let colon = raw.iter().position(|b| *b == b':').unwrap_or(raw.len());
                let (name, value) = raw.split_at(colon);
                out.extend(name.trim_ascii().iter().map(u8::to_ascii_lowercase));
                out.push(b':');
                let start = out.len();
                for line in text_lines(value.get(1..).unwrap_or_default()) {
                    // The blank at the start of a folded line is one of a run that may have begun before it.
                    single_blanks(line, start, out);
                }
                while out.len() > start && out.last() == Some(&b' ') {
                    out.pop();
                }
                out.extend_from_slice(b"\r\n");
            }
        }
    }

    /// The text of the mail as the signature reads it: without the empty lines at its end.
    fn body(self, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + 2);
        // Where the last line that is not empty ends.
        let mut end = 0;
        for line in text_lines(body) {
            let start = out.len();
            match self {
                Reading::Simple => out.extend_from_slice(line),
                Reading::Relaxed => {
                    single_blanks(line, usize::MAX, &mut out);
                    if out.len() > start && out.last() == Some(&b' ') {
                        out.pop();
                    }
                }
            }
            let empty = out.len() == start;
            out.extend_from_slice(b"\r\n");
            if !empty {
                end = out.len();
            }
        }
        out.truncate(end);
        if out.is_empty() && self == Reading::Simple {
            out.extend_from_slice(b"\r\n");
        }
        out
    }
}

/// `line` with one blank for every run of blanks and tabs. None is written at `start` of `out`, nor behind one that
/// stands there from the line before.
fn single_blanks(line: &[u8], start: usize, out: &mut Vec<u8>) {
    let from = out.len();
    let mut blank = start != usize::MAX && (from == start || out.last() == Some(&b' '));
    for b in line {
        if matches!(b, b' ' | b'\t') {
            if !blank {
                out.push(b' ');
            }
            blank = true;
        } else {
            out.push(*b);
            blank = false;
        }
    }
}

/// The lines of `text` without their line ends. A line end at the very end starts no further line.
fn text_lines(text: &[u8]) -> impl Iterator<Item = &[u8]> + '_ {
    let text = text.strip_suffix(b"\n").map(|t| t.strip_suffix(b"\r").unwrap_or(t)).or((!text.is_empty()).then_some(text));
    text.into_iter().flat_map(|text| text.split(|b| *b == b'\n')).map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

/// Base64 with blanks and line ends anywhere in it.
fn base64_of(text: &str) -> Option<Vec<u8>> {
    let packed: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(packed).ok()
}

/// A list `name=value; name=value` (RFC 6376, section 3.2).
struct Tags(Vec<(String, String)>);

impl Tags {
    /// Reads it; `None` for a part without `=` or a name that stands there twice.
    fn read(text: &str) -> Option<Tags> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut parts: Vec<&str> = text.split(';').collect();
        if parts.last().is_some_and(|last| last.trim().is_empty()) {
            parts.pop();
        }
        for part in parts {
            let (name, value) = part.split_once('=')?;
            let name = name.trim();
            if name.is_empty() || out.iter().any(|(n, _)| n == name) {
                return None;
            }
            out.push((name.to_string(), value.trim().to_string()));
        }
        Some(Tags(out))
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, value)| value.as_str())
    }
}

// ==== what the mail server says ====

/// The names under which the servers of the big providers write their results, by the host the mail is fetched from.
const PROVIDERS: [(&str, &str); 5] = [
    ("gmail.com", "google.com"),
    ("googlemail.com", "google.com"),
    ("mail.me.com", "icloud.com"),
    ("mail.yahoo.com", "yahoo.com"),
    ("fastmail.com", "messagingengine.com"),
];

/// What the account's own server wrote about the mail, in lower case: the topmost `Authentication-Results`, when that
/// server stands in it. A server writes above what was there, so a foreign server above it means that the mail was judged
/// elsewhere and passed on, or copied here.
fn judgement(head: &Head<'_>, host: &str) -> Option<String> {
    for (name, value) in head.fields() {
        match name {
            "received" => {
                // "from a by b with ...": an address or a short name says nothing about whose server it is.
                let by = value.split_whitespace().skip_while(|word| !word.eq_ignore_ascii_case("by")).nth(1).unwrap_or_default();
                let by = by.trim_end_matches(';');
                if by.parse::<std::net::IpAddr>().is_err() && host_name(by).is_some() && !is_own_server(by, host) {
                    return None;
                }
            }
            "authentication-results" => {
                let results = value.to_ascii_lowercase();
                let writer = outside_comments(&results).swap_remove(0);
                return is_own_server(writer.split_whitespace().next().unwrap_or_default(), host).then_some(results);
            }
            _ => {}
        }
    }
    None
}

/// The domain a part of the results is about (`header.from=shop.example`), when it says one.
fn about(part: &str) -> Option<&str> {
    part.split_whitespace().find_map(|word| word.strip_prefix("header.from=")).map(|domain| domain.trim_matches('"'))
}

/// Whether the results of the account's own server say that the mail fails the check of the sender's domain (DMARC, RFC
/// 7489) and the domain wants such mail refused.
fn is_denied(head: &Head<'_>, results: &str, domain: &str, dns: &mut dyn Txt) -> bool {
    // A mailing list changes what it passes on, so that the check of the first sender fails.
    if head.fields().any(|(name, _)| matches!(name, "list-id" | "list-post")) {
        return false;
    }
    let mut parts = outside_comments(results).into_iter().skip(1);
    let Some(result) = parts.find(|part| part.split_whitespace().next() == Some("dmarc=fail")) else {
        return false;
    };
    if about(&result).is_some_and(|about| about != domain) {
        return false;
    }
    // Google writes the domain's wish beside the result: `dmarc=fail (p=REJECT sp=REJECT dis=QUARANTINE)`.
    if ["p=reject", "p=quarantine"].iter().any(|wish| results.contains(&format!("({wish} "))) {
        return true;
    }
    wants_refusal(domain, dns)
}

/// Whether `writer`, the first word of an `Authentication-Results` field, is the server the account's mail comes from
/// (`server`, the host it is fetched from), or one beside it. Enough to believe a no; for a yes see above.
#[must_use]
pub fn is_own_server(writer: &str, server: &str) -> bool {
    let (Some(writer), Some(server)) = (host_name(writer), host_name(server)) else {
        return false;
    };
    // `mx.example.org` stands beside `imap.example.org`. A name with two labels has nothing beside it.
    let house = server.split_once('.').map(|(_, house)| house).filter(|house| house.contains('.'));
    is_under(&writer, &server)
        || house.is_some_and(|house| is_under(&writer, house))
        || PROVIDERS.iter().any(|(host, name)| is_under(&server, host) && is_under(&writer, name))
}

/// Whether the domain's DMARC record asks to refuse or put aside mail that fails; of a name below another one the
/// record of that one counts when it has none itself.
fn wants_refusal(domain: &str, dns: &mut dyn Txt) -> bool {
    let mut policy = |name: &str| -> Option<Tags> {
        let records = dns.txt(&format!("_dmarc.{name}")).ok()?;
        let mut found = records.iter().filter(|r| r.len() <= MAX_FIELD).filter_map(|r| Tags::read(r)).filter(|t| t.get("v") == Some("DMARC1"));
        found.next().filter(|_| found.next().is_none())
    };
    let refuses = |wish: Option<&str>| wish.is_some_and(|wish| ["reject", "quarantine"].iter().any(|w| wish.eq_ignore_ascii_case(w)));
    if let Some(own) = policy(domain) {
        return refuses(own.get("p"));
    }
    let above = domain.split_once('.').map(|(_, above)| above).filter(|above| above.contains('.'));
    above.and_then(policy).is_some_and(|tags| refuses(tags.get("sp").or(tags.get("p"))))
}

/// The parts of `text` between semicolons, without what stands in brackets.
fn outside_comments(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for c in text.chars() {
        // `\)` and `\"` end neither a remark nor a quoted word.
        if std::mem::replace(&mut escaped, false) {
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' if depth == 0 => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            ';' if !quoted && depth == 0 => parts.push(String::new()),
            c if depth == 0 => parts.last_mut().into_iter().for_each(|part| part.push(c)),
            _ => {}
        }
    }
    parts
}

#[cfg(test)]
#[path = "vouch_test.rs"]
mod vouch_test;
