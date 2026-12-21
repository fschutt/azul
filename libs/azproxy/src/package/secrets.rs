//! The secret detector (DESIGN 2.4, rules S1 to S6 and the known prefixes). One module for every program that asks "is there a
//! secret in these files": `azproxy package` (the working tree and the git history of a repository) and the SSH-key audit of
//! AzWorkspace. It needs only `std`, so it can move into a crate of its own when a second program links it.
//!
//! The private keys are found by `azlin-keyfind`, the finder of the SSH-key audit of AzWorkspace (one detector for both); the rest
//! (tokens, passwords, `.env`) is here.
//!
//! A finding names the place (file, line, the commit for history) and the kind, and never the value: the value is not copied out of
//! the line it was found in. A finding is [`Class::Live`] (a secret that works for whoever reads it: refused by default) or
//! [`Class::Public`] (a key that is public by design, such as a browser key of a map service: a warning).
//!
//! What it looks for:
//! - private keys (keyfind): OpenSSH, PEM, PKCS#8, PuTTY, PGP, also inside a JSON string; `id_rsa`-style names, `.ppk` and keystores;
//! - tokens by their known prefixes: Stripe, AWS, GitHub, GitLab, Slack, Google, SendGrid, Anthropic, OpenAI;
//! - assignments of a literal to a name that says password, secret, token or key (`.env`, PHP arrays, `$cfg['x']['password']` and `define`,
//!   JSON, YAML, URLs), in English and German; a value with `$`, `(` or `|` in it is one too where it cannot be code;
//! - `mysql://user:password@host`, `IDENTIFIED BY '...'` and a literal password in `new PDO(...)`, `mysqli_connect(...)`, over several lines too;
//! - `.env` files (not `.env.example`).
//!
//! Placeholders (`secret`, `changeme`, `your_key_here`, `env('X')`, `${X}`, `xxxx`, `password2`) are not findings.
//!
//! The history is scanned by blob, not by diff: one `git log --raw` (tree ids only, no file contents) lists every blob that a
//! commit of any branch or tag added, with the commit and the path; each distinct blob is then read once through
//! `git cat-file --batch` and scanned like a file. A blob with a finding is checked against the tree of every ref, so a finding
//! says which commits added it and which branches and tags still hold it. The values of the findings in the history are kept in
//! [`Values`] (never printed, never in a [`Finding`]) for the replace file of the history rewrite (`cleanup`). That scan is
//! the module `history`.

use std::io::Read;

use azlin_keyfind as keyfind;

use super::phpscan;

/// Whether a finding is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// A secret: refused until it is moved, removed from history, or marked public by design.
    Live,
    /// Public by design (a browser key): a warning.
    Public,
    /// Shown in the report, not refused: a name that says password or token with a plain word in a file of program code
    /// (`'password' => 'hashed'`; a file of settings, or a line about a database or mail account, is [`Class::Live`] whatever the
    /// value), and what is found in the code of a package manager or of the framework.
    Listed,
}

/// One secret, by place and kind. It never holds the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    /// From 1; 0 for a finding about the file as a whole (its name).
    pub line: usize,
    pub kind: &'static str,
    pub class: Class,
    /// The first commit (12 hex digits) that added it, for a finding in history.
    pub commit: Option<String>,
    /// For a finding in history: where else the blob was, and who still holds it.
    pub seen: Option<Box<Seen>>,
}

/// Where a blob of the history was: the commits that added it, its paths, and the refs whose tree still holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The commits (12 hex digits) that added the blob, oldest first, at most [`MAX_SEEN`].
    pub commits: Vec<String>,
    /// How many commits added it (more than `commits` holds when the cap was reached).
    pub commit_count: usize,
    /// Every path the blob had, at most [`MAX_SEEN`] (the first is the path of the finding).
    pub paths: Vec<String>,
    /// The branches and tags (`refs/heads/main`, `refs/tags/v1`) whose tree still holds the blob.
    pub refs: Vec<String>,
}

/// The most commits and paths kept for one blob.
pub const MAX_SEEN: usize = 64;

impl Finding {
    /// A finding in the working tree.
    #[must_use]
    pub fn new(path: &str, line: usize, kind: &'static str, class: Class) -> Finding {
        Finding { path: path.to_string(), line, kind, class, commit: None, seen: None }
    }

    /// Whether the kind is about the whole file (its name), so the history rewrite removes the file.
    #[must_use]
    pub fn whole_file(&self) -> bool {
        self.line == 0
    }

    /// `path:line`, or `commit:path:line` for history.
    #[must_use]
    pub fn place(&self) -> String {
        match &self.commit {
            Some(commit) => format!("{commit}:{}:{}", self.path, self.line),
            None => format!("{}:{}", self.path, self.line),
        }
    }

    /// Whether one of `acks` (`--secret-ok`) names this finding: `PATH`, `PATH:LINE`, `COMMIT:PATH` or `COMMIT:PATH:LINE`.
    #[must_use]
    pub fn acked(&self, acks: &[String]) -> bool {
        let line = format!("{}:{}", self.path, self.line);
        acks.iter().any(|ack| {
            *ack == self.path || *ack == line || *ack == self.place() || self.commit.as_ref().is_some_and(|commit| *ack == format!("{commit}:{}", self.path))
        })
    }
}

/// The caps of a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanLimits {
    /// The most findings kept; the rest are counted.
    pub max_findings: usize,
    /// The most bytes of blobs read from the history (each distinct blob counts once).
    pub max_history_bytes: u64,
    /// The longest line looked at (a longer one is looked at up to here).
    pub max_line_bytes: usize,
    /// The largest blob of the history that is read; a larger one is judged by its name only.
    pub max_blob_bytes: u64,
    /// The most distinct blobs of the history that are looked at.
    pub max_blobs: usize,
    /// The most branches and tags whose trees are checked for the blobs with findings.
    pub max_refs: usize,
}

