//! BIND zone-file text: what a user pastes from the old DNS provider when the app cannot read the
//! whole old zone by asking. It is read, never executed: `$INCLUDE` and `$GENERATE` are skipped
//! with a line that says so, and nothing is opened or fetched.
//!
//! What is read: `$ORIGIN`, `$TTL`, comments (`;`), quoted strings with `\"`, `\\` and `\DDD`,
//! lines continued in parentheses, an owner left out (the line before's), `@`, relative and
//! absolute names, the class `IN`, TTLs as numbers or with the units `s m h d w`, and the types
//! A, AAAA, CNAME, NS, PTR, MX, TXT, CAA and SRV. `ALIAS` and `ANAME` become a CNAME and say so
//! ([`ZoneRecord::alias`]): Cloudflare flattens a CNAME at the apex.
//!
//! What is skipped, and why ([`SkipReason`]): the start of authority, the DNSSEC records, the
//! provider's own redirect records, a type this version does not read, a name outside the zone, a
//! line that does not parse. Nothing is guessed.
//!
//! Caps (never a crash): the text is cut at [`MAX_ZONE_FILE_BYTES`], at most [`MAX_RECORDS`]
//! records are kept, a name is held to the lengths of [`Limits`].

use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

use crate::{limits::Limits, words::Words};

/// The longest zone file that is read, in bytes. A longer text is cut.
pub const MAX_ZONE_FILE_BYTES: usize = 512 * 1024;
/// The most records one zone file gives. The rest are left out, and the result says so.
pub const MAX_RECORDS: usize = 5000;
/// The most lines of skipped records that are listed.
pub const MAX_SKIPPED: usize = 200;

/// One record, in the form the app compares and writes.
///
/// `value` is the text of the data: an address; a name in lower case without the trailing dot for
/// CNAME, NS and PTR; `10 mail.example.org` for MX; the plain text (the strings joined) for TXT;
/// `0 issue "letsencrypt.org"` for CAA; `priority weight port target` for SRV.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneRecord {
    /// The whole name, lower case, no trailing dot.
    pub name: String,
    pub ttl: Option<u32>,
    /// `A`, `AAAA`, `CNAME`, `NS`, `PTR`, `MX`, `TXT`, `CAA`, `SRV`.
    pub kind: String,
    pub value: String,
    /// The file said `ALIAS` or `ANAME`: the record is written as a CNAME.
    pub alias: bool,
}

/// Why a line was left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkipReason {
    /// The start of authority: Cloudflare makes its own.
    Soa,
    /// A DNSSEC record (`DS`, `DNSKEY`, `RRSIG`, `NSEC`, `NSEC3`, `CDS`, `CDNSKEY`).
    Dnssec,
    /// The provider's own redirect or forwarding record (`URL`, `REDIRECT`, `FORWARD` ...): at
    /// Cloudflare it is a redirect rule, which the app does not make.
    Redirect,
    /// A type this version does not read (the type, cut to 16 characters).
    UnknownType(String),
    /// `$INCLUDE`, `$GENERATE` or another directive: never followed.
    Directive(String),
    /// A class other than `IN`.
    Class,
    /// The name is not in the zone.
    OutOfZone,
    /// The line does not parse (a word of the data is missing or wrong).
    BadLine,
}

/// A record that was left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    /// The line of the file where the record starts (counted from 1).
    pub line: usize,
    /// The name of the record, when there was one.
    pub name: String,
    /// The type as written, upper case, cut to 16 characters.
    pub kind: String,
    pub reason: SkipReason,
}

/// What a zone file gave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedZone {
    pub origin: String,
    pub records: Vec<ZoneRecord>,
    pub skipped: Vec<Skipped>,
    /// The text or the list was cut at a cap.
    pub truncated: bool,
}

