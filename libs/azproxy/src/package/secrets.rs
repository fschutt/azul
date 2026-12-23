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
//! - assignments of a literal to a name that says password, secret, token or key (`.env`, PHP arrays and `define`, JSON, YAML, URLs);
//! - `IDENTIFIED BY '...'` and a literal password in `new PDO(...)`, `mysqli_connect(...)`;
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

use azlin_keyfind as keyfind;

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

/// [`scan_file`], and the values of the live findings go into `values`.
pub(crate) fn scan_bytes(path: &str, bytes: &[u8], limits: ScanLimits, mut values: Option<&mut Values>) -> Vec<Finding> {
    let limits = limits.capped();
    let mut out: Vec<Finding> = scan_name(path).into_iter().collect();
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return out;
    }
    let browser = is_browser_file(path);
    let code = !names_settings(path) && (super::detect::is_php_path(path) || browser || path.to_ascii_lowercase().ends_with(".test"));
    let (mut live, mut others) = (0usize, 0usize);
    // The whole file once more for the keys: keyfind reads the lines after a marker and says whether the key is encrypted.
    let keys = keyfind::scan(bytes, &keyfind::Limits { max_bytes: bytes.len().max(1), max_hits: limits.max_findings });
    let encrypted = |line: usize| keys.hits.iter().filter(|hit| hit.line as usize == line && hit.has_body).all(|hit| hit.encrypted == Some(true));
    // The comments and the code of a library that reads keys name the marker, and no key follows.
    let is_bare = |line: usize| {
        let mut on_line = keys.hits.iter().filter(|hit| hit.line as usize == line).peekable();
        // Where the finder stopped, nobody looked at the rest of the line.
        let is_cut = keys.truncated && keys.hits.last().is_some_and(|hit| hit.line as usize == line);
        !is_cut && on_line.peek().is_some() && on_line.all(|hit| !hit.has_body)
    };
    for (at, line) in bytes.split(|&byte| byte == b'\n').enumerate() {
        // Only what is refused counts: a file full of harmless words must not hide a secret behind them.
        if live >= limits.max_findings {
            break;
        }
        // Whether the line names an account; read once for a line, however many values it has.
        let mut account: Option<bool> = None;
        let mut on_line: Vec<(&'static str, usize)> = Vec::new();
        let line = &line[..line.len().min(limits.max_line_bytes)];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        for (kind, class, span) in scan_line_spans(line, browser) {
            if kind == "private-key" && is_bare(at + 1) {
                continue;
            }
            let is_word = class == Class::Live && code && span.is_some_and(|(start, end)| is_word_of_code(kind, &line[start..end])) && !*account.get_or_insert_with(|| names_account(line));
            let class = if is_word { Class::Listed } else { class };
            if let (Some(values), Some((start, end)), Class::Live) = (values.as_deref_mut(), span, class) {
                values.keep(&line[start..end], format!("{path}:{}", at + 1), limits.max_findings);
            }
            let kind = if kind == "private-key" && keys.hits.iter().any(|hit| hit.line as usize == at + 1) && encrypted(at + 1) { "private-key-encrypted" } else { kind };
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
pub static BY_NAME: [&str; 5] = ["password", "secret", "token", "api-key", "sql-password"];

/// Whether the name of a file, or a folder `config` above it, says that it holds settings: a value in it is never a word of the program.
#[must_use]
pub fn names_settings(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    ["config", "conf.", "setting", "database", "connect", "credential", "secret", "init", "db", "param", ".local", "local.", ".env", "env."].iter().any(|word| name.contains(word)) || lower.split('/').any(|part| part == "config")
}

/// The words that programs write beside a name like `password` or `token`: the name of a field, a type, a cast, a form.
static PROGRAM_WORDS: [&str; 64] = [
    "password", "passwords", "passwd", "pass", "pwd", "pw", "secret", "secrets", "token", "tokens", "key", "keys", "salt", "hash", "hashed", "hashes", "hasher", "encrypted", "encrypt", "plain", "text", "string", "bool", "boolean", "int",
    "integer", "array", "object", "mixed", "null", "field", "fields", "input", "type", "types", "name", "names", "label", "title", "value", "values", "id", "form", "reset", "forgot", "forgotten", "lost", "change", "changed", "new",
    "old", "current", "confirm", "confirmation", "repeat", "retype", "csrf", "xsrf", "nonce", "header", "cookie", "auth", "login", "required",
];

/// Whether the value beside a name of [`BY_NAME`] is a word of the program and no secret: `'password' => 'hashed'`,
/// `'reset' => 'new-password'`, `{token: "keyword.operator"}`. A word of a language is a password as good as another, so for a password only
/// the words of [`PROGRAM_WORDS`] count. A token is made by a machine: a short one without a digit, or words with dots between them, is none.
pub(crate) fn is_word_of_code(kind: &str, value: &[u8]) -> bool {
    if value.iter().any(u8::is_ascii_digit) {
        return false;
    }
    let words: Vec<String> = value.split(|byte| !byte.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).map(|word| String::from_utf8_lossy(word).to_ascii_lowercase()).collect();
    if words.is_empty() || words.iter().all(|word| PROGRAM_WORDS.contains(&word.as_str())) {
        return !words.is_empty();
    }
    let by_machine = kind == "token" || kind == "api-key";
    by_machine && (value.len() < 16 || (words.len() > 1 && words.iter().all(|word| word.len() < 16) && value.iter().all(|byte| byte.is_ascii_lowercase() || b"._:-@ ".contains(byte))))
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

static PREFIXES: [Prefix; 25] = [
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
fn value_at(line: &[u8], at: usize) -> Option<(&[u8], bool)> {
    let first = *line.get(at)?;
    if first == b'\'' || first == b'"' || first == b'`' {
        let mut end = at + 1;
        while end < line.len() && line[end] != first {
            end += if line[end] == b'\\' { 2 } else { 1 };
        }
        return (end < line.len()).then(|| (&line[at + 1..end], true));
    }
    let end = at + line[at..].iter().take_while(|&&byte| !matches!(byte, b' ' | b'\t' | b'\r' | b';' | b',' | b')' | b'#' | b'&' | b'\'' | b'"' | b'<' | b'>')).count();
    (end > at).then(|| (&line[at..end], false))
}

/// The kind of a secret that a name announces.
fn secret_name(key: &str, after_query: bool) -> Option<&'static str> {
    let key = key.to_ascii_lowercase();
    let last = key.rsplit('.').next().unwrap_or(&key);
    if after_query && ["key", "apikey", "api_key", "api-key"].contains(&last) {
        return Some("api-key");
    }
    static NAMES: [(&str, &str); 13] = [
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
fn literal_value(value: &[u8], quoted: bool) -> bool {
    let Ok(text) = std::str::from_utf8(value) else { return true };
    let lower = text.to_ascii_lowercase();
    if text.len() < if quoted { 4 } else { 6 } {
        return false;
    }
    if text.bytes().all(|byte| byte == text.as_bytes()[0]) {
        return false;
    }
    // Code, a reference, a template, a rule list (`required|min:8`) or a sentence.
    if ["{", "<", "%", "[", "*"].iter().any(|start| text.starts_with(start)) || ["$", "(", "{{", "::", "|", " "].iter().any(|part| text.contains(part)) {
        return false;
    }
    if !quoted && text.contains('_') && text.bytes().all(|byte| byte.is_ascii_uppercase() || byte == b'_') {
        return false; // a constant: DB_PASSWORD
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
fn assignments(line: &[u8], browser: bool, out: &mut Hits) {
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
        let sep = skip_space(line, after);
        let rest = &line[sep..];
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
        if kind == "api-key" && value.len() < 16 {
            continue;
        }
        if literal_value(value, quoted) {
            let class = if kind == "api-key" && browser { Class::Public } else { Class::Live };
            out.push((kind, class, Some(span_of(line, value))));
        }
    }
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
        if let Some((value, true)) = value_at(line, skip_space(line, at + "identified by".len())) {
            if literal_value(value, true) {
                out.push(("sql-password", Class::Live, Some(span_of(line, value))));
            }
        }
    }
}

/// A literal password in the call that opens a database connection: the third argument of `new PDO(`, `new mysqli(`,
/// `mysqli_connect(`, `mysql_connect(`, the fourth of `mysqli_real_connect(`.
fn connect_calls(line: &[u8], out: &mut Hits) {
    let lower = line.to_ascii_lowercase();
    for (call, index) in [("new pdo(", 2), ("new mysqli(", 2), ("mysqli_connect(", 2), ("mysql_connect(", 2), ("mysqli_real_connect(", 3)] {
        let call = call.as_bytes();
        let mut from = 0;
        while let Some(at) = find(&lower, call, from) {
            from = at + 1;
            if let Some((value, quoted)) = argument(line, at + call.len(), index) {
                if quoted && literal_value(value, true) {
                    out.push(("db-password", Class::Live, Some(span_of(line, value))));
                }
            }
        }
    }
}

/// The argument number `index` of a call whose arguments start at `at`, when it is a quoted string or a bare word.
fn argument(line: &[u8], at: usize, index: usize) -> Option<(&[u8], bool)> {
    let mut depth = 0usize;
    let mut count = 0;
    let mut start = at;
    let mut cursor = at;
    while cursor < line.len() {
        match line[cursor] {
            b'\'' | b'"' => {
                let quote = line[cursor];
                cursor += 1;
                while cursor < line.len() && line[cursor] != quote {
                    cursor += if line[cursor] == b'\\' { 2 } else { 1 };
                }
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth > 0 => depth -= 1,
            b')' if depth == 0 => break,
            b',' if depth == 0 => {
                if count == index {
                    break;
                }
                count += 1;
                start = cursor + 1;
            }
            _ => {}
        }
        cursor += 1;
    }
    if count != index {
        return None;
    }
    let value_start = skip_space(line, start);
    let (value, quoted) = value_at(line, value_start)?;
    // The argument is only this value: `'a' . $b` is code.
    let after = skip_space(line, value_start + value.len() + if quoted { 2 } else { 0 });
    matches!(line.get(after), Some(b',' | b')') | None).then_some((value, quoted))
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