pub const DEFAULT_SCAN: ScanLimits =
    ScanLimits { max_findings: 1000, max_history_bytes: 512 * 1024 * 1024, max_line_bytes: 1024 * 1024, max_blob_bytes: 4 * 1024 * 1024, max_blobs: 1_000_000, max_refs: 200 };
pub const HARD_SCAN: ScanLimits = ScanLimits {
    max_findings: 100_000,
    max_history_bytes: 8 * 1024 * 1024 * 1024,
    max_line_bytes: 16 * 1024 * 1024,
    max_blob_bytes: 256 * 1024 * 1024,
    max_blobs: 20_000_000,
    max_refs: 10_000,
};

impl Default for ScanLimits {
    fn default() -> ScanLimits {
        DEFAULT_SCAN
    }
}

impl ScanLimits {
    #[must_use]
    pub fn capped(self) -> ScanLimits {
        ScanLimits {
            max_findings: self.max_findings.clamp(1, HARD_SCAN.max_findings),
            max_history_bytes: self.max_history_bytes.clamp(1, HARD_SCAN.max_history_bytes),
            max_line_bytes: self.max_line_bytes.clamp(64, HARD_SCAN.max_line_bytes),
            max_blob_bytes: self.max_blob_bytes.clamp(1, HARD_SCAN.max_blob_bytes),
            max_blobs: self.max_blobs.clamp(1, HARD_SCAN.max_blobs),
            max_refs: self.max_refs.clamp(1, HARD_SCAN.max_refs),
        }
    }
}

/// A finding about the name of a file: `.env`, `id_rsa`, a keystore.
#[must_use]
pub fn scan_name(path: &str) -> Option<Finding> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    let kind = if lower == ".env" || (lower.starts_with(".env.") && !["example", "sample", "dist", "template", "defaults", "default"].iter().any(|end| lower.ends_with(end))) {
        "env-file"
    } else if keyfind::name_hint(path) == Some(keyfind::NameHint::SshDefault) {
        "ssh-private-key-file"
    } else if keyfind::name_hint(path) == Some(keyfind::NameHint::Putty) {
        "putty-key-file"
    } else if [".p12", ".pfx", ".jks", ".keystore"].iter().any(|end| lower.ends_with(end)) {
        "keystore-file"
    } else {
        return None;
    };
    Some(Finding::new(path, 0, kind, Class::Live))
}

/// The values of the live findings of the history, for the replace file of the history rewrite, each with the places
/// (`path:line` in the blob) where it was found. It never prints them: its `Debug` says how many there are, and nothing reads the
/// values but [`Values::lines`].
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Values {
    values: Vec<(Vec<u8>, Vec<String>)>,
    /// Values that were left out: longer than [`MAX_VALUE_BYTES`], with a line break, or over the cap.
    pub left_out: usize,
}

/// The longest value kept for the replace file.
pub const MAX_VALUE_BYTES: usize = 4096;

impl std::fmt::Debug for Values {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Values({} kept, {} left out)", self.values.len(), self.left_out)
    }
}

impl Values {
    pub(crate) fn keep(&mut self, value: &[u8], place: String, cap: usize) {
        if value.is_empty() {
            return;
        }
        if let Some((_, places)) = self.values.iter_mut().find(|(known, _)| known == value) {
            if !places.contains(&place) && places.len() < MAX_SEEN {
                places.push(place);
            }
            return;
        }
        if value.len() > MAX_VALUE_BYTES || value.contains(&b'\n') || value.contains(&b'\r') || self.values.len() >= cap {
            self.left_out += 1;
            return;
        }
        self.values.push((value.to_vec(), vec![place]));
    }

    /// Takes the values of `other` as well.
    pub(crate) fn append(&mut self, mut other: Values) {
        self.left_out += other.left_out;
        self.values.append(&mut other.values);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// The values found at a place that `wanted` takes (`path:line`), for the files of `cleanup` (mode 0600). Never for a
    /// terminal or a report.
    pub fn lines<'a>(&'a self, wanted: &'a dyn Fn(&str) -> bool) -> impl Iterator<Item = &'a [u8]> + 'a {
        self.values.iter().filter(move |(_, places)| places.iter().any(|place| wanted(place))).map(|(value, _)| value.as_slice())
    }
}

/// The findings in the bytes of one file (and in its name). A file with a NUL byte in its first 8000 bytes is binary: only its name
/// is looked at.
#[must_use]
pub fn scan_file(path: &str, bytes: &[u8], limits: ScanLimits) -> Vec<Finding> {
    scan_bytes(path, bytes, limits, None)
}

/// [`scan_file`] for a file that is too large to be held: read in parts that end at a line.
///
/// # Errors
///
/// The error of the disk.
pub fn scan_large(path: &str, mut file: impl Read, part: usize, limits: ScanLimits) -> std::io::Result<Vec<Finding>> {
    let mut out: Vec<Finding> = scan_name(path).into_iter().collect();
    let (mut held, mut lines) = (Vec::new(), 0usize);
    loop {
        let before = held.len();
        let read = file.by_ref().take(part as u64).read_to_end(&mut held)?;
        // A line that goes on: its start stays for the next part, unless it is as long as a part itself.
        let end = if read == 0 || held.len() > 4 * part { held.len() } else { held[before..].iter().rposition(|&byte| byte == b'\n').map_or(0, |at| before + at + 1) };
        for mut finding in scan_bytes(path, &held[..end], limits, None).into_iter().filter(|finding| finding.line > 0) {
            finding.line += lines;
            out.push(finding);
        }
        lines += held[..end].iter().filter(|&&byte| byte == b'\n').count();
        held.drain(..end);
        if read == 0 || out.iter().filter(|finding| finding.class == Class::Live).count() > limits.capped().max_findings {
            return Ok(out);
        }
    }
}

