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
//! - tokens by their known prefixes: Stripe, AWS, GitHub, GitLab, Slack, Google, SendGrid, Anthropic, OpenAI, and the deploy keys of azproxy;
//! - assignments of a literal to a name that says password, secret, token or key (`.env`, PHP arrays, `$cfg['x']['password']` and `define`,
//!   JSON, YAML, XML, URLs), in English and German, also as a part of the name (`$dbpass`, `secretKey`);
//! - `mysql://user:password@host`, `redis://:password@host`, `IDENTIFIED BY '...'`, and a literal password in a call that signs in somewhere
//!   (`new PDO(...)`, `ftp_login(...)`), over several lines too;
//! - `.env` files (not `.env.example`).
//!
//! Placeholders (`secret`, `changeme`, `your_key_here`, `env('X')`, `${X}`, `xxxx`, `password2`) are not findings. A `$` stands for a variable
//! only where there are some: in PHP and in JavaScript. A word without quotes is a name in the code of a program, and a password in a text, in
//! a comment and in a file of settings (`places`).
//!
//! The history is scanned by blob, not by diff: one `git log --raw` (tree ids only, no file contents) lists every blob that a
//! commit of any branch or tag added, with the commit and the path; each distinct blob is then read once through
//! `git cat-file --batch` and scanned like a file. A blob with a finding is checked against the tree of every ref, so a finding
//! says which commits added it and which branches and tags still hold it. The values of the findings in the history are kept in
//! [`Values`] (never printed, never in a [`Finding`]) for the replace file of the history rewrite (`cleanup`). That scan is
//! the module `history`.

use std::{collections::HashSet, io::Read};

use azlin_keyfind as keyfind;