impl ParsedZone {
    /// The words that say a cap was reached, if one was.
    #[must_use]
    pub fn truncated_words(&self) -> Option<Words> {
        self.truncated.then(|| Words::new("azworkspace-move-file-capped").arg("records", MAX_RECORDS).arg("kilobytes", MAX_ZONE_FILE_BYTES / 1024))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    Quoted(String),
}

impl Token {
    fn text(&self) -> &str {
        match self {
            Token::Word(text) | Token::Quoted(text) => text,
        }
    }
}

/// One entry of the file: its tokens, whether the line began with a space (no owner), and the
/// line it started on.
struct Entry {
    tokens: Vec<Token>,
    blank_owner: bool,
    line: usize,
}

/// Splits the text into entries: comments are dropped, a parenthesis joins lines, a quote keeps its
/// spaces and `;`.
fn entries(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut tokens: Vec<Token> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut depth = 0u32;
    let mut start_line = 1usize;
    let mut blank_owner = false;
    let mut line = 1usize;
    let mut at_line_start = true;
    let mut chars = text.chars().peekable();

    fn flush(word: &mut String, in_word: &mut bool, tokens: &mut Vec<Token>) {
        if *in_word {
            tokens.push(Token::Word(std::mem::take(word)));
            *in_word = false;
        }
    }

    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                flush(&mut word, &mut in_word, &mut tokens);
                line += 1;
                if depth == 0 {
                    if !tokens.is_empty() {
                        out.push(Entry { tokens: std::mem::take(&mut tokens), blank_owner, line: start_line });
                    }
                    at_line_start = true;
                }
            }
            '\r' => {}
            ';' => {
                flush(&mut word, &mut in_word, &mut tokens);
                // a comment runs to the end of the line
                while let Some(&next) = chars.peek() {
                    if next == '\n' {
                        break;
                    }
                    chars.next();
                }
            }
            '(' => {
                flush(&mut word, &mut in_word, &mut tokens);
                depth += 1;
            }
            ')' => {
                flush(&mut word, &mut in_word, &mut tokens);
                depth = depth.saturating_sub(1);
            }
            ' ' | '\t' => {
                flush(&mut word, &mut in_word, &mut tokens);
                if at_line_start && tokens.is_empty() && depth == 0 {
                    // the line begins with a space: no owner. A line of only spaces has no tokens and is dropped.
                    blank_owner = true;
                    start_line = line;
                    at_line_start = false;
                }
            }
            '"' => {
                flush(&mut word, &mut in_word, &mut tokens);
                if tokens.is_empty() && at_line_start {
                    blank_owner = false;
                    start_line = line;
                    at_line_start = false;
                }
                let mut quoted = String::new();
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(d) if d.is_ascii_digit() => {
                                let mut value = d.to_digit(10).unwrap_or(0);
                                for _ in 0..2 {
                                    match chars.peek().and_then(|n| n.to_digit(10)) {
                                        Some(n) => {
                                            value = value * 10 + n;
                                            chars.next();
                                        }
                                        None => break,
                                    }
                                }
                                quoted.push(char::from_u32(value).unwrap_or('\u{FFFD}'));
                            }
                            Some(other) => quoted.push(other),
                            None => break,
                        },
                        '\n' => {
                            line += 1;
                            quoted.push('\n');
                        }
                        other => quoted.push(other),
                    }
                }
                tokens.push(Token::Quoted(quoted));
            }
            other => {
                if tokens.is_empty() && !in_word && at_line_start {
                    blank_owner = false;
                    start_line = line;
                    at_line_start = false;
                }
                word.push(other);
                in_word = true;
            }
        }
    }
    flush(&mut word, &mut in_word, &mut tokens);
    if !tokens.is_empty() {
        out.push(Entry { tokens, blank_owner, line: start_line });
    }
    out
}

/// A TTL as BIND writes it: seconds, or a run of numbers with the units `s m h d w`.
fn parse_ttl(text: &str) -> Option<u32> {
    if text.is_empty() {
        return None;
    }
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse().ok();
    }
    let mut total: u64 = 0;
    let mut number = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            number.push(c);
        } else {
            let n: u64 = number.parse().ok()?;
            number.clear();
            let unit = match c.to_ascii_lowercase() {
                's' => 1,
                'm' => 60,
                'h' => 3600,
                'd' => 86_400,
                'w' => 604_800,
                _ => return None,
            };
            total = total.checked_add(n.checked_mul(unit)?)?;
        }
    }
    if !number.is_empty() {
        return None;
    }
    u32::try_from(total).ok()
}