/// [`scan_file`], and the values of the live findings go into `values`.
pub(crate) fn scan_bytes(path: &str, bytes: &[u8], limits: ScanLimits, mut values: Option<&mut Values>) -> Vec<Finding> {
    let limits = limits.capped();
    let mut out: Vec<Finding> = scan_name(path).into_iter().collect();
    let wide = from_utf_16(bytes);
    let bytes = wide.as_deref().unwrap_or(bytes);
    let binary = bytes[..bytes.len().min(8000)].contains(&0);
    let browser = is_browser_file(path);
    let program = super::detect::is_php_path(path) || browser || [".test", ".css", ".scss", ".less"].iter().any(|end| path.to_ascii_lowercase().ends_with(end));
    let settings = names_settings(path);
    let (mut live, mut others) = (0usize, 0usize);
    // The whole file once more for the keys: keyfind reads the lines after a marker and says whether the key is encrypted.
    let keys = keyfind::scan(bytes, &keyfind::Limits { max_bytes: bytes.len().max(1), max_hits: limits.max_findings });
    // The places of passwords in calls over several lines; one in one line is found with the line.
    let calls = if super::detect::is_php_path(path) && !binary { connect_arguments(bytes) } else { Vec::new() };
    let mut offset = 0usize;
    let translates = is_translation(path);
    let encrypted = |line: usize| keys.hits.iter().any(|hit| hit.line as usize == line && hit.encrypted == Some(true));
    for (at, line) in bytes.split(|&byte| byte == b'\n').enumerate() {
        // Only what is refused counts: a file full of harmless words must not hide a secret behind them.
        if live >= limits.max_findings {
            break;
        }
        // Whether the line names an account; read once for a line, however many values it has.
        let mut account: Option<bool> = None;
        let mut on_line: Vec<(&'static str, usize)> = Vec::new();
        let line_start = offset;
        offset += line.len() + 1;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        for (kind, class, span) in pieces(line, limits.max_line_bytes, browser, binary).into_iter().chain(calls.iter().filter(|(start, _)| (line_start..offset).contains(start)).map(|&(start, end)| ("db-password", Class::Live, (end <= line_start + line.len()).then(|| (start - line_start, end - line_start))))) {
            let text = span.map_or(&b""[..], |(start, end)| &line[start..end]);
            // A program for the browser that a tool made has long lines, and `settings.min.js` is the page of the settings.
            let made = browser && line.len() > 1000;
            let code = program && (!settings || made);
            if program && BY_NAME.contains(&kind) && span.is_some_and(|(start, _)| is_no_text(line, start, text)) {
                continue;
            }
            if program && kind == "private-key" && !has_key_after_mark(bytes, line_start) {
                continue;
            }
            // In a file of settings only a type is no password.
            let a_type = program && BY_NAME.contains(&kind) && TYPE_WORDS.contains(&String::from_utf8_lossy(text).as_ref());
            let is_word = class == Class::Live && span.is_some() && (((a_type || (code && is_word_of_code(kind, text, browser))) && !*account.get_or_insert_with(|| names_account(line))) || ((translates || made) && BY_NAME.contains(&kind) && !text.iter().any(u8::is_ascii_digit)));
            let class = if is_word { Class::Listed } else { class };
            if let (Some(values), Some((start, end)), Class::Live) = (values.as_deref_mut(), span, class) {
                values.keep(&line[start..end], format!("{path}:{}", at + 1), limits.max_findings);
            }
            let kind = if kind == "private-key" && encrypted(at + 1) { "private-key-encrypted" } else { kind };
            if let Some((_, known)) = on_line.iter().find(|(known, _)| *known == kind) {
                // One finding for a kind and a line, and the worst of them counts.
                if class == Class::Live && out[*known].class != Class::Live {
                    out[*known].class = Class::Live;
                    live += 1;
                }
                continue;
            }
            if class == Class::Live {
                live += 1;
            } else {
                others += 1;
                if others > limits.max_findings {
                    continue;
                }
            }
            on_line.push((kind, out.len()));
            out.push(Finding::new(path, at + 1, kind, class));
        }
    }
    out
}

/// The kinds that a name announces and no form of the value proves.
pub static BY_NAME: [&str; 6] = ["password", "secret", "token", "api-key", "sql-password", "url-password"];

/// The kinds that the form of the value proves: a key like that is one wherever it stands, also in the code of a package.
#[must_use]
pub fn is_proven(kind: &str) -> bool {
    PREFIXES.iter().any(|prefix| prefix.kind == kind && prefix.class == Class::Live)
}

/// The kinds and places of one line: in pieces that overlap when it is longer than `max` (a program in one line), and only what has a form
/// of its own in a binary file.
fn pieces(line: &[u8], max: usize, browser: bool, binary: bool) -> Hits {
    const OVERLAP: usize = 8 * 1024;
    let scan = |piece: &[u8]| {
        if binary {
            let mut out = Vec::new();
            prefixed(piece, &mut out);
            return out;
        }
        scan_line_spans(piece, browser)
    };
    if line.len() <= max {
        return scan(line);
    }
    let step = max.saturating_sub(OVERLAP).max(1);
    let mut out: Hits = Vec::new();
    let mut from = 0;
    while from < line.len() {
        let to = line.len().min(from + max);
        for (kind, class, span) in scan(&line[from..to]) {
            let hit = (kind, class, span.map(|(start, end)| (from + start, from + end)));
            if !out.contains(&hit) && out.len() < 10_000 {
                out.push(hit);
            }
        }
        if to == line.len() {
            break;
        }
        from += step;
    }
    out
}

/// A text in UTF-16 (with its mark at the start), as Windows writes one, in UTF-8.
fn from_utf_16(bytes: &[u8]) -> Option<Vec<u8>> {
    let little = match bytes {
        [0xff, 0xfe, ..] => true,
        [0xfe, 0xff, ..] => false,
        _ => return None,
    };
    let units = bytes[2..].chunks_exact(2).map(|pair| if little { u16::from_le_bytes([pair[0], pair[1]]) } else { u16::from_be_bytes([pair[0], pair[1]]) });
    Some(char::decode_utf16(units).map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)).collect::<String>().into_bytes())
}

