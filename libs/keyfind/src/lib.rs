//! Private keys in bytes: where they are and whether they are encrypted, never what they are.
//!
//! [`scan`] reads text (a file, a blob of a git history, a value of a config) and reports each
//! private key it finds as a [`Hit`]: the kind, the line it starts on, and whether it is encrypted
//! when the format tells. A hit holds no byte of the key. [`name_hint`] says whether a file name is
//! one that private keys usually have (`id_ed25519`, `server.pem`, `deploy.ppk`).
//!
//! The scan is capped ([`Limits`]): at most `max_bytes` are read (the rest is reported as
//! [`Scan::truncated`]), and at most `max_hits` hits are kept. Input that is no text is read as
//! text with the bytes that are not UTF-8 replaced; a marker is ASCII, so it is still found.
//!
//! A key is found by its marker anywhere in a line, so a key inside a JSON string or a YAML block
//! (`"-----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl..."`) is found as well.

/// The kinds of private key the scan knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `-----BEGIN OPENSSH PRIVATE KEY-----` (`openssh-key-v1`).
    OpenSsh,
    /// `-----BEGIN RSA PRIVATE KEY-----`, `DSA`, `EC` (the legacy PEM forms); the label.
    Pem(String),
    /// `-----BEGIN PRIVATE KEY-----` or `-----BEGIN ENCRYPTED PRIVATE KEY-----` (PKCS#8).
    Pkcs8,
    /// `PuTTY-User-Key-File-2:` or `-3:`.
    Putty,
    /// `-----BEGIN PGP PRIVATE KEY BLOCK-----`.
    Pgp,
}

/// One private key in the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub kind: Kind,
    /// The line the key starts on, counted from 1.
    pub line: u32,
    /// `Some(true)`: protected by a passphrase; `Some(false)`: readable by anyone who reads the
    /// file; `None`: the format does not say, or the key is cut off.
    pub encrypted: Option<bool>,
    /// A key follows the marker. The marker alone stands in the comments and the code of libraries that read and write keys.
    pub has_body: bool,
}

/// What [`scan`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub hits: Vec<Hit>,
    /// The input was longer than `max_bytes`, or had more than `max_hits` keys.
    pub truncated: bool,
}

/// The caps of a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_hits: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_bytes: 4 * 1024 * 1024, max_hits: 64 }
    }
}

/// What a file name says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameHint {
    /// The default names of `ssh-keygen` (`id_rsa`, `id_ed25519`, `id_ecdsa_sk`, ...).
    SshDefault,
    /// `.pem`, `.key`, `.p8`: often a private key, sometimes a certificate.
    KeyFile,
    /// `.ppk`: a PuTTY key.
    Putty,
}

/// The bytes of the OpenSSH body that are read to tell the cipher: the magic and the first string.
const OPENSSH_HEAD: usize = 64;

fn decode_value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// The first `want` bytes of standard base64 text, whitespace skipped; stops at `=` or at any other
/// character.
fn decode_head(text: &str, want: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(want);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        let Some(v) = decode_value(c) else { break };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
            if out.len() >= want {
                break;
            }
        }
    }
    out
}

/// Whether the OpenSSH key whose base64 body is `body` is encrypted: its cipher is not `none`.
fn openssh_encrypted(body: &str) -> Option<bool> {
    let head = decode_head(body, OPENSSH_HEAD);
    let rest = head.strip_prefix(b"openssh-key-v1\0".as_slice())?;
    let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let cipher = rest.get(4..4 + length)?;
    Some(cipher != b"none")
}

/// The base64 body after a marker: the following lines of the text, or, for a key inside one line
/// (a JSON string), the rest of that line with its `\n` escapes.
fn body_after(lines: &[&str], index: usize, column_end: usize) -> String {
    let rest = &lines[index][column_end..];
    if rest.contains("\\n") {
        return rest.split("\\n").skip(1).take_while(|part| !part.contains("-----")).collect::<String>().replace("\\/", "/");
    }
    lines.iter().skip(index + 1).take(64).take_while(|l| !l.contains("-----END")).map(|l| l.trim()).collect()
}

/// The most bytes of a line that are read behind a marker: a script may be one line of megabytes.
const LINE_READ: usize = 16 * 1024;