use super::{
    phpscan,
    places::{Lang, Opening, Place, Places},
};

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
    let mut wide: Option<Option<bool>> = None;
    loop {
        let before = held.len();
        let read = file.by_ref().take(part as u64).read_to_end(&mut held)?;
        let wide = *wide.get_or_insert_with(|| is_utf_16(&held));
        // A line that goes on: its start stays for the next part, unless it is as long as a part itself. In UTF-16 a line ends with two bytes.
        let line_end = |at: usize| if wide == Some(true) { at + 2 } else { at + 1 };
        let mut end = if read == 0 || held.len() > 4 * part { held.len() } else { held[before..].iter().rposition(|&byte| byte == b'\n').map_or(0, |at| line_end(before + at).min(held.len())) };
        if wide.is_some() && read > 0 {
            end -= end % 2;
        }
        let decoded = wide.map(|little| from_utf_16(&held[..end], little));
        let text = decoded.as_deref().unwrap_or(&held[..end]);
        for mut finding in scan_bytes(path, text, limits, None).into_iter().filter(|finding| finding.line > 0) {
            finding.line += lines;
            out.push(finding);
        }
        lines += text.iter().filter(|&&byte| byte == b'\n').count();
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
    let wide = is_utf_16(bytes).map(|little| from_utf_16(bytes, little));
    let bytes = wide.as_deref().unwrap_or(bytes);
    let binary = bytes[..bytes.len().min(8000)].contains(&0);
    let lang = Lang::of(path);
    let browser = matches!(lang, Lang::Script | Lang::Page);
    let program = lang != Lang::Plain;
    // The start of a program for the browser (`init.js`) is no file of settings.
    let settings = names_settings(path) && (lang != Lang::Script || ["config", "credential", "secret", ".env", "env."].iter().any(|word| path.to_ascii_lowercase().contains(word)));
    let mut places = Places::new(bytes, lang);
    let (mut live, mut others) = (0usize, 0usize);
    // The whole file once more for the keys: keyfind reads the lines after a marker and says whether the key is encrypted.
    let keys = keyfind::scan(bytes, &keyfind::Limits { max_bytes: bytes.len().max(1), max_hits: limits.max_findings });
    // The places of passwords in calls over several lines; one in one line is found with the line.
    let mut calls = if lang == Lang::Php && !binary { connect_arguments(bytes) } else { Vec::new() };
    calls.sort_unstable();
    let mut next_call = 0;
    let mut offset = 0usize;
    let translates = is_translation(path);
    let in_languages = is_in_languages(path);
    // A page is written into these programs without quotes: `<p>Password: ...</p>`.
    let is_markup = [".jsx", ".tsx"].iter().any(|end| path.to_ascii_lowercase().ends_with(end));
    // Made by a tool: a line of its own holds every text of a program.
    let is_catalogue = [".l10n.php", ".po", ".pot"].iter().any(|end| path.ends_with(end));
    let is_sample = path.ends_with(WORDPRESS_SAMPLE);
    let encrypted = |line: usize| {
        let mut with_body = keys.hits.iter().filter(|hit| hit.line as usize == line && hit.has_body).peekable();
        with_body.peek().is_some() && with_body.all(|hit| hit.encrypted == Some(true))
    };
    // The comments and the code of a library that reads keys name the marker, and no key follows.
    let is_bare = |line: usize| {
        let mut on_line = keys.hits.iter().filter(|hit| hit.line as usize == line).peekable();
        // The first line of a file of PuTTY in quotes: the finder takes each one for a file.
        let is_none = |hit: &keyfind::Hit| !hit.has_body || (program && hit.kind == keyfind::Kind::Putty);
        // Where the finder stopped, nobody looked at the rest of the line.
        let is_cut = keys.truncated && keys.hits.last().is_none_or(|hit| hit.line as usize <= line);
        !is_cut && (program || on_line.peek().is_some()) && on_line.all(is_none)
    };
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
        let whole = (line_start, line_start + line.len());
        let first_call = next_call;
        next_call += calls[first_call..].iter().take_while(|(start, _)| *start < offset).count();
        let of_calls = calls[first_call..next_call].iter().map(|&(start, end)| ("db-password", Class::Live, (end <= whole.1).then(|| (start - line_start, end - line_start))));
        for (kind, class, span) in pieces(line, limits.max_line_bytes, lang, binary).into_iter().chain(of_calls) {
            let text = span.map_or(&b""[..], |(start, end)| &line[start..end]);
            // A program for the browser that a tool made has long lines, and `settings.min.js` is the page of the settings.
            let made = browser && line.len() > LONG_LINE;
            let code = program && (!settings || made);
            let by_name = BY_NAME.contains(&kind);
            let mut class = class;
            if let (true, true, Some((start, end))) = (program, by_name, span) {
                let quoted = start > 0 && matches!(line[start - 1], b'\'' | b'"' | b'`');
                if quoted {
                    match places.quote(line_start + start - 1) {
                        Opening::Ends => continue,
                        Opening::MayEnd if is_between_texts(text) => class = Class::Listed,
                        Opening::MayEnd | Opening::Opens => {}
                    }
                } else {
                    // Behind `password=`, on a line about an account and in a file of settings a word is a password, whatever word follows it.
                    let sets = settings || line[..start].ends_with(b"=") || *account.get_or_insert_with(|| names_account(line));
                    let read_as = places.lang_at(line_start + start);
                    match places.at(whole, line_start + start) {
                        // In a long line of a tool the place is not known for sure.
                        Place::Code | Place::Text | Place::Prose | Place::Unknown if made && read_as == Lang::Script => class = Class::Listed,
                        Place::Code if text.iter().all(u8::is_ascii_digit) => class = if settings { class } else { Class::Listed },
                        // A name, a call. PHP is read by its lexer; of a script this is as good as known, so what may be a word of a text or a
                        // password is shown.
                        Place::Code if read_as == Lang::Php || (!is_markup && is_name_of_code(text) && !is_mixed(text)) => continue,
                        Place::Code => class = Class::Listed,
                        Place::Text | Place::Prose | Place::Unknown if !sets && is_in_sentence(line, end, text) => class = Class::Listed,
                        Place::Text | Place::Prose | Place::Unknown if is_member(text, sets && kind != "token") => class = Class::Listed,
                        Place::Unknown if is_name_of_code(text) => class = Class::Listed,
                        Place::Text | Place::Prose | Place::Unknown => {}
                    }
                }
            }
            // Both readers have to say that no key comes after the mark.
            if kind == "private-key" && is_bare(at + 1) && !has_key_after_mark(bytes, whole) {
                continue;
            }
            // In a file of settings only a type is no password.
            let a_type = program && by_name && TYPE_WORDS.contains(&String::from_utf8_lossy(text).trim_end_matches(['}', ']', '|', '?']));
            let mut is_account = || *account.get_or_insert_with(|| names_account(line));
            let has_digit = text.iter().any(u8::is_ascii_digit);
            let is_word = match span {
                Some((start, _)) if class == Class::Live => {
                    ((a_type || (code && (is_word_of_code(kind, text, browser) || (kind == "token" && !has_digit && text.len() < 20 && is_field(line, start, b"token"))))) && !is_account())
                        || (is_sample && by_name && is_sample_text(text))
                        || (by_name && !has_digit && (made || is_catalogue || (translates && is_translated(line, start) && (!is_account() || says_password(text)))))
                }
                _ => false,
            };
            let class = if is_word { Class::Listed } else { class };
            // `password = geheim` in a file of settings: a weak password, and the one that is used.
            let class = if class == Class::Listed && !program && settings && !in_languages && is_weak(text) { Class::Live } else { class };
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
pub static BY_NAME: [&str; 7] = ["password", "secret", "secret-key", "token", "api-key", "sql-password", "url-password"];

/// The kinds that the form of the value proves: a key like that is one wherever it stands, also in the code of a package.
#[must_use]
pub fn is_proven(kind: &str) -> bool {
    // The documents of the library of Stripe have a key of a test account in them.
    kind != "stripe-test-key" && PREFIXES.iter().any(|prefix| prefix.kind == kind && prefix.class == Class::Live)
}

/// The kinds and places of one line: in pieces that overlap when it is longer than `max` (a program in one line), and only what has a form
/// of its own in a binary file.
fn pieces(line: &[u8], max: usize, lang: Lang, binary: bool) -> Hits {
    const OVERLAP: usize = 8 * 1024;
    let scan = |piece: &[u8]| {
        if binary {
            let mut out = Vec::new();
            prefixed(piece, &mut out);
            return out;
        }
        scan_line_spans(piece, lang)
    };
    if line.len() <= max {
        return scan(line);
    }
    let step = max.saturating_sub(OVERLAP).max(1);
    let mut out: Hits = Vec::new();
    let mut known = HashSet::new();
    let mut from = 0;
    while from < line.len() {
        let to = line.len().min(from + max);
        for (kind, class, span) in scan(&line[from..to]) {
            let hit = (kind, class, span.map(|(start, end)| (from + start, from + end)));
            // What stands where two pieces overlap comes twice.
            if known.insert((kind, hit.2)) {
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

/// The longest line of a program that a person wrote.
const LONG_LINE: usize = super::places::LONG_LINE;

/// Whether a text is in UTF-16, as Windows writes one, and then whether the low byte comes first: by its mark, or by the zeros that stand in
/// every other place of a text in a European language.
fn is_utf_16(bytes: &[u8]) -> Option<bool> {
    match bytes {
        [0xff, 0xfe, ..] => return Some(true),
        [0xfe, 0xff, ..] => return Some(false),
        _ => {}
    }
    let start = &bytes[..bytes.len().min(2_000)];
    let pairs = start.len() / 2;
    let zeros = |at: usize| start.chunks_exact(2).filter(|pair| pair[at] == 0).count();
    let (first, second) = (zeros(0), zeros(1));
    (pairs >= 8 && first + second >= pairs * 9 / 10 && (first == 0 || second == 0)).then_some(first == 0)
}

fn from_utf_16(bytes: &[u8], little: bool) -> Vec<u8> {
    let bytes = bytes.strip_prefix(if little { &[0xff, 0xfe] } else { &[0xfe, 0xff] }).unwrap_or(bytes);
    let units = bytes.chunks_exact(2).map(|pair| if little { u16::from_le_bytes([pair[0], pair[1]]) } else { u16::from_be_bytes([pair[0], pair[1]]) });
    char::decode_utf16(units).map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)).collect::<String>().into_bytes()
}

/// Whether a word without quotes that ends at `end` is a part of a sentence: `// First pass: create the folders`. It has no digit, and a word
/// comes after it that sets nothing (`password=Sommerurlaub dbname=shop` is no sentence).
fn is_in_sentence(line: &[u8], end: usize, value: &[u8]) -> bool {
    let is_letter = |byte: &u8| byte.is_ascii_alphabetic() || *byte >= 0x80 || *byte == b'-' || *byte == b'\'';
    let word = value.trim_ascii_end();
    let word = word.strip_suffix(b".").or_else(|| word.strip_suffix(b":")).unwrap_or(word);
    let rest = &line[end.min(line.len())..];
    let spaces = rest.iter().take_while(|&&byte| byte == b' ' || byte == b',').count();
    let next = rest[spaces..].iter().take_while(|&byte| is_letter(byte)).count();
    let after = skip_space(rest, spaces + next);
    word.iter().all(|byte| is_letter(byte)) && spaces > 0 && next > 0 && rest[spaces] != b'-' && !matches!(rest.get(after), Some(b'=' | b':'))
}

/// Whether a word without quotes is a value of a script that stands in a text of PHP: `response.token`, `self.symbols_[token]`. What a
/// machine made, as the three parts of a signed token, has digits in it. Behind `password=` (`sets`; a token there is most often a script's) only a value with one of
/// [`PROGRAM_WORDS`] in it is code (`form.password.value`), and so is one with a digit anywhere: `blumen.wiese24` is a password.
fn is_member(value: &[u8], sets: bool) -> bool {
    let digits = value.iter().filter(|byte| byte.is_ascii_digit()).count();
    let is_name = |part: &[u8]| part.first().is_some_and(|&byte| byte.is_ascii_lowercase() || byte == b'_') && part.iter().all(|&byte| byte.is_ascii_alphanumeric() || b"_[]".contains(&byte));
    if digits > 2 || !value.contains(&b'.') || !value.split(|&byte| byte == b'.').all(is_name) {
        return false;
    }
    let says_word = value.split(|byte| !byte.is_ascii_alphanumeric()).any(|word| PROGRAM_WORDS.contains(&String::from_utf8_lossy(word).to_ascii_lowercase().as_str()));
    match (digits > 0, sets) {
        (false, false) => true,
        (false, true) | (true, false) => says_word,
        (true, true) => false,
    }
}

/// The settings that WordPress comes with, to be copied and filled in. Many are filled in here, so what stands in it is judged as in any file.
pub(crate) static WORDPRESS_SAMPLE: &str = "wp-config-sample.php";

/// Whether a value is one that this file has in one of its languages: `passwort_hier_einfuegen`, `votre_mdp_de_bdd`, a sentence in place of a key.
fn is_sample_text(value: &[u8]) -> bool {
    let words = value.split(|&byte| byte == b'_' || byte == b' ').filter(|word| !word.is_empty()).count();
    !value.iter().any(u8::is_ascii_digit) && (words > 2 || (words == 2 && says_password(value)))
}

/// Whether a word without quotes in a script is a name of its code: `password`, `this.tokens.first`, `x.a[0]`. No name has a part that begins
/// with a digit (`Sommer.2024`), and one that begins with a capital and has no other (`Sommerurlaub`) may be a word of a page.
fn is_name_of_code(value: &[u8]) -> bool {
    // `a({token: x.y})`, `x.y || z`: the reader of values stops at none of these.
    let end = value.iter().rposition(|byte| !b"}|?!".contains(byte)).map_or(0, |last| last + 1);
    let value = &value[..end];
    let is_part = |part: &[u8]| part.first().is_some_and(|byte| byte.is_ascii_alphabetic() || b"_$".contains(byte)) && part.iter().all(|byte| byte.is_ascii_alphanumeric() || b"_$[]".contains(byte));
    let is_word = value.split_first().is_some_and(|(first, rest)| first.is_ascii_uppercase() && rest.iter().all(u8::is_ascii_lowercase));
    !is_word && value.split(|&byte| byte == b'.').all(is_part)
}

/// Whether what looks like a value in quotes is the code between two texts of a script: `'&token='+t+'&b=1'`.
fn is_between_texts(value: &[u8]) -> bool {
    value.first().is_some_and(|byte| b"+,;)]}.?:&|=".contains(byte)) || value.last().is_some_and(|byte| b"+(,[?:".contains(byte))
}

/// Whether a key comes after the first line of one in the line `from..to` of a program: 32 signs of base64 in a row within the next 400
/// bytes, or pieces of a text that are joined (`. "..."` line by line) and make 40. Code that reads and writes keys has their first line in a
/// text, and nothing after it.
fn has_key_after_mark(bytes: &[u8], (from, to): (usize, usize)) -> bool {
    let line = &bytes[from..to];
    let mut at = 0;
    let mut marks = 0;
    while let Some(mark) = [&b"-----BEGIN"[..], b"PuTTY-User-Key-File"].iter().filter_map(|mark| find(line, mark, at)).min() {
        marks += 1;
        // A line with that many marks is no program that a person wrote.
        if marks > 100 || key_follows(&bytes[from + mark + 10..]) {
            return true;
        }
        at = mark + 1;
    }
    marks == 0
}

/// Whether a key comes right after its mark.
fn key_follows(bytes: &[u8]) -> bool {
    let start = bytes.iter().take(80).position(|&byte| byte == b'-').unwrap_or(0);
    let (mut run, mut joined, mut signs) = (0usize, 0usize, false);
    for (at, &byte) in bytes[start..].iter().enumerate().take(1_200) {
        if byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/' {
            run += 1;
            // A long name has none of these.
            signs |= !byte.is_ascii_alphabetic();
            if (signs && ((run >= 32 && at < 400) || (joined + run >= 40 && run >= 12))) || (run >= 48 && at < 400) {
                return true;
            }
            continue;
        }
        joined = if run >= 12 { joined + run } else { joined };
        run = 0;
        if !matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'\'' | b'"' | b'.' | b'\\' | b'=') {
            (joined, signs) = (0, false);
        }
    }
    false
}

/// Whether a program has the first line of a private key in it and no key: the packer asks for such a file by name (`[package] allow`).
#[must_use]
pub fn has_marks_only(path: &str, bytes: &[u8]) -> bool {
    if !matches!(Lang::of(path), Lang::Php | Lang::Script | Lang::Page) || (find(bytes, b"PRIVATE KEY", 0).is_none() && find(bytes, b"PuTTY-User-Key-File", 0).is_none()) {
        return false;
    }
    let keys = keyfind::scan(bytes, &keyfind::Limits { max_bytes: bytes.len().max(1), max_hits: DEFAULT_SCAN.max_findings });
    if keys.truncated || keys.hits.iter().any(|hit| hit.has_body && hit.kind != keyfind::Kind::Putty) {
        return false;
    }
    let holds = |mark: &[u8], is_key: &dyn Fn(usize) -> bool| {
        let mut from = 0;
        while let Some(at) = find(bytes, mark, from) {
            if is_key(at) && key_follows(&bytes[at + 10..]) {
                return true;
            }
            from = at + 1;
        }
        false
    };
    !holds(b"-----BEGIN", &|at| find(&bytes[at..bytes.len().min(at + 60)], b"PRIVATE KEY", 0).is_some()) && !holds(b"PuTTY-User-Key-File", &|_| true)
}

/// Whether a file holds the words of another language, by its place or its ending: `'Password' => 'Passwort'` is no password there.
fn is_translation(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".l10n.php", ".po", ".pot"].iter().any(|end| lower.ends_with(end)) || (is_in_languages(path) && !names_settings(path))
}

/// Whether a file lies in a folder of languages.
fn is_in_languages(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.split('/').rev().skip(1).any(|part| ["languages", "language", "lang", "locale", "locales", "i18n", "l10n", "translations"].contains(&part))
}

/// Whether the value at `start` of a line of a translation is the word of another language: `'Password' => 'Passwort'`,
/// `$lang['password'] = 'Passwort'`. Every page of a site in several languages lies in such a folder too, and an assignment there is one like
/// any other.
fn is_translated(line: &[u8], start: usize) -> bool {
    let before = &line[..start];
    let before = before.strip_suffix(b"'").or_else(|| before.strip_suffix(b"\"")).unwrap_or(before).trim_ascii_end();
    if before.ends_with(b"=>") || before.ends_with(b":") {
        return true;
    }
    let lower = before.trim_ascii_start().to_ascii_lowercase();
    before.ends_with(b"=") && ["$lang[", "$_lang[", "$l[", "$txt[", "msgstr"].iter().any(|name| lower.starts_with(name.as_bytes()))
}

/// Whether the value at `start` is a field of a list with exactly this name: `'token' => 'GPTBot'`. A constant or a variable has a name that
/// a person made for one thing (`define('CRON_TOKEN', ...)`).
fn is_field(line: &[u8], start: usize, name: &[u8]) -> bool {
    let before = &line[..start];
    let before = before.strip_suffix(b"'").or_else(|| before.strip_suffix(b"\"")).unwrap_or(before).trim_ascii_end();
    let Some(before) = before.strip_suffix(b"=>") else { return false };
    let before = before.trim_ascii_end();
    before.strip_suffix(b"'").or_else(|| before.strip_suffix(b"\"")).and_then(|before| before.strip_suffix(name)).is_some_and(|before| before.ends_with(b"'") || before.ends_with(b"\""))
}

/// Whether a text is the word for a password in one of the usual languages, or has it in it: `SMTP-Passwort`.
fn says_password(value: &[u8]) -> bool {
    let lower = String::from_utf8_lossy(value).to_lowercase();
    ["passwor", "kennwort", "wachtwoord", "contrase", "senha", "heslo", "haslo", "hasło", "parool", "parola", "passord"].iter().any(|word| lower.contains(word))
}

/// The tokens that one call is read over: a call without its end must not be read to the end of the file for each call in it.
const CALL_TOKENS: usize = 2_000;

/// The places of a written password in a call that signs in somewhere, without its quotes, wherever its arguments stand.
fn connect_arguments(bytes: &[u8]) -> Vec<(usize, usize)> {
    if !names_call(&bytes.to_ascii_lowercase()) {
        return Vec::new();
    }
    let tokens = phpscan::lex(bytes, true).tokens;
    let mut out = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let phpscan::Tok::Ident(name) = &token.tok else { continue };
        let Some((_, index)) = CONNECT_CALLS.iter().find(|(known, _)| name.eq_ignore_ascii_case(known)) else { continue };
        out.extend(connect_argument(&tokens, at, *index).map(|(start, end, _)| (start, end)));
    }
    out
}