/// Whether a value in a program is no text at all: in PHP and JavaScript a text has quotes, so a word without them is a name, or a part of a
/// sentence in a comment (`// First pass: create the folders`). One with digits and letters and no sign of code stays: `# password: ab12cd34`.
fn is_no_text(line: &[u8], start: usize, value: &[u8]) -> bool {
    if start > 0 && matches!(line[start - 1], b'\'' | b'"' | b'`') {
        return false;
    }
    let digit = value.iter().any(u8::is_ascii_digit);
    let small = value.iter().any(u8::is_ascii_lowercase);
    !(digit && small) || value.iter().any(|byte| b"[](){}.;:,=<>/\\?$".contains(byte))
}

/// Whether a key comes after the first line of one that stands at `at` in a program: 32 signs of base64 in a row within the next 400 bytes.
/// Code that reads and writes keys has their first line in a text, and nothing after it.
fn has_key_after_mark(bytes: &[u8], at: usize) -> bool {
    let line = &bytes[at.min(bytes.len())..];
    let Some(mark) = find(line, b"-----BEGIN", 0).or_else(|| find(line, b"PuTTY-User-Key-File", 0)) else { return true };
    let after = line[mark + 10..].iter().position(|&byte| byte == b'-').map_or(mark + 10, |end| mark + 10 + end);
    let mut run = 0;
    line[after..].iter().take(400).any(|&byte| {
        run = if byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/' { run + 1 } else { 0 };
        run >= 32
    })
}

/// Whether a program has the first line of a private key in it and no key: the packer asks for such a file by name (`[package] allow`).
#[must_use]
pub fn has_marks_only(path: &str, bytes: &[u8]) -> bool {
    if !(super::detect::is_php_path(path) || is_browser_file(path)) || find(bytes, b"PRIVATE KEY", 0).is_none() {
        return false;
    }
    let mut from = 0;
    while let Some(at) = find(bytes, b"-----BEGIN", from) {
        if has_key_after_mark(bytes, at) && find(&bytes[at..bytes.len().min(at + 60)], b"PRIVATE KEY", 0).is_some() {
            return false;
        }
        from = at + 1;
    }
    true
}

/// Whether a file holds the words of another language, by its place or its ending: `'Password' => 'Passwort'` is no password there.
fn is_translation(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let folder = lower.split('/').rev().skip(1).any(|part| ["languages", "language", "lang", "locale", "locales", "i18n", "l10n", "translations"].contains(&part));
    [".l10n.php", ".po", ".pot"].iter().any(|end| lower.ends_with(end)) || (folder && !names_settings(path))
}

/// The places of a written password in a call that opens a database, without its quotes, wherever its arguments stand.
fn connect_arguments(bytes: &[u8]) -> Vec<(usize, usize)> {
    if ![&b"connect"[..], b"mysqli", b"PDO", b"pdo"].iter().any(|word| find(bytes, word, 0).is_some()) {
        return Vec::new();
    }
    let tokens = phpscan::lex(bytes, true).tokens;
    let mut out = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let phpscan::Tok::Ident(name) = &token.tok else { continue };
        let Some((_, index)) = CONNECT_CALLS.iter().find(|(known, _)| name.eq_ignore_ascii_case(known)) else { continue };
        if !matches!(tokens.get(at + 1).map(|token| &token.tok), Some(phpscan::Tok::Op("("))) {
            continue;
        }
        if let Some((from, to)) = phpscan::argument(&tokens, at + 1, *index) {
            if let (1, phpscan::Tok::Str(Some(value))) = (to - from, &tokens[from].tok) {
                if literal_value(value.as_bytes(), Quote::Single) {
                    out.push((tokens[from].start + 1, tokens[from].end.saturating_sub(1)));
                }
            }
        }
    }
    out
}

/// The calls that open a database, and the place of the password among their arguments.
static CONNECT_CALLS: [(&str, usize); 6] = [("pdo", 2), ("mysqli", 2), ("mysqli_connect", 2), ("mysql_connect", 2), ("mysql_pconnect", 2), ("mysqli_real_connect", 3)];

/// Whether the name of a file, or a folder `config` above it, says that it holds settings: a value in it is never a word of the program.
#[must_use]
pub fn names_settings(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    ["config", "conf.", "setting", "database", "connect", "credential", "secret", "init", "db", "param", ".local", "local.", ".env", "env."].iter().any(|word| name.contains(word)) || lower.split('/').any(|part| part == "config")
}

/// The words that programs write beside a name like `password` or `token`: the name of a field, a type, a cast, a form.
static PROGRAM_WORDS: [&str; 68] = [
    "x", "number", "unknown", "stable",
    "password", "passwords", "passwd", "pass", "pwd", "pw", "secret", "secrets", "token", "tokens", "key", "keys", "salt", "hash", "hashed", "hashes", "hasher", "encrypted", "encrypt", "plain", "text", "string", "bool", "boolean", "int",
    "integer", "array", "object", "mixed", "null", "field", "fields", "input", "type", "types", "name", "names", "label", "title", "value", "values", "id", "form", "reset", "forgot", "forgotten", "lost", "change", "changed", "new",
    "old", "current", "confirm", "confirmation", "repeat", "retype", "csrf", "xsrf", "nonce", "header", "cookie", "auth", "login", "required",
];

/// The types that a description of settings gives a field: `'password' => 'text'`.
static TYPE_WORDS: [&str; 9] = ["text", "string", "hashed", "encrypted", "bool", "boolean", "array", "object", "required"];