/// Whether what follows the marker at `column_end` of a line holds the text of a key: a long run of base64 with letters of both cases and digits, or
/// lines and strings of nothing but base64 that together are as long as the shortest key. It ends at the next marker of any kind.
fn has_body(lines: &[&str], index: usize, column_end: usize) -> bool {
    const LEAST: usize = 40;
    let is_base64 = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
    let mut short_lines = 0;
    for (at, line) in lines.iter().enumerate().skip(index).take(32) {
        let part = if at == index { &line[column_end..] } else { line };
        let part = &part[..part.floor_char_boundary(LINE_READ)];
        let end = ["-----END", "-----BEGIN"].iter().filter_map(|marker| part.find(marker)).min();
        // PHP writes `/` as `\/` into JSON.
        for piece in part[..end.unwrap_or(part.len())].replace("\\/", "/").replace("\\r", "\n").replace("\\n", "\n").split('\n') {
            let is_key = |run: &str| run.len() >= LEAST && [char::is_uppercase, char::is_lowercase, |c: char| c.is_ascii_digit()].iter().all(|kind| run.contains(*kind));
            // The head of a key that has a passphrase stands in no comment.
            if piece.starts_with("Proc-Type:") || piece.split(|c| !is_base64(c)).any(is_key) {
                return true;
            }
            let bare = piece.trim_matches(|c: char| c.is_whitespace() || "\"'`+.,;*#>".contains(c));
            if bare.len() >= 16 && bare.chars().all(is_base64) {
                short_lines += bare.len();
            }
        }
        if short_lines >= LEAST {
            return true;
        }
        if end.is_some() {
            break;
        }
    }
    false
}

/// The markers of private keys in a line, each with its label (`RSA`, `OPENSSH`, empty for PKCS#8) and the place behind it. A line may have several: a
/// certificate and its key in one JSON text, or code that looks for a marker and a key after it.
fn markers(line: &str) -> Vec<(&str, usize)> {
    const BEGIN: &str = "-----BEGIN ";
    let mut found = Vec::new();
    for (at, _) in line.match_indices(BEGIN) {
        let start = at + BEGIN.len();
        let Some(length) = line[start..].find("-----").filter(|length| *length <= 80) else { continue };
        let words = &line[start..start + length];
        let words = words.strip_suffix(" BLOCK").unwrap_or(words);
        let Some(label) = words.strip_suffix("PRIVATE KEY") else { continue };
        if label.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b' ' | b'-' | b'_')) {
            found.push((label.trim(), start + length + 5));
        }
    }
    found
}

/// The private keys in `bytes`.
#[must_use]
pub fn scan(bytes: &[u8], limits: &Limits) -> Scan {
    let truncated_bytes = bytes.len() > limits.max_bytes;
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(limits.max_bytes)]);
    let lines: Vec<&str> = text.lines().collect();
    let mut scan = Scan { hits: Vec::new(), truncated: truncated_bytes };
    for (index, line) in lines.iter().enumerate() {
        let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let mut found: Vec<Hit> = markers(line).into_iter().take(limits.max_hits.saturating_add(1)).map(|(label, end)| {
            let (kind, encrypted) = match label {
                "OPENSSH" => (Kind::OpenSsh, openssh_encrypted(&body_after(&lines, index, end))),
                "" => (Kind::Pkcs8, Some(false)),
                "ENCRYPTED" => (Kind::Pkcs8, Some(true)),
                "PGP" => (Kind::Pgp, None),
                label => {
                    let rest = &line[end..];
                    let window: Vec<&str> = if rest.contains("\\n") { rest.split("\\n").take(4).collect() } else { lines.iter().skip(index + 1).take(3).copied().collect() };
                    (Kind::Pem(label.to_string()), Some(label.starts_with("ENCRYPTED") || window.iter().any(|l| l.contains("Proc-Type: 4,ENCRYPTED"))))
                }
            };
            Hit { kind, line: number, encrypted, has_body: has_body(&lines, index, end) }
        }).collect();
        if line.trim_start().starts_with("PuTTY-User-Key-File-") || line.contains("\"PuTTY-User-Key-File-") {
            let encryption = lines.iter().skip(index + 1).take(3).find_map(|l| l.trim().strip_prefix("Encryption:")).map(str::trim);
            // Its marker is the first line of a file and stands in no comment.
            found.push(Hit { kind: Kind::Putty, line: number, encrypted: encryption.map(|e| e != "none"), has_body: true });
        }
        for hit in found {
            if scan.hits.len() >= limits.max_hits {
                scan.truncated = true;
                return scan;
            }
            scan.hits.push(hit);
        }
    }
    scan
}

/// What the name of a file says about it. A `.pub` file is a public key and says nothing.
#[must_use]
pub fn name_hint(path: &str) -> Option<NameHint> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".pub") {
        return None;
    }
    if ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", "id_ecdsa_sk", "id_ed25519_sk", "id_xmss", "id_mldsa44_ed25519"].contains(&lower.as_str()) {
        return Some(NameHint::SshDefault);
    }
    if lower.ends_with(".ppk") {
        return Some(NameHint::Putty);
    }
    if lower.ends_with(".pem") || lower.ends_with(".key") || lower.ends_with(".p8") {
        return Some(NameHint::KeyFile);
    }
    None
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
