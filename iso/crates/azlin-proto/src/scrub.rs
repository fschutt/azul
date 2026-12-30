//! The log scrubber. Every line init stores or ships (the kernel's, init's, s3d's), every event
//! s3d reports to `node_events` and every line the token server logs goes through [`scrub`] first.
//! Logs and events leave the machine, so no secret, no customer object key and no customer IP
//! address may reach the durable ring, the console or Turso. Customer IP addresses stay in RAM.
//! azctl's progress lines and errors (the operator's terminal and the AzCtl GUI) go through
//! [`scrub_secrets`], its secret rules only (ARCH27 RF10).
//!
//! What it replaces, in this order:
//! - The value of a key whose name contains token, secret, password, passwd, seed, signature,
//!   credential, authorization, cookie, api_key, apikey, session, private_key, cash_key or
//!   account_key (also with a `-`) becomes `<redacted>`. That covers `k=v`, `k: v` and `"k":"v"`, and `Authorization: Bearer x` as a
//!   whole. The value of a key named key, object_key or prefix becomes `<key>`.
//! - `Bearer <x>` and `Basic <x>` become `Bearer <redacted>` and `Basic <redacted>`.
//! - The password in an address goes, `ssh://git:<redacted>@host/`, and in a web address the whole user
//!   part does, `https://<redacted>@host/`: a GitHub token stands there without a password.
//! - JWTs (`eyJ...`) become `<jwt>`.
//! - `base64:<x>` (node.toml seeds) becomes `base64:<redacted>`.
//! - `AGE-SECRET-KEY-1<x>` (an age identity's private key, the secrets store's) becomes
//!   `AGE-SECRET-KEY-<redacted>`, wherever it stands in a line.
//! - A run of 40 or more hex digits keeps only its first 8 (`3fa9c1d2...`), so release hashes stay
//!   recognisable but a hex secret does not survive. A run of 20 or more base64 characters with
//!   upper and lower case letters and a digit or one of `+/_-` becomes `<b64>`.
//! - The object key after a drive bucket (`d-<id>/<key>`) becomes `<key>`.
//! - E-mail addresses become `<email>`.
//! - A public IP address that `keep_ip` does not keep (the node's own, the block's nodes) becomes
//!   `ip:<6 hex>` from `tag`. The tag is a keyed hash, so one client's lines still belong together
//!   within a boot. Loopback, private, link-local, unspecified, multicast and documentation
//!   addresses stay, and so does a port after an address.
//!
//! The file is pure and uses only std, because the fuzz target
//! `iso/fuzz/fuzz_targets/init_scrub.rs` includes it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// A key whose name contains one of these holds a secret.
const SECRET_KEYS: [&str; 17] = [
    "token",
    "secret",
    "password",
    "passwd",
    "seed",
    "signature",
    "credential",
    "authorization",
    "cookie",
    "api_key",
    "apikey",
    "session",
    "private_key",
    // the token server's switches `--cash-key` and `--acme-account-key` (X-DELTA-OPS-CMD-27)
    "cash_key",
    "cash-key",
    "account_key",
    "account-key",
];
/// A key named one of these holds a customer's object key.
const OBJECT_KEYS: [&str; 3] = ["key", "object_key", "prefix"];

/// Whether `ip` is an address that names no customer: loopback, private, link-local, unspecified,
/// multicast, broadcast, 0/8, or a documentation range.
pub fn special(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [o0, o1, o2, _] = a.octets();
            a.is_unspecified()
                || a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_multicast()
                || a.is_broadcast()
                || o0 == 0
                || (o0, o1, o2) == (192, 0, 2)
                || (o0, o1, o2) == (198, 51, 100)
                || (o0, o1, o2) == (203, 0, 113)
        }
        IpAddr::V6(a) => {
            let [s0, s1, ..] = a.segments();
            a.is_unspecified()
                || a.is_loopback()
                || a.is_multicast()
                || (s0 & 0xffc0) == 0xfe80
                || (s0 & 0xfe00) == 0xfc00
                || (s0, s1) == (0x2001, 0x0db8)
                || a.to_ipv4_mapped().is_some_and(|v4| special(IpAddr::V4(v4)))
        }
    }
}

/// `line` with secrets, object keys, e-mail addresses and customer IP addresses replaced.
pub fn scrub(
    line: &str,
    keep_ip: &dyn Fn(IpAddr) -> bool,
    tag: &dyn Fn(&[u8]) -> String,
) -> String {
    let s = key_values(line, true);
    let s = credentials(&s);
    let s = address_users(&s);
    let s = jwts(&s);
    let s = base64_prefixed(&s);
    let s = age_keys(&s);
    let s = long_runs(&s);
    let s = object_keys(&s);
    let s = emails(&s);
    ips(&s, keep_ip, tag)
}

/// `line` with its secrets replaced: the secret rules of [`scrub`] only (a value whose key names a
/// secret, `Bearer`/`Basic` credentials, the credential in an address, JWTs, `base64:` values). For the lines azctl shows the
/// operator (progress and errors, in the terminal and in the AzCtl GUI): the addresses, hashes,
/// object keys and e-mail addresses there are what the operator acts on, and they stay on the
/// operator's machine, so the rules for lines that leave a node do not apply.
pub fn scrub_secrets(line: &str) -> String {
    let s = key_values(line, false);
    let s = credentials(&s);
    let s = address_users(&s);
    let s = jwts(&s);
    let s = base64_prefixed(&s);
    age_keys(&s)
}