/// Whether every word of a value is one of [`PROGRAM_WORDS`]: `text`, `new-password`.
fn is_all_program_words(value: &[u8]) -> bool {
    let mut words = value.split(|byte| !byte.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).peekable();
    words.peek().is_some() && words.all(|word| PROGRAM_WORDS.contains(&String::from_utf8_lossy(word).to_ascii_lowercase().as_str()))
}

/// Whether the value beside a name of [`BY_NAME`] is a word of the program and no secret: `'password' => 'hashed'`,
/// `'reset' => 'new-password'`, `'recaptcha-secret'`, `{token: "keyword.operator"}`. A word of a language is a password as good as another,
/// so only the words of [`PROGRAM_WORDS`] count, or a name put together that has the word of its kind in it. In a program for the browser the
/// words of a highlighter count too; a word that stands beside a token in PHP was chosen by a person (`define('CRON_TOKEN', 'geheimerlauf')`).
pub(crate) fn is_word_of_code(kind: &str, value: &[u8], browser: bool) -> bool {
    if value.iter().any(u8::is_ascii_digit) || !value.is_ascii() {
        return false;
    }
    let words: Vec<String> = value.split(|byte| !byte.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).map(|word| String::from_utf8_lossy(word).to_ascii_lowercase()).collect();
    if is_all_program_words(value) {
        return true;
    }
    let joined = value.iter().all(|byte| byte.is_ascii_alphabetic() || b"_-.:\\/".contains(byte));
    let own: &[&str] = match kind {
        "password" | "sql-password" | "url-password" => &["password", "passwd", "pass", "pwd"],
        "secret" => &["secret", "key", "salt"],
        _ => &["token", "tokens", "key", "nonce"],
    };
    if joined && words.len() > 1 && words.iter().any(|word| own.contains(&word.as_str())) {
        return true;
    }
    browser && (kind == "token" || kind == "api-key") && (value.len() < 16 || (words.len() > 1 && words.iter().all(|word| word.len() < 16) && value.iter().all(|byte| byte.is_ascii_lowercase() || b"._:-@ ".contains(byte))))
}

/// Whether a line is about an account at a database, a mail or a file server: then every value in it counts.
fn names_account(line: &[u8]) -> bool {
    let lower = line.to_ascii_lowercase();
    ["db_", "dbp", "db-", "mysql", "smtp", "ftp", "connect", "mail->"].iter().any(|word| find(&lower, word.as_bytes(), 0).is_some())
}

/// A file that a browser gets as it is: a key in it is public already.
fn is_browser_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".js", ".mjs", ".jsx", ".ts", ".tsx", ".vue", ".svelte", ".html", ".htm"].iter().any(|end| lower.ends_with(end))
}

/// The kinds found in one line, each once.
#[must_use]
pub fn scan_line(line: &[u8], browser: bool) -> Vec<(&'static str, Class)> {
    let mut out: Vec<(&'static str, Class)> = Vec::new();
    for (kind, class, _) in scan_line_spans(line, browser) {
        if !out.contains(&(kind, class)) {
            out.push((kind, class));
        }
    }
    out
}

/// What the detectors push: the kind, the class, and where the value is in the line (`None` for a private key, whose lines the
/// rewrite removes by its markers).
pub type Hits = Vec<(&'static str, Class, Option<(usize, usize)>)>;

/// The start and end of `part` inside `line`; `part` is a slice of `line`.
fn span_of(line: &[u8], part: &[u8]) -> (usize, usize) {
    let start = (part.as_ptr() as usize).saturating_sub(line.as_ptr() as usize).min(line.len());
    (start, (start + part.len()).min(line.len()))
}

/// [`scan_line`] with the place of each value in the line (an entry for each value, a kind can come more than once).
#[must_use]
pub fn scan_line_spans(line: &[u8], browser: bool) -> Hits {
    let mut out = Vec::new();
    if !keyfind::scan(line, &keyfind::Limits { max_bytes: line.len().max(1), max_hits: 1 }).hits.is_empty() {
        out.push(("private-key", Class::Live, None));
    }
    prefixed(line, &mut out);
    assignments(line, browser, &mut out);
    identified_by(line, &mut out);
    in_urls(line, &mut out);
    connect_calls(line, &mut out);
    out
}

struct Prefix {
    text: &'static [u8],
    kind: &'static str,
    class: Class,
    /// The fewest characters after the prefix.
    min: usize,
    /// The exact count after the prefix (AWS, Google), with upper case letters and digits only when `upper`.
    exact: Option<usize>,
    upper: bool,
    /// Characters of the body besides letters and digits.
    extra: &'static [u8],
}

const fn prefix(text: &'static [u8], kind: &'static str, class: Class, min: usize, extra: &'static [u8]) -> Prefix {
    Prefix { text, kind, class, min, exact: None, upper: false, extra }
}

static PREFIXES: [Prefix; 24] = [
    prefix(b"sk_live_", "stripe-secret-key", Class::Live, 16, b""),
    prefix(b"sk_test_", "stripe-secret-key", Class::Live, 16, b""),
    prefix(b"rk_live_", "stripe-restricted-key", Class::Live, 16, b""),
    prefix(b"rk_test_", "stripe-restricted-key", Class::Live, 16, b""),
    prefix(b"whsec_", "stripe-webhook-secret", Class::Live, 24, b""),
    prefix(b"pk_live_", "stripe-publishable-key", Class::Public, 16, b""),
    prefix(b"pk_test_", "stripe-publishable-key", Class::Public, 16, b""),
    Prefix { text: b"AKIA", kind: "aws-access-key-id", class: Class::Live, min: 16, exact: Some(16), upper: true, extra: b"" },
    Prefix { text: b"ASIA", kind: "aws-access-key-id", class: Class::Live, min: 16, exact: Some(16), upper: true, extra: b"" },
    prefix(b"ghp_", "github-token", Class::Live, 36, b""),
    prefix(b"gho_", "github-token", Class::Live, 36, b""),
    prefix(b"ghu_", "github-token", Class::Live, 36, b""),
    prefix(b"ghs_", "github-token", Class::Live, 36, b""),
    prefix(b"ghr_", "github-token", Class::Live, 36, b""),
    prefix(b"github_pat_", "github-token", Class::Live, 22, b"_"),
    prefix(b"glpat-", "gitlab-token", Class::Live, 20, b"_-"),
    prefix(b"xoxb-", "slack-token", Class::Live, 10, b"-"),
    prefix(b"xoxp-", "slack-token", Class::Live, 10, b"-"),
    prefix(b"xoxa-", "slack-token", Class::Live, 10, b"-"),
    prefix(b"xoxs-", "slack-token", Class::Live, 10, b"-"),
    Prefix { text: b"AIza", kind: "google-api-key", class: Class::Public, min: 35, exact: Some(35), upper: false, extra: b"_-" },
    prefix(b"sk-ant-", "anthropic-key", Class::Live, 32, b"_-"),
    prefix(b"sk-proj-", "openai-key", Class::Live, 32, b"_-"),
    prefix(b"SG.", "sendgrid-key", Class::Live, 60, b"_-."),
];

fn prefixed(line: &[u8], out: &mut Hits) {
    for known in &PREFIXES {
        let mut from = 0;
        while let Some(at) = find(line, known.text, from) {
            from = at + 1;
            if at > 0 && line[at - 1].is_ascii_alphanumeric() {
                continue;
            }
            let start = at + known.text.len();
            let body_ok = |byte: u8| byte.is_ascii_alphanumeric() || known.extra.contains(&byte);
            let end = start + line[start..].iter().take_while(|&&byte| body_ok(byte)).count();
            let body = &line[start..end];
            let fits = match known.exact {
                Some(count) => body.len() == count && (!known.upper || body.iter().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())),
                None => body.len() >= known.min,
            };
            if fits && !placeholder_token(body) {
                out.push((known.kind, known.class, Some((at, end))));
            }
        }
    }
}

/// A token body that is a placeholder: one character over and over, a run of x, the words of an example.
fn placeholder_token(body: &[u8]) -> bool {
    let Some(&first) = body.first() else { return true };
    let lower = body.to_ascii_lowercase();
    body.iter().all(|&byte| byte == first) || ["xxxx", "example", "your", "0000000000", "1234567890", "placeholder", "dummy", "fake"].iter().any(|word| find(&lower, word.as_bytes(), 0).is_some())
}

fn is_key_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' || byte == b'.'
}