/// A name of the file as an absolute name: `@` is the origin, a name with a trailing dot is
/// absolute, anything else is relative to the origin. Lower case, no trailing dot.
fn qualify(text: &str, origin: &str) -> String {
    let text = text.trim();
    if text == "@" {
        return origin.to_string();
    }
    if let Some(absolute) = text.strip_suffix('.') {
        return absolute.to_ascii_lowercase();
    }
    format!("{}.{origin}", text.to_ascii_lowercase())
}

fn in_zone(name: &str, origin: &str) -> bool {
    name == origin || name.ends_with(&format!(".{origin}"))
}

fn short(text: &str) -> String {
    text.chars().take(16).collect::<String>().to_ascii_uppercase()
}

/// Reads `text`, a zone file of the zone `default_origin` (used until a `$ORIGIN` line says another).
#[must_use]
pub fn parse(text: &str, default_origin: &str, limits: &Limits) -> ParsedZone {
    let mut zone = ParsedZone { origin: default_origin.trim().trim_end_matches('.').to_ascii_lowercase(), ..ParsedZone::default() };
    let (text, cut) = crate::limits::cap_bytes(text.as_bytes(), MAX_ZONE_FILE_BYTES);
    let text = String::from_utf8_lossy(text).into_owned();
    zone.truncated = cut;
    let mut origin = zone.origin.clone();
    let mut default_ttl: Option<u32> = None;
    let mut last_owner = origin.clone();
    let skip = |zone: &mut ParsedZone, line: usize, name: &str, kind: &str, reason: SkipReason| {
        if zone.skipped.len() < MAX_SKIPPED {
            zone.skipped.push(Skipped { line, name: name.to_string(), kind: short(kind), reason });
        }
    };
    for entry in entries(&text) {
        let mut tokens: &[Token] = &entry.tokens;
        if let Some(Token::Word(first)) = tokens.first() {
            if first.starts_with('$') {
                match first.to_ascii_uppercase().as_str() {
                    "$ORIGIN" => {
                        if let Some(name) = tokens.get(1) {
                            let name = qualify(name.text(), &origin);
                            if name.len() <= limits.domain_chars {
                                origin = name;
                                last_owner = origin.clone();
                            }
                        }
                    }
                    "$TTL" => default_ttl = tokens.get(1).and_then(|t| parse_ttl(t.text())),
                    other => skip(&mut zone, entry.line, "", other, SkipReason::Directive(short(other))),
                }
                continue;
            }
        }
        // owner
        let owner = if entry.blank_owner {
            last_owner.clone()
        } else {
            let Some(first) = tokens.first() else { continue };
            tokens = &tokens[1..];
            let name = qualify(first.text(), &origin);
            last_owner = name.clone();
            name
        };
        // optional TTL and class, in either order
        let mut ttl = default_ttl;
        let mut class_ok = true;
        while let Some(Token::Word(word)) = tokens.first() {
            if let Some(value) = parse_ttl(word).filter(|_| word.chars().next().is_some_and(|c| c.is_ascii_digit())) {
                ttl = Some(value);
                tokens = &tokens[1..];
            } else if word.eq_ignore_ascii_case("IN") {
                tokens = &tokens[1..];
            } else if word.eq_ignore_ascii_case("CH") || word.eq_ignore_ascii_case("HS") || word.eq_ignore_ascii_case("CS") {
                class_ok = false;
                tokens = &tokens[1..];
            } else {
                break;
            }
        }
        let Some(kind_token) = tokens.first() else {
            skip(&mut zone, entry.line, &owner, "", SkipReason::BadLine);
            continue;
        };
        let kind = kind_token.text().to_ascii_uppercase();
        let data = &tokens[1..];
        if !class_ok {
            skip(&mut zone, entry.line, &owner, &kind, SkipReason::Class);
            continue;
        }
        if !in_zone(&owner, &zone.origin) || owner.len() > limits.domain_chars {
            skip(&mut zone, entry.line, &owner, &kind, SkipReason::OutOfZone);
            continue;
        }
        let words: Vec<&str> = data.iter().map(Token::text).collect();
        let parsed: Result<(String, String, bool), SkipReason> = match kind.as_str() {
            "A" => words.first().and_then(|w| w.parse::<Ipv4Addr>().ok()).map(|a| ("A".to_string(), a.to_string(), false)).ok_or(SkipReason::BadLine),
            "AAAA" => words.first().and_then(|w| w.parse::<Ipv6Addr>().ok()).map(|a| ("AAAA".to_string(), a.to_string(), false)).ok_or(SkipReason::BadLine),
            "CNAME" | "NS" | "PTR" => words.first().map(|w| (kind.clone(), qualify(w, &origin), false)).ok_or(SkipReason::BadLine),
            "ALIAS" | "ANAME" => words.first().map(|w| ("CNAME".to_string(), qualify(w, &origin), true)).ok_or(SkipReason::BadLine),
            "MX" => match (words.first().and_then(|w| w.parse::<u16>().ok()), words.get(1)) {
                (Some(priority), Some(host)) => Ok(("MX".to_string(), format!("{priority} {}", qualify(host, &origin)), false)),
                _ => Err(SkipReason::BadLine),
            },
            "TXT" | "SPF" if !words.is_empty() => Ok(("TXT".to_string(), words.concat(), false)),
            "TXT" | "SPF" => Err(SkipReason::BadLine),
            "CAA" => match (words.first().and_then(|w| w.parse::<u8>().ok()), words.get(1), words.get(2)) {
                (Some(flags), Some(tag), Some(value)) => Ok(("CAA".to_string(), format!("{flags} {} \"{value}\"", tag.to_ascii_lowercase()), false)),
                _ => Err(SkipReason::BadLine),
            },
            "SRV" => {
                let numbers: Vec<Option<u16>> = words.iter().take(3).map(|w| w.parse::<u16>().ok()).collect();
                match (numbers.as_slice(), words.get(3)) {
                    ([Some(priority), Some(weight), Some(port)], Some(target)) => Ok(("SRV".to_string(), format!("{priority} {weight} {port} {}", qualify(target, &origin)), false)),
                    _ => Err(SkipReason::BadLine),
                }
            }
            "SOA" => Err(SkipReason::Soa),
            "DS" | "DNSKEY" | "RRSIG" | "NSEC" | "NSEC3" | "NSEC3PARAM" | "CDS" | "CDNSKEY" => Err(SkipReason::Dnssec),
            "URL" | "URL301" | "URL302" | "REDIRECT" | "FORWARD" | "FWD" | "URLFWD" | "REDIRECT301" | "REDIRECT302" | "FRAME" => Err(SkipReason::Redirect),
            other => Err(SkipReason::UnknownType(short(other))),
        };
        match parsed {
            Ok((kind, value, alias)) => {
                if zone.records.len() >= MAX_RECORDS {
                    zone.truncated = true;
                    break;
                }
                zone.records.push(ZoneRecord { name: owner, ttl, kind, value, alias });
            }
            Err(reason) => skip(&mut zone, entry.line, &owner, &kind, reason),
        }
    }
    zone
}

/// The text of `records` as a zone file with absolute names, for the import call of Cloudflare:
/// `name TTL IN TYPE data`, one record per line, a TXT value cut into strings of 255 bytes.
#[must_use]
pub fn render(records: &[ZoneRecord]) -> String {
    let mut out = String::new();
    for record in records {
        let ttl = record.ttl.unwrap_or(3600);
        let data = match record.kind.as_str() {
            "TXT" => crate::dns_records::quote_txt(&record.value),
            "CNAME" | "NS" | "PTR" => format!("{}.", record.value),
            "MX" => {
                let (priority, host) = record.value.split_once(' ').unwrap_or(("10", &record.value));
                format!("{priority} {host}.")
            }
            "SRV" => {
                let mut parts: Vec<&str> = record.value.splitn(4, ' ').collect();
                let target = parts.pop().unwrap_or_default();
                format!("{} {target}.", parts.join(" "))
            }
            _ => record.value.clone(),
        };
        out.push_str(&format!("{}. {ttl} IN {} {data}\n", record.name, record.kind));
    }
    out
}

#[cfg(test)]
#[path = "zone_file_test.rs"]
mod zone_file_test;