/// The place of the password that is written in the call whose name is the token `at`, without its quotes, and its class as a word alone.
fn connect_argument(tokens: &[phpscan::Token], at: usize, index: usize) -> Option<(usize, usize, Class)> {
    if !matches!(tokens.get(at + 1).map(|token| &token.tok), Some(phpscan::Tok::Op("("))) {
        return None;
    }
    let (from, to) = phpscan::argument(&tokens[..tokens.len().min(at + CALL_TOKENS)], at + 1, index)?;
    let (1, phpscan::Tok::Str(Some(value))) = (to - from, &tokens[from].tok) else { return None };
    let class = worth(value.as_bytes(), Quote::Single, true).class()?;
    Some((tokens[from].start + 1, tokens[from].end.saturating_sub(1), class))
}

/// The calls that sign in somewhere, and the place of the password among their arguments.
static CONNECT_CALLS: [(&str, usize); 10] =
    [("pdo", 2), ("mysqli", 2), ("mysqli_connect", 2), ("mysql_connect", 2), ("mysql_pconnect", 2), ("mysqli_real_connect", 3), ("ftp_login", 2), ("imap_open", 2), ("ldap_bind", 2), ("ssh2_auth_password", 2)];
/// A part of the name of each of them.
static CALL_WORDS: [&[u8]; 7] = [b"connect", b"mysqli", b"pdo", b"ftp_login", b"imap_open", b"ldap_bind", b"ssh2_auth"];