fn skip_space(line: &[u8], mut at: usize) -> usize {
    while line.get(at).is_some_and(|&byte| byte == b' ' || byte == b'\t') {
        at += 1;
    }
    at
}

/// The value at `at`: a quoted string (without its quotes, the escapes left as they are), or a bare word. The second field says
/// whether it was quoted.
fn value_at(line: &[u8], at: usize) -> Option<(&[u8], Quote)> {
    let first = *line.get(at)?;
    if first == b'\'' || first == b'"' || first == b'`' {
        let mut end = at + 1;
        while end < line.len() && line[end] != first {
            end += if line[end] == b'\\' { 2 } else { 1 };
        }
        return (end < line.len()).then(|| (&line[at + 1..end], if first == b'\'' { Quote::Single } else { Quote::Double }));
    }
    let end = at + line[at..].iter().take_while(|&&byte| !matches!(byte, b' ' | b'\t' | b'\r' | b';' | b',' | b')' | b'#' | b'&' | b'\'' | b'"' | b'<' | b'>')).count();
    (end > at).then(|| (&line[at..end], Quote::Bare))
}

/// How a value is written: in single quotes nothing in it is code, in double quotes `$name` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quote {
    Bare,
    Single,
    Double,
}

/// The kind of a secret that a name announces.
fn secret_name(key: &str, after_query: bool) -> Option<&'static str> {
    let key = key.to_ascii_lowercase();
    let last = key.rsplit('.').next().unwrap_or(&key);
    if after_query && ["key", "apikey", "api_key", "api-key"].contains(&last) {
        return Some("api-key");
    }
    static NAMES: [(&str, &str); 18] = [
        ("passwort", "password"),
        ("kennwort", "password"),
        ("passphrase", "password"),
        ("pw", "password"),
        ("authtoken", "token"),
        ("password", "password"),
        ("passwd", "password"),
        ("pwd", "password"),
        ("pass", "password"),
        ("secret", "secret"),
        ("secret_key", "secret"),
        ("private_key", "secret"),
        ("access_key", "secret"),
        ("auth_key", "secret"),
        ("salt", "secret"),
        ("token", "token"),
        ("apikey", "api-key"),
        ("api_key", "api-key"),
    ];
    NAMES.iter().find_map(|(suffix, kind)| {
        let named = last == *suffix || last.ends_with(&format!("_{suffix}")) || last.ends_with(&format!("-{suffix}")) || (suffix.len() >= 6 && last.ends_with(suffix));
        named.then_some(*kind)
    })
}