/// Whether a terminal shows `c` as itself: no control character (one of them starts the commands that
/// move the cursor, clear a line or set the window's title), none that turns the direction of the text
/// round, so that `gpj.exe` is read as `exe.jpg`, no line break of Unicode and none that shows
/// nothing. The two letters without width that Persian and Hindi are written with stay.
fn shows_itself(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{200b}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
        )
}

fn written_out(text: &str, stays: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if stays(c) {
            out.push(c);
        } else {
            // the form JSON has for it: a document stays one, and reads back as it was
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        }
    }
    out
}

/// A value that somebody else wrote (the name of a server, an error a server answered with), as text
/// on one line: a character that would do something to the terminal, a line break included, is
/// written as its number. Example: a server that reports the error `ok<escape>[2K` is shown with
/// `ok\u001b[2K` and wipes no line.
pub fn visible(value: &str) -> String {
    written_out(value, shows_itself)
}

/// [`visible`] for whole lines: line breaks and tabs stay, and a carriage return, with which a
/// program writes its progress over the line before, becomes a line break. All that azctl prints
/// goes through it, so a value nobody called [`visible`] on cannot steer the terminal either.
pub fn visible_lines(text: &str) -> String {
    let lines = text.replace("\r\n", "\n").replace('\r', "\n");
    written_out(&lines, |c| c == '\n' || c == '\t' || shows_itself(c))
}