/// Whether one of these calls may stand in a text, which is in small letters: PHP takes `new MySQLi(` and `new mysqli(` for the same.
fn names_call(lower: &[u8]) -> bool {
    CALL_WORDS.iter().any(|word| find(lower, word, 0).is_some())
}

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
/// so only the words of [`PROGRAM_WORDS`] count, or a name put together with `_` or `-` that has the word of its kind in it. In a program for
/// the browser the words of a highlighter count too; a word that stands beside a token in PHP was chosen by a person
/// (`define('CRON_TOKEN', 'geheimerlauf')`).
pub(crate) fn is_word_of_code(kind: &str, value: &[u8], browser: bool) -> bool {
    if value.iter().any(u8::is_ascii_digit) || !value.is_ascii() {
        return false;
    }
    let words: Vec<String> = value.split(|byte| !byte.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).map(|word| String::from_utf8_lossy(word).to_ascii_lowercase()).collect();
    if is_all_program_words(value) {
        return true;
    }
    let joined = value.iter().all(|byte| byte.is_ascii_alphabetic() || b"_-".contains(byte) || (kind == "token" && *byte == b'/'));
    // A key is made by a machine: words with `_` between them name one (`'license_key' => 'missing_license_key_notice'`), and so does a short word.
    if kind == "secret-key" && ((joined && words.len() > 1) || value.len() < 24) {
        return true;
    }
    let own: &[&str] = match kind {
        "password" | "sql-password" | "url-password" => &["password", "passwd", "pass", "pwd"],
        "secret" => &["secret", "salt"],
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
        // `// DB password: ...`
        || lower.split(|byte| !byte.is_ascii_alphanumeric()).any(|word| word == b"db")
}

/// The kinds found in one line, each once.
#[must_use]
pub fn scan_line(line: &[u8], lang: Lang) -> Vec<(&'static str, Class)> {
    let mut out: Vec<(&'static str, Class)> = Vec::new();
    for (kind, class, _) in scan_line_spans(line, lang) {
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
pub fn scan_line_spans(line: &[u8], lang: Lang) -> Hits {
    let mut out = Vec::new();
    if find(line, b"PuTTY-User-Key-File-", 0).is_some() || !keyfind::scan(line, &keyfind::Limits { max_bytes: line.len().max(1), max_hits: 1 }).hits.is_empty() {
        out.push(("private-key", Class::Live, None));
    }
    prefixed(line, &mut out);
    // Only a program has variables that a `$` stands for.
    let dollar = matches!(lang, Lang::Php | Lang::Script | Lang::Page);
    assignments(line, lang, dollar, &mut out);
    identified_by(line, dollar, &mut out);
    in_urls(line, dollar, &mut out);
    connect_calls(line, &mut out);
    user_and_password(line, dollar, &mut out);
    if lang == Lang::Plain {
        in_tags(line, &mut out);
    }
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

static PREFIXES: [Prefix; 25] = [
    prefix(b"sk_live_", "stripe-secret-key", Class::Live, 16, b""),
    prefix(b"sk_test_", "stripe-test-key", Class::Live, 16, b""),
    prefix(b"rk_live_", "stripe-restricted-key", Class::Live, 16, b""),
    prefix(b"rk_test_", "stripe-test-key", Class::Live, 16, b""),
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
    // The host, the suite and 64 digits.
    prefix(b"azlin-deploy-1:", "azlin-deploy-key", Class::Live, 68, b":.-"),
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
            // A deploy key has the name of its site in it, which may be any word (`yourshop.example.org`): only what follows it is judged.
            let judged = if known.kind == "azlin-deploy-key" { body.rsplit(|&byte| byte == b':').next().unwrap_or(body) } else { body };
            if fits && !placeholder_token(judged) {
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

/// The words of a name in small letters, split at every other sign and where a small letter meets a capital: `rsaPrivateKey`, `DBPass`.
fn words_of(name: &str) -> Vec<String> {
    let signs: Vec<char> = name.chars().collect();
    let mut out = vec![String::new()];
    for (at, &sign) in signs.iter().enumerate() {
        let before = at.checked_sub(1).map(|before| signs[before]);
        let starts = sign.is_ascii_uppercase() && before.is_some_and(|before| before.is_ascii_lowercase() || (before.is_ascii_uppercase() && signs.get(at + 1).is_some_and(char::is_ascii_lowercase)));
        if !sign.is_ascii_alphanumeric() || starts {
            out.push(String::new());
        }
        if let (true, Some(word)) = (sign.is_ascii_alphanumeric(), out.last_mut()) {
            word.push(sign.to_ascii_lowercase());
        }
    }
    out.retain(|word| !word.is_empty());
    out
}

/// What stands before `pass`, `pwd` or `pw` in one word: `$dbpass`, `$ftpPwd`, `$smtppass`. Not `compass`.
static ACCOUNTS: [&str; 32] = [
    "db", "database", "sql", "mysql", "mysqli", "mssql", "pg", "pgsql", "postgres", "oracle", "mongo", "redis", "smtp", "mail", "email", "imap", "pop", "ftp", "sftp", "ssh", "ldap", "user", "usr", "admin", "root", "login", "host", "server",
    "proxy", "http", "auth", "my",
];
/// What stands before `key` when the key is a secret one.
static KEY_WORDS: [&str; 16] = ["secret", "private", "access", "auth", "encryption", "encrypt", "crypt", "crypto", "cipher", "signing", "hmac", "aes", "jwt", "master", "webhook", "license"];

/// The kind of a secret that a name announces, and the shortest value that one has.
fn secret_name(key: &str, after_query: bool) -> Option<(&'static str, usize)> {
    let last = key.rsplit('.').next().unwrap_or(key);
    let lower = last.to_ascii_lowercase();
    if after_query && ["key", "apikey", "api_key", "api-key"].contains(&lower.as_str()) {
        return Some(("api-key", 16));
    }
    if !["pass", "pwd", "pw", "kennwort", "secret", "salt", "token", "key"].iter().any(|word| lower.contains(word)) {
        return None;
    }
    let words = words_of(last);
    // `password2`, `smtp_pass_1`.
    let mut names = words.iter().rev().map(|word| word.trim_end_matches(|sign: char| sign.is_ascii_digit())).filter(|word| !word.is_empty());
    let (word, before) = (names.next()?, names.next().unwrap_or(""));
    let ends = |all: &[&str]| all.iter().any(|end| word.ends_with(end));
    // `$dbPassWord`, `$pass_word`: the word for a password, written in two.
    let whole = words.concat();
    let whole = whole.trim_end_matches(|sign: char| sign.is_ascii_digit());
    let whole_ends = |all: &[&str]| all.iter().any(|end| whole.ends_with(end));
    let in_two = whole_ends(&["password", "passwort", "kennwort", "passphrase", "passwd"]);
    let short = ["pass", "pwd", "pw"].iter().any(|end| word.strip_suffix(end).is_some_and(|start| start.is_empty() || ACCOUNTS.contains(&start)));
    if short || in_two {
        Some(("password", 4))
    } else if whole_ends(&["apikey"]) || (word == "key" && before == "api") {
        // `$smsapi_key`, `$GoogleAPIkey`, `$maps_api3_key`.
        Some(("api-key", 16))
    } else if ends(&["secret"]) || word == "salt" {
        Some(("secret", 4))
    } else if whole_ends(&["secretkey", "privatekey", "authkey", "accesskey"]) && word != "accesskey" {
        // `shopsecret_key`, `twitter_oauth_key`: nothing else has such a name. `accesskey` in one word is a field of HTML.
        Some(("secret-key", 4))
    } else if (word == "key" && KEY_WORDS.contains(&before)) || word.strip_suffix("key").is_some_and(|start| KEY_WORDS.contains(&start) && start != "access") {
        Some(("secret-key", 8))
    } else if lower.ends_with("logged_in_key") || lower.ends_with("nonce_key") {
        Some(("secret-key", 24))
    } else if ends(&["token"]) {
        Some(("token", 4))
    } else {
        None
    }
}

/// Whether a value has small letters, capitals and digits, as a password that a person has to make for a site.
fn is_mixed(value: &[u8]) -> bool {
    value.len() >= 8 && value.iter().any(u8::is_ascii_digit) && value.iter().any(u8::is_ascii_uppercase) && value.iter().any(u8::is_ascii_lowercase)
}

/// Whether a value is nothing but variables and signs between them: `$password`, `$PREFIX-$SUFFIX`.
fn is_all_variables(text: &str) -> bool {
    let mut parts = text.split('$');
    let first = parts.next().unwrap_or("");
    let signs_only = |part: &str| !part.chars().any(char::is_alphanumeric);
    signs_only(first) && text.contains('$') && parts.all(|part| part.starts_with(|sign: char| sign.is_ascii_alphabetic() || sign == '_') && signs_only(part.trim_start_matches(|sign: char| sign.is_ascii_alphanumeric() || sign == '_')))
}

/// What a value beside the name of a secret is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Worth {
    Secret,
    /// A word that stands for a password as often as it is one ([`WEAK_WORDS`]).
    Weak,
    /// A placeholder, a reference, code, or too short to be one.
    Nothing,
}

impl Worth {
    /// The class of a value that a name announces.
    fn class(self) -> Option<Class> {
        match self {
            Worth::Secret => Some(Class::Live),
            Worth::Weak => Some(Class::Listed),
            Worth::Nothing => None,
        }
    }
}

/// Words that people take for a password and programs for its name. In a call that signs in somewhere and in a file of settings they are one.
static WEAK_WORDS: [&str; 5] = ["geheim", "passwort", "passwd", "pass", "notasecret"];

fn is_weak(value: &[u8]) -> bool {
    WEAK_WORDS.iter().any(|word| value.eq_ignore_ascii_case(word.as_bytes()))
}

/// Whether a value is a literal secret and not a placeholder, a reference or code. `dollar`: a `$` in it may stand for a variable.
fn worth(value: &[u8], quote: Quote, dollar: bool) -> Worth {
    if !is_literal(value, quote, dollar) {
        Worth::Nothing
    } else if is_weak(value) {
        Worth::Weak
    } else {
        Worth::Secret
    }
}

fn is_literal(value: &[u8], quote: Quote, dollar: bool) -> bool {
    let Ok(text) = std::str::from_utf8(value) else { return true };
    let lower = text.to_ascii_lowercase();
    if text.len() < if quote == Quote::Bare { 6 } else { 4 } {
        return false;
    }
    if text.bytes().all(|byte| byte == text.as_bytes()[0]) {
        return false;
    }
    // A template, a list, a sentence, a class. A password may start with `%` or `*`: then it has more in it than a form for a number.
    if ["{", "<", "["].iter().any(|start| text.starts_with(start)) || (!is_mixed(value) && text.starts_with(['%', '*'])) || ["{{", "::", "${", " "].iter().any(|part| text.contains(part)) {
        return false;
    }
    let bytes = text.as_bytes();
    // `$name`, `$_POST`: a variable. In single quotes PHP has none, and a value that is only `$name` stands for one in many files.
    let variable = |at: usize| bytes[at] == b'$' && bytes.get(at + 1).is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_');
    if (dollar && quote != Quote::Single && (0..bytes.len()).any(variable)) || is_all_variables(text) || (variable(0) && bytes[1..].iter().all(|byte| byte.is_ascii_alphabetic() || b"_->[]'\"".contains(byte))) {
        return false;
    }
    // `md5(...)`, `required|min:8`: a call and a list of rules, in quotes too.
    let call = text.split_once('(').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_lowercase() || b"_->$:0123456789".contains(&byte)) && (quote == Quote::Bare || text.ends_with(')')));
    let rules = text.contains('|') && text.split('|').all(|rule| !rule.is_empty() && rule.bytes().all(|byte| byte.is_ascii_lowercase() || b"_:,.=0123456789".contains(&byte)) && rule.starts_with(|c: char| c.is_ascii_lowercase()));
    if call || rules || (quote == Quote::Bare && text.contains('(')) {
        return false;
    }
    if quote == Quote::Bare && text.contains('_') && text.bytes().all(|byte| byte.is_ascii_uppercase() || byte == b'_') {
        return false; // a constant: DB_PASSWORD. One with a digit in it (`SHOP_2024_XK`) may be a password, and in a program the place says it.
    }
    if lower.starts_with("password") && lower["password".len()..].bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    static WORDS: [&str; 34] = [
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
fn assignments(line: &[u8], lang: Lang, dollar: bool, out: &mut Hits) {
    let browser = matches!(lang, Lang::Script | Lang::Page);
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
            // `putenv('DB_PASSWORD=...')`: the name is read again, without its quote.
            if line.get(end) != Some(&quote) {
                at = start + 1;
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
        let is_laravel = key.eq_ignore_ascii_case("app_key");
        let named = secret_name(&key, after_query);
        if !is_laravel && named.is_none() {
            continue;
        }
        let Some((value, quoted)) = value_at(line, skip_space(line, sep + sep_len)) else { continue };
        if is_laravel {
            if value.starts_with(b"base64:") && value.len() >= 27 {
                out.push(("laravel-app-key", Class::Live, Some(span_of(line, value))));
            }
            continue;
        }
        let Some((kind, shortest)) = named else { continue };
        // `'PW' => 'Palau'`, `'PW' => '+680'`: a country. And `pw` is a variable that a tool named in a program for the browser.
        if (key == "PW" && sep_len == 2 && (value == b"Palau" || value.first() == Some(&b'+'))) || (key == "pw" && browser && line.len() > 1000) {
            continue;
        }
        if value.len() < shortest {
            continue;
        }
        // A word that says itself, the start of a longer text, and words that stand for a password as often as they are one: shown.
        // So are two or three words that look like a password.
        let spaces = value.iter().filter(|&&byte| byte == b' ').count();
        let is_phrase = quoted != Quote::Bare && (1..=2).contains(&spaces) && is_mixed(value);
        let by_machine = kind == "token" && value.len() >= 36 && value.iter().all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(byte)) && value.iter().any(u8::is_ascii_digit);
        let class = match worth(value, quoted, dollar) {
            Worth::Weak => Class::Listed,
            Worth::Secret if is_phrase || (quoted != Quote::Bare && (repeats(&key, value) || goes_on(line, value))) => Class::Listed,
            Worth::Nothing if is_phrase => Class::Listed,
            Worth::Nothing if !by_machine => continue,
            Worth::Secret | Worth::Nothing if kind == "api-key" && browser => Class::Public,
            Worth::Secret | Worth::Nothing => Class::Live,
        };
        out.push((kind, class, Some(span_of(line, value))));
    }
}

/// Whether a value says the name again: `const OPTION_RECAPTCHA_SECRET = 'recaptcha-secret'`.
fn repeats(key: &str, value: &[u8]) -> bool {
    let own = words_of(key);
    let said = words_of(&String::from_utf8_lossy(value));
    said.len() > 1 && said.iter().all(|word| own.contains(word))
}

/// Whether a text in quotes is only the start of a longer one: `'webhook_' . wp_generate_password()`. A whole secret before something else
/// (`'Zq81...' . $host`) is none: it has digits, is long, and does not end with the sign of a start.
fn goes_on(line: &[u8], value: &[u8]) -> bool {
    let (_, end) = span_of(line, value);
    let after = &line[skip_space(line, end + 1).min(line.len())..];
    let next = after.get(1..).map_or(0, |rest| skip_space(rest, 0)) + 1;
    let is_joined = matches!(after.first(), Some(b'.' | b'+')) && after.get(next).is_some_and(|&byte| byte == b'$' || byte.is_ascii_alphabetic() || byte == b'\\' || byte == b'(');
    is_joined && (value.len() < 8 || !value.iter().any(u8::is_ascii_digit) || value.last().is_some_and(|byte| b"_-=/:. ".contains(byte)))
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
fn identified_by(line: &[u8], dollar: bool, out: &mut Hits) {
    let lower = line.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = find(&lower, b"identified by", from) {
        from = at + 1;
        if let Some((value, quote @ (Quote::Single | Quote::Double))) = value_at(line, skip_space(line, at + "identified by".len())) {
            match worth(value, quote, dollar) {
                Worth::Secret | Worth::Weak => out.push(("sql-password", Class::Live, Some(span_of(line, value)))),
                Worth::Nothing => {}
            }
        }
    }
}

/// The most bytes of a line that one call is read over.
const CALL_BYTES: usize = 1_000;

/// A literal password in a call that signs in somewhere, in one line, wherever the call stands: in a comment (an old connection), in a text, in
/// notes. Each call is read from its name on, for the lexer skips what is behind `//` or after an apostrophe.
fn connect_calls(line: &[u8], out: &mut Hits) {
    let lower = line.to_ascii_lowercase();
    if !names_call(&lower) {
        return;
    }
    let open = b"<?php ";
    for (name, index) in CONNECT_CALLS {
        let mut from = 0;
        while let Some(at) = find(&lower, name.as_bytes(), from) {
            from = at + name.len();
            let is_name = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
            if lower[..at].last().is_some_and(is_name) || lower.get(skip_space(line, from)) != Some(&b'(') {
                continue;
            }
            let php = [&open[..], &line[at..line.len().min(at + CALL_BYTES)]].concat();
            // The first token is the `<?php`.
            if let Some((start, end, class)) = connect_argument(&phpscan::lex(&php, true).tokens, 1, index) {
                // `my_password` of an example. In the code of the program itself the reader of the whole file says it.
                let class = if is_word_of_code("password", &php[start..end], false) { Class::Listed } else { class };
                out.push(("db-password", class, Some((at + start - open.len(), at + end - open.len()))));
            }
        }
    }
}

/// `CURLOPT_USERPWD, 'user:password'`, also as `=>` in a list.
fn user_and_password(line: &[u8], dollar: bool, out: &mut Hits) {
    for name in [&b"CURLOPT_USERPWD"[..], b"CURLOPT_PROXYUSERPWD"] {
        let Some(end) = find(line, name, 0).map(|at| at + name.len()) else { continue };
        let sep = skip_space(line, end);
        let start = if line[sep..].starts_with(b"=>") { sep + 2 } else { sep + 1 };
        let Some((value, quote @ (Quote::Single | Quote::Double))) = value_at(line, skip_space(line, start)) else { continue };
        let Some(colon) = value.iter().position(|&byte| byte == b':') else { continue };
        if let Some(class) = worth(&value[colon + 1..], quote, dollar).class() {
            out.push(("password", class, Some(span_of(line, &value[colon + 1..]))));
        }
    }
}

/// `<password>value</password>` of a file of settings.
fn in_tags(line: &[u8], out: &mut Hits) {
    let mut from = 0;
    while let Some(at) = find(line, b"</", from) {
        from = at + 2;
        let name = line[at + 2..].iter().take_while(|&&byte| is_key_byte(byte)).count();
        let Some(open) = line[..at].iter().rposition(|&byte| byte == b'>') else { continue };
        let value = line[open + 1..at].trim_ascii();
        let Some((kind, shortest)) = secret_name(&String::from_utf8_lossy(&line[at + 2..at + 2 + name]), false) else { continue };
        if let Some(class) = worth(value, Quote::Double, false).class().filter(|_| value.len() >= shortest) {
            out.push((kind, class, Some(span_of(line, value))));
        }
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
    let Some((kind, shortest)) = secret_name(&String::from_utf8_lossy(name), false) else { return false };
    let value = line[sign + 1..].trim_ascii();
    let value = value.strip_prefix(b"\"").and_then(|value| value.strip_suffix(b"\"")).or_else(|| value.strip_prefix(b"'").and_then(|value| value.strip_suffix(b"'"))).unwrap_or(value);
    // Code of a program (`NAME=$(cat x)`, a call) is no value; a name of its own form is for the general reading.
    if value.contains(&b' ') || value.starts_with(b"$") || value.ends_with(b";") || value.ends_with(b",") || name == b"APP_KEY" || value.len() < shortest {
        return false;
    }
    if let Some(class) = worth(value, Quote::Single, false).class() {
        out.push((kind, class, Some(span_of(line, value))));
    }
    true
}

/// `mysql://user:password@host`, `redis://:password@host`: a password in an address.
fn in_urls(line: &[u8], dollar: bool, out: &mut Hits) {
    let mut from = 0;
    while let Some(at) = find(line, b"://", from) {
        from = at + 3;
        let rest = &line[from..];
        let end = rest.iter().position(|byte| matches!(byte, b'/' | b'?' | b'#' | b'"' | b'\'' | b' ' | b'<' | b'>' | b'\\' | b'`')).unwrap_or(rest.len());
        let Some(sign) = rest[..end].iter().rposition(|&byte| byte == b'@') else { continue };
        let Some(colon) = rest[..sign].iter().position(|&byte| byte == b':') else { continue };
        let value = &rest[colon + 1..sign];
        if let Some(class) = worth(value, Quote::Double, dollar).class().filter(|_| !value.starts_with(b":")) {
            out.push(("url-password", class, Some(span_of(line, value))));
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