/// Whether a value is a literal secret and not a placeholder, a reference or code.
fn literal_value(value: &[u8], quote: Quote) -> bool {
    let Ok(text) = std::str::from_utf8(value) else { return true };
    let lower = text.to_ascii_lowercase();
    if text.len() < if quote == Quote::Bare { 6 } else { 4 } {
        return false;
    }
    if text.bytes().all(|byte| byte == text.as_bytes()[0]) {
        return false;
    }
    // A template, a list, a sentence, a class.
    if ["{", "<", "%", "[", "*"].iter().any(|start| text.starts_with(start)) || ["{{", "::", "${", " "].iter().any(|part| text.contains(part)) {
        return false;
    }
    let bytes = text.as_bytes();
    // `$name`, `$_POST`: a variable. In single quotes PHP has none, and a value that is only `$name` stands for one in many files.
    let variable = |at: usize| bytes[at] == b'$' && bytes.get(at + 1).is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_');
    if quote != Quote::Single && (0..bytes.len()).any(variable) || (variable(0) && bytes[1..].iter().all(|byte| byte.is_ascii_alphabetic() || b"_->[]'\"".contains(byte))) {
        return false;
    }
    // `md5(...)`, `required|min:8`: a call and a list of rules, in quotes too.
    let call = text.split_once('(').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_lowercase() || b"_->$:0123456789".contains(&byte)) && (quote == Quote::Bare || text.ends_with(')')));
    let rules = text.contains('|') && text.split('|').all(|rule| !rule.is_empty() && rule.bytes().all(|byte| byte.is_ascii_lowercase() || b"_:,.=0123456789".contains(&byte)) && rule.starts_with(|c: char| c.is_ascii_lowercase()));
    if call || rules || (quote == Quote::Bare && text.contains('(')) {
        return false;
    }
    if quote == Quote::Bare && text.contains('_') && text.bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_') {
        return false; // a constant: DB_PASSWORD
    }
    if lower.starts_with("password") && lower["password".len()..].bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    static WORDS: [&str; 39] = [
        "notasecret",
        "pass", "passwd", "passwort", "geheim",
        "null", "none", "nil", "false", "true", "secret", "secrets", "changeme", "change_me", "change-me", "changethis", "example", "test", "testing",
        "root", "homestead", "admin", "todo", "tbd", "default", "dummy", "foobar", "redacted", "required", "optional", "empty", "string", "undefined",
        "mypassword", "yourpassword", "your_password", "password", "123456", "12345678",
    ];
    if WORDS.contains(&lower.as_str()) {
        return false;
    }
    !["your", "example", "placeholder", "changeme", "change_me", "xxxx", "****", "...", "_here", "insert", "env(", "getenv", "process.env", "os.environ"]
        .iter()
        .any(|word| lower.contains(word))
}

/// `NAME = value`, `"name": "value"`, `'name' => 'value'`, `define('NAME', 'value')`, `?key=value`.
fn assignments(line: &[u8], browser: bool, out: &mut Hits) {
    if env_line(line, out) {
        return;
    }
    // A picture or a font in the text: `url(data:font/woff;base64,...)`.
    let data = find(line, b"base64,", 0).map(|at| (at, at + 7 + line[at + 7..].iter().take_while(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(byte)).count()));
    let mut at = 0;
    while at < line.len() {
        let start = at;
        let quote = matches!(line[at], b'\'' | b'"' | b'`').then_some(line[at]);
        if quote.is_none() && (!is_key_byte(line[at]) || (at > 0 && is_key_byte(line[at - 1]))) {
            at += 1;
            continue;
        }
        let key_start = if quote.is_some() { at + 1 } else { at };
        let mut end = key_start;
        while end < line.len() && is_key_byte(line[end]) {
            end += 1;
        }
        if end == key_start {
            at += 1;
            continue;
        }
        if let Some((_, over)) = data.filter(|(from, to)| (*from..*to).contains(&start)) {
            at = over.max(start + 1);
            continue;
        }
        let key = String::from_utf8_lossy(&line[key_start..end]).into_owned();
        let mut after = end;
        if let Some(quote) = quote {
            if line.get(end) != Some(&quote) {
                at = end.max(start + 1);
                continue;
            }
            after += 1;
        }
        at = after.max(start + 1);
        let mut sep = skip_space(line, after);
        // `$cfg['Servers'][1]['password'] = '...'`.
        let in_brackets = quote.is_some() && line.get(sep) == Some(&b']');
        if in_brackets {
            sep = skip_space(line, sep + 1);
        }
        let rest = &line[sep..];
        if in_brackets && !(rest.first() == Some(&b'=') && !matches!(rest.get(1), Some(b'=' | b'>'))) {
            continue;
        }
        let sep_len = if rest.starts_with(b"=>") {
            2
        } else if rest.first() == Some(&b'=') && rest.get(1) != Some(&b'=') {
            1
        } else if rest.first() == Some(&b':') && rest.get(1) != Some(&b':') {
            1
        } else if quote.is_some() && rest.first() == Some(&b',') && before_is(line, start, b"define") {
            1
        } else {
            continue;
        };
        let after_query = start > 0 && matches!(line[start - 1], b'?' | b'&');
        let Some((value, quoted)) = value_at(line, skip_space(line, sep + sep_len)) else { continue };
        if key.eq_ignore_ascii_case("app_key") {
            if value.starts_with(b"base64:") && value.len() >= 27 {
                out.push(("laravel-app-key", Class::Live, Some(span_of(line, value))));
            }
            continue;
        }
        let Some(kind) = secret_name(&key, after_query) else { continue };
        if quoted != Quote::Bare && (repeats(&key, value) || is_joined(line, value)) {
            continue;
        }
        // `'PW' => 'Palau'`, `'PW' => '+680'`: a country. And `pw` is a variable that a tool named in a program for the browser.
        if (key == "PW" && sep_len == 2 && (value == b"Palau" || value.first() == Some(&b'+'))) || (key == "pw" && browser && line.len() > 1000) {
            continue;
        }
        if kind == "api-key" && value.len() < 16 {
            continue;
        }
        if literal_value(value, quoted) || (kind == "token" && value.len() >= 36 && value.iter().all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(byte)) && value.iter().any(u8::is_ascii_digit)) {
            let class = if kind == "api-key" && browser { Class::Public } else { Class::Live };
            out.push((kind, class, Some(span_of(line, value))));
        }
    }
}