/// A serde error's text without the input values it quotes: `invalid type: string "4242 4242",
/// expected u64` becomes `invalid type: string <value>, expected u64`. A double-quoted string
/// (serde prints them with `{:?}`) and the backticked value after `integer`, `floating point`,
/// `character`, `boolean` or `unknown variant` become `<value>`; the names of fields
/// (``missing field `id` ``) and what was expected stay. For the errors of a provider's answer, a
/// webhook's body, a secret file or a request, which hold client secrets, keys and the payer's
/// name (ARCH27 RF10, K11).
pub fn serde_message(msg: &str) -> String {
    const VALUE_AFTER: [&str; 5] = [
        "integer ",
        "floating point ",
        "character ",
        "boolean ",
        "unknown variant ",
    ];
    let mut out = String::with_capacity(msg.len());
    let mut it = msg.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                // to the closing quote; a backslash escapes the character after it
                let mut escaped = false;
                for d in it.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if d == '\\' {
                        escaped = true;
                    } else if d == '"' {
                        break;
                    }
                }
                out.push_str("<value>");
            }
            '`' if VALUE_AFTER.iter().any(|w| out.ends_with(w)) => {
                for d in it.by_ref() {
                    if d == '`' {
                        break;
                    }
                }
                out.push_str("<value>");
            }
            '`' => {
                // a field's or a variant's name, or what was expected: kept as it is
                out.push('`');
                for d in it.by_ref() {
                    out.push(d);
                    if d == '`' {
                        break;
                    }
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn is_value_end(c: u8) -> bool {
    c.is_ascii_whitespace()
        || matches!(
            c,
            b'"' | b'\'' | b'&' | b',' | b';' | b')' | b'}' | b']' | b'<' | b'>'
        )
}

/// base64 and base64url, without the padding.
fn is_b64(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'_' | b'-')
}

fn is_b64url(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

/// `s` with the byte ranges of `edits` (in order, not overlapping; a later overlapping one is
/// dropped) replaced. Every range starts and ends at an ASCII byte or an end of `s`, so the slices
/// are on character boundaries; `get` keeps it that way if one were not.
fn apply(s: &str, edits: &[(usize, usize, String)]) -> String {
    if edits.is_empty() {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut done = 0;
    for (a, b, text) in edits {
        if *a < done || *b < *a {
            continue;
        }
        out.push_str(s.get(done..*a).unwrap_or(""));
        out.push_str(text);
        done = *b;
    }
    out.push_str(s.get(done..).unwrap_or(""));
    out
}

fn skip_spaces(b: &[u8], mut j: usize) -> usize {
    while at(b, j) == b' ' {
        j += 1;
    }
    j
}

fn value_end(b: &[u8], mut j: usize) -> usize {
    while j < b.len() && !is_value_end(at(b, j)) {
        j += 1;
    }
    j
}

/// `secret_name=value`, `secret_name: value`, `"secret_name":"value"`; `key=...` and friends when
/// `objects`.
fn key_values(s: &str, objects: bool) -> String {
    let b = s.as_bytes();
    let n = b.len();
    let mut edits = Vec::new();
    let mut i = 0;
    while i < n {
        if !is_ident(at(b, i)) || (i > 0 && is_ident(at(b, i - 1))) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < n && is_ident(at(b, end)) {
            end += 1;
        }
        let key = s.get(i..end).unwrap_or("").to_ascii_lowercase();
        let rep = if SECRET_KEYS.iter().any(|k| key.contains(k)) {
            "<redacted>"
        } else if objects && OBJECT_KEYS.contains(&key.as_str()) {
            "<key>"
        } else {
            i = end;
            continue;
        };
        let mut j = end;
        if matches!(at(b, j), b'"' | b'\'') {
            j += 1;
        }
        j = skip_spaces(b, j);
        if !matches!(at(b, j), b'=' | b':') {
            i = end;
            continue;
        }
        j = skip_spaces(b, j + 1);
        if matches!(at(b, j), b'"' | b'\'') {
            j += 1;
        }
        let v0 = j;
        let mut v1 = value_end(b, v0);
        if v1 == v0 {
            i = end;
            continue;
        }
        let value = s.get(v0..v1).unwrap_or("");
        if value.eq_ignore_ascii_case("bearer") || value.eq_ignore_ascii_case("basic") {
            v1 = value_end(b, skip_spaces(b, v1));
        }
        edits.push((v0, v1, rep.to_string()));
        i = v1;
    }
    apply(s, &edits)
}

/// `Bearer <x>`, `Basic <x>` anywhere.
fn credentials(s: &str) -> String {
    let b = s.as_bytes();
    let lower = s.to_ascii_lowercase();
    let mut edits = Vec::new();
    for word in ["bearer ", "basic "] {
        let mut from = 0;
        while let Some(p) = lower.get(from..).and_then(|t| t.find(word)) {
            let p = from + p;
            from = p + word.len();
            if p > 0 && is_ident(at(b, p - 1)) {
                continue;
            }
            let v0 = skip_spaces(b, from);
            let v1 = value_end(b, v0);
            if v1 > v0 {
                edits.push((v0, v1, "<redacted>".to_string()));
                from = v1;
            }
        }
    }
    edits.sort();
    apply(s, &edits)
}

/// `scheme://user:password@host` and `https://token@host` anywhere, as git prints the address of a
/// remote it could not reach. The user of another scheme (`ssh://git@host`) is a name and stays.
fn address_users(s: &str) -> String {
    let b = s.as_bytes();
    let mut edits = Vec::new();
    let mut from = 0;
    while let Some(p) = s.get(from..).and_then(|t| t.find("://")) {
        let scheme_end = from + p;
        let start = scheme_end + "://".len();
        let mut end = start;
        // the host's part ends at the path, or where the address does
        while end < b.len()
            && !matches!(
                at(b, end),
                b'/' | b'?' | b'#' | b'"' | b'\'' | b'`' | b'<' | b'>' | b'\\'
            )
            && !at(b, end).is_ascii_whitespace()
        {
            end += 1;
        }
        from = end;
        // a password may hold an `@` that nobody wrote as %40: the last one ends the user part
        let Some(user) = s.get(start..end).and_then(|a| a.rfind('@')) else {
            continue;
        };
        let web = [&b"http"[..], b"https"].iter().any(|scheme| {
            let begin = scheme_end.checked_sub(scheme.len());
            let word = begin.and_then(|begin| b.get(begin..scheme_end));
            word.is_some_and(|word| word.eq_ignore_ascii_case(scheme))
        });
        let password = s.get(start..start + user).and_then(|u| u.find(':'));
        let secret = match password {
            _ if web => start,
            Some(colon) => start + colon + 1,
            None => continue,
        };
        if secret < start + user {
            edits.push((secret, start + user, "<redacted>".to_string()));
        }
    }
    apply(s, &edits)
}

/// `AGE-SECRET-KEY-1<body>` anywhere: an age identity's private key (the secrets store's), shown
/// once to the person who made it and never in a log or an error. The body is bech32, upper-case
/// letters and digits (X-DELTA-OPS-CMD-27).
fn age_keys(s: &str) -> String {
    const PREFIX: &str = "AGE-SECRET-KEY-1";
    let b = s.as_bytes();
    let mut edits = Vec::new();
    let mut from = 0;
    while let Some(p) = s.get(from..).and_then(|t| t.find(PREFIX)) {
        let start = from + p;
        let mut j = start + PREFIX.len();
        while at(b, j).is_ascii_uppercase() || at(b, j).is_ascii_digit() {
            j += 1;
        }
        edits.push((start, j, "AGE-SECRET-KEY-<redacted>".to_string()));
        from = j;
    }
    apply(s, &edits)
}

/// `eyJ<10+>.<2+>[.<sig>]`.
fn jwts(s: &str) -> String {
    let b = s.as_bytes();
    let n = b.len();
    let segment = |mut j: usize| {
        let from = j;
        while j < n && is_b64url(at(b, j)) {
            j += 1;
        }
        (j, j - from)
    };
    let mut edits = Vec::new();
    let mut from = 0;
    while let Some(p) = s.get(from..).and_then(|t| t.find("eyJ")) {
        let p = from + p;
        from = p + 3;
        if p > 0 && is_b64url(at(b, p - 1)) {
            continue;
        }
        let (e1, l1) = segment(p);
        if l1 < 10 || at(b, e1) != b'.' {
            continue;
        }
        let (e2, l2) = segment(e1 + 1);
        if l2 < 2 {
            continue;
        }
        let end = if at(b, e2) == b'.' {
            segment(e2 + 1).0
        } else {
            e2
        };
        edits.push((p, end, "<jwt>".to_string()));
        from = end;
    }
    apply(s, &edits)
}

/// `base64:<x>`.
fn base64_prefixed(s: &str) -> String {
    let b = s.as_bytes();
    let mut edits = Vec::new();
    let mut from = 0;
    while let Some(p) = s.get(from..).and_then(|t| t.find("base64:")) {
        let v0 = from + p + "base64:".len();
        let mut j = v0;
        while is_b64(at(b, j)) || at(b, j) == b'=' {
            j += 1;
        }
        if j > v0 {
            edits.push((v0, j, "<redacted>".to_string()));
        }
        from = j;
    }
    apply(s, &edits)
}

/// 40+ hex digits keep their first 8. 20+ base64 characters with both cases and a digit or one of
/// `+/_-` go; each case must be at least an eighth of the run, so ordinary words stay.
fn long_runs(s: &str) -> String {
    let b = s.as_bytes();
    let n = b.len();
    let mut edits = Vec::new();
    let mut i = 0;
    while i < n {
        // a run starts after a non-alphanumeric, or right after a bounded `0x` (TESTREVIEW27)
        let after_0x = i >= 2
            && matches!(at(b, i - 1), b'x' | b'X')
            && at(b, i - 2) == b'0'
            && (i == 2 || !at(b, i - 3).is_ascii_alphanumeric());
        if !at(b, i).is_ascii_hexdigit()
            || (i > 0 && at(b, i - 1).is_ascii_alphanumeric() && !after_0x)
        {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && at(b, j).is_ascii_hexdigit() {
            j += 1;
        }
        if j - i >= 40 && !at(b, j).is_ascii_alphanumeric() {
            edits.push((i + 8, j, "...".to_string()));
        }
        i = j;
    }
    let s = apply(s, &edits);
    let b = s.as_bytes();
    let n = b.len();
    let mut edits = Vec::new();
    let mut i = 0;
    while i < n {
        if !is_b64(at(b, i)) {
            i += 1;
            continue;
        }
        let (mut upper, mut lower, mut other) = (0usize, 0usize, 0usize);
        let mut j = i;
        while j < n && is_b64(at(b, j)) {
            let c = at(b, j);
            if c.is_ascii_uppercase() {
                upper += 1;
            } else if c.is_ascii_lowercase() {
                lower += 1;
            } else {
                other += 1;
            }
            j += 1;
        }
        let len = j - i;
        if len >= 20
            && upper >= 2
            && lower >= 2
            && other >= 1
            && upper * 8 >= len
            && lower * 8 >= len
        {
            // The padding goes with it.
            let mut end = j;
            while at(b, end) == b'=' {
                end += 1;
            }
            edits.push((i, end, "<b64>".to_string()));
        }
        i = j;
    }
    apply(&s, &edits)
}

fn is_key_end(c: u8) -> bool {
    c.is_ascii_whitespace()
        || matches!(
            c,
            b':' | b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}' | b'?' | b'#' | b'<' | b'>'
        )
}

/// `d-<bucket>/<key>`: the key goes.
fn object_keys(s: &str) -> String {
    let b = s.as_bytes();
    let n = b.len();
    let mut edits = Vec::new();
    let mut i = 0;
    while i + 1 < n {
        if at(b, i) != b'd' || at(b, i + 1) != b'-' || (i > 0 && is_ident(at(b, i - 1))) {
            i += 1;
            continue;
        }
        let mut j = i + 2;
        while j < n
            && (at(b, j).is_ascii_lowercase() || at(b, j).is_ascii_digit() || at(b, j) == b'-')
        {
            j += 1;
        }
        if j == i + 2 || at(b, j) != b'/' {
            i = j;
            continue;
        }
        let k0 = j + 1;
        let mut k = k0;
        while k < n && !is_key_end(at(b, k)) {
            k += 1;
        }
        if k > k0 {
            edits.push((k0, k, "<key>".to_string()));
        }
        i = k;
    }
    apply(s, &edits)
}

/// `local@domain.tld`.
fn emails(s: &str) -> String {
    let b = s.as_bytes();
    let n = b.len();
    let local = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-');
    let domain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-');
    let mut edits = Vec::new();
    let mut done = 0;
    for (p, _) in s.match_indices('@') {
        if p < done {
            continue;
        }
        let mut a = p;
        while a > done && local(at(b, a - 1)) {
            a -= 1;
        }
        let mut e = p + 1;
        while e < n && domain(at(b, e)) {
            e += 1;
        }
        while e > p + 1 && at(b, e - 1) == b'.' {
            e -= 1;
        }
        let tld_ok = s
            .get(p + 1..e)
            .and_then(|d| d.rsplit_once('.'))
            .is_some_and(|(host, tld)| {
                !host.is_empty() && tld.len() >= 2 && tld.bytes().all(|c| c.is_ascii_alphabetic())
            });
        if a < p && tld_ok {
            edits.push((a, e, "<email>".to_string()));
            done = e;
        }
    }
    apply(s, &edits)
}

fn ip_char(c: u8) -> bool {
    c.is_ascii_hexdigit() || c == b':' || c == b'.'
}

/// The address at the start of `run` and its length in bytes (an IPv4 address's `:port` stays).
fn parse_ip(run: &str) -> Option<(IpAddr, usize)> {
    let t = if run.ends_with("::") {
        run
    } else {
        run.strip_suffix('.')
            .or_else(|| run.strip_suffix(':'))
            .unwrap_or(run)
    };
    if t.contains('.') {
        let host = match t.rsplit_once(':') {
            Some((h, port))
                if !h.contains(':')
                    && !port.is_empty()
                    && port.bytes().all(|c| c.is_ascii_digit()) =>
            {
                h
            }
            _ => t,
        };
        if let Ok(a) = host.parse::<Ipv4Addr>() {
            return Some((IpAddr::V4(a), host.len()));
        }
        // ::ffff:1.2.3.4
        return t.parse::<Ipv6Addr>().ok().map(|a| (IpAddr::V6(a), t.len()));
    }
    if t.matches(':').count() >= 2 {
        return t.parse::<Ipv6Addr>().ok().map(|a| (IpAddr::V6(a), t.len()));
    }
    None
}

/// IP addresses that are not part of a longer word.
fn ips(s: &str, keep: &dyn Fn(IpAddr) -> bool, tag: &dyn Fn(&[u8]) -> String) -> String {
    let b = s.as_bytes();
    let n = b.len();
    let mut edits = Vec::new();
    let mut i = 0;
    while i < n {
        if !ip_char(at(b, i)) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && ip_char(at(b, j)) {
            j += 1;
        }
        // the run's address; or, glued to a word by a colon (`client:84.23.4.5`, where the run
        // starts at the colon, or `src:84.23.4.5`, where it starts at the hex digit `c`), the
        // address after that colon (TESTREVIEW27 scrub.rs:681)
        let mut starts = Vec::new();
        if (i == 0 || !is_word(at(b, i - 1))) && !is_word(at(b, j)) {
            starts.push(i);
        }
        if !is_word(at(b, j)) {
            for k in i..j {
                let glued =
                    at(b, k) == b':' && at(b, k + 1) != b':' && k > 0 && is_word(at(b, k - 1));
                if glued {
                    starts.push(k + 1);
                }
            }
        }
        for at0 in starts {
            if let Some((ip, len)) = parse_ip(s.get(at0..j).unwrap_or("")) {
                if !special(ip) && !keep(ip) {
                    let bytes = match ip {
                        IpAddr::V4(a) => a.octets().to_vec(),
                        IpAddr::V6(a) => a.octets().to_vec(),
                    };
                    edits.push((at0, at0 + len, format!("ip:{}", tag(&bytes))));
                }
                break;
            }
        }
        i = j;
    }
    apply(s, &edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn tag(b: &[u8]) -> String {
        // A stand-in for the keyed hash: stable and short.
        let mut h: u32 = 2166136261;
        for x in b {
            h = (h ^ *x as u32).wrapping_mul(16777619);
        }
        format!("{:06x}", h & 0xff_ffff)
    }

    fn own(ip: IpAddr) -> bool {
        ip == IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))
            || ip == IpAddr::V4(Ipv4Addr::new(95, 216, 1, 2))
    }

    fn s(line: &str) -> String {
        scrub(line, &own, &tag)
    }

    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
            from[(self.next_u64() % from.len() as u64) as usize]
        }
        fn b64(&mut self, n: usize, url: bool) -> String {
            let alphabet: &[u8] = if url {
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
            } else {
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
            };
            (0..n)
                .map(|_| alphabet[(self.next_u64() % 64) as usize] as char)
                .collect()
        }
        fn hex(&mut self, n: usize) -> String {
            (0..n)
                .map(|_| b"0123456789abcdef"[(self.next_u64() % 16) as usize] as char)
                .collect()
        }
    }

    /// The credential in an address, in a line that leaves the machine and in one that azctl shows:
    /// git names the remote it could not reach with the token in it.
    #[test]
    fn the_credential_in_an_address_is_redacted_and_the_rest_of_it_stays() {
        for (line, want) in [
            (
                "fatal: unable to access 'https://ghp_Ab12@github.com/acme/s.git/': 403",
                "fatal: unable to access 'https://<redacted>@github.com/acme/s.git/': 403",
            ),
            (
                "clone HTTPS://me:hunter2@git.example.org:8443/s failed",
                "clone HTTPS://<redacted>@git.example.org:8443/s failed",
            ),
            (
                "ssh://git:hunter2@git.example.org/s",
                "ssh://git:<redacted>@git.example.org/s",
            ),
            (
                "http://me:p@ss@db.example.org",
                "http://<redacted>@db.example.org",
            ),
            (
                "a http://x:1@one.example/ and http://y:2@two.example?q=a@b",
                "a http://<redacted>@one.example/ and http://<redacted>@two.example?q=a@b",
            ),
        ] {
            assert_eq!(scrub_secrets(line), want);
            let leaves = s(line);
            assert!(leaves.contains("<redacted>"), "{leaves}");
            for secret in ["ghp_Ab12", "hunter2", "p@ss"] {
                assert!(!leaves.contains(secret), "{leaves}");
            }
        }
        for stays in [
            "ssh://git@github.com/acme/s.git",
            "https://github.com/@acme/s",
            "https://db.example.org:8443/v2?at=1",
            "libsql://acme.turso.io",
            "://",
            "https://",
        ] {
            assert_eq!(scrub_secrets(stays), stays);
        }
    }

    #[test]
    fn secrets_named_by_their_key_are_redacted() {
        assert_eq!(
            s("control_token = \"abc.def\""),
            "control_token = \"<redacted>\""
        );
        assert_eq!(s("token=abcdef&x=1"), "token=<redacted>&x=1");
        assert_eq!(
            s("{\"secret\":\"hunter2\",\"n\":1}"),
            "{\"secret\":\"<redacted>\",\"n\":1}"
        );
        assert_eq!(s("password: hunter2 tried"), "password: <redacted> tried");
        assert_eq!(
            s("GET /x?X-Amz-Signature=0a1b2c&X-Amz-Date=20261010T000000Z"),
            "GET /x?X-Amz-Signature=<redacted>&X-Amz-Date=20261010T000000Z"
        );
        assert_eq!(
            s("authorization: Bearer abc.def.ghi now"),
            "authorization: <redacted> now"
        );
        assert_eq!(
            s("sent Bearer s3cr3t-t0k3n to n2"),
            "sent Bearer <redacted> to n2"
        );
        assert_eq!(s("seed = \"base64:QUJDREVGR0g=\""), "seed = \"<redacted>\"");
        assert_eq!(
            s("using base64:QUJDREVGR0g= here"),
            "using base64:<redacted> here"
        );
        // Prose that only mentions a secret's name stays.
        for keep in [
            "the control token ends in 6 days",
            "node token renew",
            "no such table: node_tokens",
            "seeds from dns-cache.json",
        ] {
            assert_eq!(s(keep), keep);
        }
    }

    /// ARCH27 RF10: azctl's progress lines and errors lose their secrets (the database URL's
    /// token, the rescue password, a bearer, a JWT, a seed) and keep what the operator acts on: a
    /// server's address, a release hash, an object key, an e-mail address, a public key.
    #[test]
    fn rf10_scrub_secrets_takes_the_secrets_and_keeps_what_the_operator_acts_on() {
        let jwt = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJleHAiOjE3NjB9.c2lnbmF0dXJlLWJ5dGVz";
        assert_eq!(
            scrub_secrets(&format!("libsql://db.example.net?authToken={jwt} refused")),
            "libsql://db.example.net?authToken=<redacted> refused"
        );
        assert_eq!(
            scrub_secrets("rescue password: hunter2 for 95.216.1.2"),
            "rescue password: <redacted> for 95.216.1.2"
        );
        assert_eq!(
            scrub_secrets(&format!("probe {jwt} failed")),
            "probe <jwt> failed"
        );
        assert_eq!(
            scrub_secrets("sent Bearer s3cr3t-t0k3n to n2"),
            "sent Bearer <redacted> to n2"
        );
        assert_eq!(
            scrub_secrets("seed = \"base64:QUJDREVGR0g=\""),
            "seed = \"<redacted>\""
        );
        assert_eq!(
            scrub_secrets("{\"webhook_secret\":\"whsec_abc\",\"n\":1}"),
            "{\"webhook_secret\":\"<redacted>\",\"n\":1}"
        );
        for keep in [
            "server 95.216.1.2 is up",
            "release 3fa9c1d2e4b5a6978877665544332211aabbccddeeff00112233445566778899 signed",
            "key=photos/2026/a.jpg in d-abc123/photos/a.jpg",
            "invoice to a.b@example.org",
            "master g2:Xk9mQ2vR8tY4wL6pN1sD3fG7hJ0kA5zB2cV9bN4mQ8w= pinned",
            "the control token ends in 6 days",
        ] {
            assert_eq!(scrub_secrets(keep), keep);
        }
        // the full scrubber takes the same secrets
        assert_eq!(
            s("rescue password: hunter2 now"),
            "rescue password: <redacted> now"
        );
    }

    /// ARCH27 K11: serde's errors quote the input value; a provider's answer, a webhook's body
    /// or a secret file then reached a log through them. The values go, the names and what was
    /// expected stay.
    #[test]
    fn k11_a_serde_error_keeps_no_input_value() {
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Answer {
            id: String,
            amount: u64,
            kind: Kind,
        }
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        enum Kind {
            Card,
        }
        let secret = "pi_3Q_secret_k11ShouldNeverBeLogged";
        for (body, kept) in [
            (
                format!("{{\"id\":\"x\",\"amount\":\"{secret}\",\"kind\":\"Card\"}}"),
                "invalid type: string <value>, expected u64",
            ),
            (
                format!("{{\"id\":\"x\",\"amount\":1,\"kind\":\"{secret}\"}}"),
                "unknown variant <value>, expected `Card`",
            ),
            (
                "{\"id\":\"x\",\"amount\":-424242424242,\"kind\":\"Card\"}".to_string(),
                "invalid value: integer <value>, expected u64",
            ),
            (
                format!("{{\"amount\":1,\"kind\":\"Card\",\"x\":\"{secret}\"}}"),
                "missing field `id`",
            ),
        ] {
            let e = serde_json::from_str::<Answer>(&body).expect_err("does not parse");
            let m = serde_message(&e.to_string());
            assert!(!m.contains(secret), "{m}");
            assert!(!m.contains("424242424242"), "{m}");
            assert!(m.contains(kept), "{m}");
        }
        // an escaped quote inside the value, an unterminated one, and a plain message
        assert_eq!(
            serde_message(r#"invalid type: string "a\"b secret", expected u64"#),
            "invalid type: string <value>, expected u64"
        );
        assert_eq!(serde_message("trailing \"secret"), "trailing <value>");
        assert_eq!(
            serde_message("expected `,` or `}` at line 1 column 9"),
            "expected `,` or `}` at line 1 column 9"
        );
    }

    #[test]
    fn jwts_and_long_random_runs_are_redacted_and_hashes_keep_a_prefix() {
        let jwt = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJleHAiOjE3NjB9.c2lnbmF0dXJlLWJ5dGVz";
        assert_eq!(
            s(&format!("probe with {jwt} failed")),
            "probe with <jwt> failed"
        );
        let sha = "3fa9c1d2e4b5a6978877665544332211aabbccddeeff00112233445566778899";
        assert_eq!(
            s(&format!("SHA-256 {sha} is not the signed one")),
            "SHA-256 3fa9c1d2... is not the signed one"
        );
        assert_eq!(
            s("box key Xk9mQ2vR8tY4wL6pN1sD3fG7hJ0kA5zB2cV9bN4mQ8w= loaded"),
            "box key <b64> loaded"
        );
    }

    #[test]
    fn object_keys_after_a_drive_bucket_are_replaced() {
        assert_eq!(
            s("Put d-abc123/photos/2026/img 01.jpg"),
            "Put d-abc123/<key> 01.jpg"
        );
        assert_eq!(
            s("d-x9/a/b: slot 2: io error"),
            "d-x9/<key>: slot 2: io error"
        );
        assert_eq!(
            s("{\"bucket\":\"d-q1\",\"key\":\"tax/2026.pdf\"}"),
            "{\"bucket\":\"d-q1\",\"key\":\"<key>\"}"
        );
        assert_eq!(s("prefix=invoices/ listed"), "prefix=<key> listed");
    }

    #[test]
    fn email_addresses_are_replaced() {
        assert_eq!(
            s("report from a.b+c@example.org: x"),
            "report from <email>: x"
        );
    }

    #[test]
    fn customer_ips_become_keyed_tags_and_infrastructure_ips_stay() {
        let t = tag(&Ipv4Addr::new(84, 23, 4, 5).octets());
        assert_eq!(
            s("GET from 84.23.4.5:51234 refused"),
            format!("GET from ip:{t}:51234 refused")
        );
        let t6 = tag(&"2a02:8070:1:2::99".parse::<Ipv6Addr>().unwrap().octets());
        assert_eq!(
            s("client [2a02:8070:1:2::99]:443"),
            format!("client [ip:{t6}]:443")
        );
        for keep in [
            "eth0: dhcp 10.0.2.15/24 via Some(10.0.2.2)",
            "eth0: 203.0.113.10/32",
            "peer 95.216.1.2:7000 up",
            "listening on 0.0.0.0:9000 and [::]:9000",
            "fe80::1 is the gateway; fd00::5 too",
            "127.0.0.1:9100",
            "169.254.169.254:80",
        ] {
            assert_eq!(s(keep), keep, "{keep}");
        }
    }

    /// TESTREVIEW27 (scrub.rs:681): two forms leaked - a customer address glued to a word by a
    /// colon (`client:84.23.4.5`: the run starts at the colon after a word; `src:84.23.4.5`: it
    /// starts at the hex digit `c`), and a hex secret written `0x` and 64 digits (the hex rule
    /// skipped a run after an alphanumeric). Both are taken; times, MAC addresses, the node's own
    /// and private addresses stay.
    #[test]
    fn a_secret_or_ip_glued_to_a_word_and_colon_does_not_survive() {
        let t = tag(&Ipv4Addr::new(84, 23, 4, 5).octets());
        assert_eq!(
            s("client:84.23.4.5 refused"),
            format!("client:ip:{t} refused")
        );
        assert_eq!(s("src:84.23.4.5:443"), format!("src:ip:{t}:443"));
        let t6 = tag(&"2a02:8070:1:2::99".parse::<Ipv6Addr>().unwrap().octets());
        assert_eq!(s("peer:2a02:8070:1:2::99 x"), format!("peer:ip:{t6} x"));
        let hex = "3fa9c1d2e4b5a6978877665544332211aabbccddeeff00112233445566778899";
        assert_eq!(
            s(&format!("loaded 0x{hex} now")),
            "loaded 0x3fa9c1d2... now"
        );
        for keep in [
            "at 2026-10-10T12:00:00.123Z",
            "mac 52:54:00:12:34:56",
            "eth0:up",
            "peer:95.216.1.2 up",
            "n:10.0.2.15",
            "x0x3fa9c1d2",
        ] {
            assert_eq!(s(keep), keep, "{keep}");
        }
    }

    #[test]
    fn ordinary_lines_pass_unchanged() {
        for keep in [
            "mounted /dev/vdb (azlin-data0) at /data/azlin-data0",
            "/data/azlin-data0/volumes/vol-000123.dat: 4096 bytes",
            "thread 'main' panicked at core::fmt::Display for azinit::s3d::control:",
            "2026-10-10T12:00:00.123Z INFO  [n1] started: release v0.9.3 on s3 0.0.0.0:9000",
            "boot 6c2e1f7a-1b2c-4d5e-8f90-123456789abc phase serving",
            "[    5.140900] NET: Registered PF_PACKET protocol family",
            "sntp: 0.pool.ntp.org: 1790000000 (was 1789999999, +1 s)",
            "ThreadPoolBuildError at upgrade v2.1.0 (slot b)",
            "",
        ] {
            assert_eq!(s(keep), keep);
        }
    }

    #[test]
    fn no_planted_secret_or_customer_ip_survives_and_nothing_panics() {
        let mut rng = Rng(0xA5A5_5A5A_1234_5678);
        let templates = [
            "seed = \"base64:{}\"",
            "Authorization: Bearer {}",
            "token={}&next=1",
            "{\"control_token\":\"{}\"}",
            "probe {} answered 401",
            "key material {} loaded",
            "admin token {}",
        ];
        for _ in 0..3_000 {
            let secret = match rng.next_u64() % 4 {
                0 => rng.b64(44, false),
                1 => rng.b64(43, true),
                2 => rng.hex(64),
                _ => format!(
                    "eyJ{}.{}.{}",
                    rng.b64(30, true),
                    rng.b64(40, true),
                    rng.b64(43, true)
                ),
            };
            let line = rng.pick(&templates).replace("{}", &secret);
            let out = s(&line);
            let leaked_tail = secret.get(8..).unwrap_or("");
            assert!(!out.contains(leaked_tail), "{line:?} -> {out:?}");
        }
        for _ in 0..3_000 {
            let a = Ipv4Addr::new(
                (rng.next_u64() % 200) as u8 + 1,
                rng.next_u64() as u8,
                rng.next_u64() as u8,
                rng.next_u64() as u8,
            );
            let ip = IpAddr::V4(a);
            let line = format!(
                "{} {a}:{} done",
                rng.pick(&["from", "client", "(peer"]),
                1024
            );
            let out = s(&line);
            if super::special(ip) || own(ip) {
                assert_eq!(out, line);
            } else {
                assert!(!out.contains(&a.to_string()), "{line:?} -> {out:?}");
            }
        }
        for _ in 0..20_000 {
            let n = (rng.next_u64() % 80) as usize;
            let line: String = (0..n)
                .map(|_| {
                    let pool = "aZ09:./=+-_@\"' {}[]()<>dxeyJ€ü\u{1F600}";
                    pool.chars()
                        .nth((rng.next_u64() % pool.chars().count() as u64) as usize)
                        .unwrap_or('x')
                })
                .collect();
            let _ = s(&line);
        }
    }

    /// X-DELTA-OPS-CMD-27: the secrets store's private key (`AGE-SECRET-KEY-1...`) is a secret
    /// wherever it stands in a line - the scrubber redacted by the name of a key only, and an
    /// identity printed after a word that is no key name went through both scrubbers whole. The
    /// token server's `--cash-key` and `--acme-account-key` match none of the names either.
    #[test]
    fn x_delta_ops_cmd_27_an_age_identity_and_the_cash_and_account_keys_are_scrubbed() {
        let key = "AGE-SECRET-KEY-1QQPQ5Z4C8M0N7V3R6X9W2Y5T8U1I4O7P0A3S6D9F2G5H8J1K4L7ZXCVBNM";
        for line in [
            format!("recovery {key} kept"),
            format!("error: {key}"),
            key.to_string(),
        ] {
            for out in [s(&line), scrub_secrets(&line)] {
                assert!(!out.contains("QQPQ5Z4C8M0N"), "{line:?} -> {out:?}");
                assert!(
                    out.contains("AGE-SECRET-KEY-<redacted>"),
                    "{line:?} -> {out:?}"
                );
            }
        }
        for (line, value) in [
            (
                "unknown argument --cash-key=Y2FzaC1rZXktdmFsdWU=",
                "Y2FzaC1rZXk",
            ),
            ("--acme-account-key=MC4CAQAwBQYDK2VwBCIEIA", "MC4CAQAw"),
            ("cash_key: abcdef123", "abcdef123"),
            ("acme_account_key=xyz789", "xyz789"),
        ] {
            for out in [s(line), scrub_secrets(line)] {
                assert!(out.contains("<redacted>"), "{line:?} -> {out:?}");
                assert!(!out.contains(value), "{line:?} -> {out:?}");
            }
        }
        // a line that names no secret is left as it was
        assert_eq!(
            scrub_secrets("sent 3 secrets to the Worker"),
            "sent 3 secrets to the Worker"
        );
        assert_eq!(
            scrub_secrets("AGE-SECRET-KEY- is the prefix"),
            "AGE-SECRET-KEY- is the prefix"
        );
    }

    /// A name of a disk or of a server, written by somebody else, stands in one line and shows all of itself.
    #[test]
    fn a_value_of_somebody_else_steers_no_line() {
        for (letter, number) in [
            ('\n', "000a"),
            ('\u{1b}', "001b"),
            ('\u{61c}', "061c"),
            ('\u{200b}', "200b"),
            ('\u{2028}', "2028"),
            ('\u{202e}', "202e"),
            ('\u{feff}', "feff"),
        ] {
            assert_eq!(visible(&format!("a{letter}b")), format!("a\\u{number}b"));
        }
        // the letters without width of Persian and Hindi
        assert_eq!(visible("\u{200c}\u{200d}\u{e4}"), "\u{200c}\u{200d}\u{e4}");
        assert_eq!(visible_lines("a\r\nb\tc\u{2029}"), "a\nb\tc\\u2029");
    }
}