/// Whether a value says the name again: `const OPTION_RECAPTCHA_SECRET = 'recaptcha-secret'`.
fn repeats(key: &str, value: &[u8]) -> bool {
    let words = |text: &str| -> Vec<String> {
        let mut out = vec![String::new()];
        let mut small = false;
        for c in text.chars() {
            if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && small) {
                out.push(String::new());
            }
            small = c.is_ascii_lowercase();
            if c.is_ascii_alphanumeric() {
                if let Some(word) = out.last_mut() {
                    word.push(c.to_ascii_lowercase());
                }
            }
        }
        out.retain(|word| !word.is_empty());
        out
    };
    let own = words(key);
    let said = words(&String::from_utf8_lossy(value));
    said.len() > 1 && said.iter().all(|word| own.contains(word))
}

/// Whether a text in quotes is a part of a longer one: `'webhook_' . wp_generate_password()`, or what stands between two of them:
/// `'...?token=' . $token . '`.
fn is_joined(line: &[u8], value: &[u8]) -> bool {
    let (_, end) = span_of(line, value);
    let after = &line[skip_space(line, end + 1).min(line.len())..];
    let next = after.get(1..).map_or(0, |rest| skip_space(rest, 0)) + 1;
    let goes_on = matches!(after.first(), Some(b'.' | b'+')) && after.get(next).is_some_and(|&byte| byte == b'$' || byte.is_ascii_alphabetic() || byte == b'\\' || byte == b'(');
    let start = value.trim_ascii_start();
    let between = matches!(start.first(), Some(b'.' | b'+')) && start[1..].trim_ascii_start().first().is_some_and(|&byte| byte == b'$' || byte == b'(' || byte.is_ascii_alphabetic()) && value.iter().any(|byte| b"$([ ".contains(byte));
    goes_on || between
}

/// Whether `word(` comes right before `at` (spaces allowed): `define('X'`.
fn before_is(line: &[u8], at: usize, word: &[u8]) -> bool {
    let mut end = at;
    while end > 0 && line[end - 1] == b' ' {
        end -= 1;
    }
    if end == 0 || line[end - 1] != b'(' {
        return false;
    }
    end -= 1;
    while end > 0 && line[end - 1] == b' ' {
        end -= 1;
    }
    end >= word.len() && line[end - word.len()..end].eq_ignore_ascii_case(word)
}

/// `IDENTIFIED BY 'value'` of SQL.
fn identified_by(line: &[u8], out: &mut Hits) {
    let lower = line.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = find(&lower, b"identified by", from) {
        from = at + 1;
        if let Some((value, quote @ (Quote::Single | Quote::Double))) = value_at(line, skip_space(line, at + "identified by".len())) {
            if literal_value(value, quote) {
                out.push(("sql-password", Class::Live, Some(span_of(line, value))));
            }
        }
    }
}

/// A literal password in a call that opens a database, in one line.
fn connect_calls(line: &[u8], out: &mut Hits) {
    let open = b"<?php ";
    if [&b"PDO"[..], b"pdo", b"mysql"].iter().any(|word| find(line, word, 0).is_some()) && find(line, b"(", 0).is_some() {
        let php = [open, line].concat();
        out.extend(connect_arguments(&php).into_iter().filter(|(start, _)| *start >= open.len()).map(|(start, end)| ("db-password", Class::Live, Some((start - open.len(), end - open.len())))));
    }
}

/// `NAME=value` as a whole line of a `.env` file or of a shell: everything after the sign is the value, whatever is in it.
fn env_line(line: &[u8], out: &mut Hits) -> bool {
    let start = if line.starts_with(b"export ") { 7 } else { 0 };
    let Some(sign) = line[start..].iter().position(|&byte| byte == b'=').map(|at| start + at) else { return false };
    let name = &line[start..sign];
    if name.is_empty() || !name.iter().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || *byte == b'_') {
        return false;
    }
    let Some(kind) = secret_name(&String::from_utf8_lossy(name), false) else { return false };
    let value = line[sign + 1..].trim_ascii();
    let value = value.strip_prefix(b"\"").and_then(|value| value.strip_suffix(b"\"")).or_else(|| value.strip_prefix(b"'").and_then(|value| value.strip_suffix(b"'"))).unwrap_or(value);
    // Code of a program (`NAME=$(cat x)`, a call) is no value; a name of its own form is for the general reading.
    if value.contains(&b' ') || value.starts_with(b"$") || value.ends_with(b";") || value.ends_with(b",") || name == b"APP_KEY" || (kind == "api-key" && value.len() < 16) {
        return false;
    }
    if literal_value(value, Quote::Single) {
        out.push((kind, Class::Live, Some(span_of(line, value))));
    }
    true
}

/// `mysql://user:password@host`: a password in an address.
fn in_urls(line: &[u8], out: &mut Hits) {
    let mut from = 0;
    while let Some(at) = find(line, b"://", from) {
        from = at + 3;
        let rest = &line[from..];
        let end = rest.iter().position(|byte| matches!(byte, b'/' | b'?' | b'#' | b'"' | b'\'' | b' ' | b'<' | b'>' | b'\\' | b'`')).unwrap_or(rest.len());
        let Some(sign) = rest[..end].iter().rposition(|&byte| byte == b'@') else { continue };
        let Some(colon) = rest[..sign].iter().position(|&byte| byte == b':') else { continue };
        let value = &rest[colon + 1..sign];
        if colon > 0 && literal_value(value, Quote::Double) && !value.starts_with(b":") {
            out.push(("url-password", Class::Live, Some(span_of(line, value))));
        }
    }
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= hay.len() || hay.len() - from < needle.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|window| window == needle).map(|at| at + from)
}

#[cfg(test)]
#[path = "secrets_test.rs"]
mod tests;
