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
//! - assignments of a literal to a name that says password, secret, token or key (`.env`, PHP arrays and `define`, JSON, YAML, URLs);
//! - `IDENTIFIED BY '...'` and a literal password in `new PDO(...)`, `mysqli_connect(...)`;
//! - `.env` files (not `.env.example`).
//!
//! Placeholders (`secret`, `changeme`, `your_key_here`, `env('X')`, `${X}`, `xxxx`, `password2`) are not findings.

use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Command, Stdio},
};

/// Whether a finding is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// A secret: refused until it is moved, removed from history, or marked public by design.
    Live,
    /// Public by design (a browser key): a warning.
    Public,
}

/// One secret, by place and kind. It never holds the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    /// From 1; 0 for a finding about the file as a whole (its name).
    pub line: usize,
    pub kind: &'static str,
    pub class: Class,
    /// The commit (12 hex digits) that added it, for a finding in history.
    pub commit: Option<String>,
}

impl Finding {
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
    /// The most bytes of `git log -p` read.
    pub max_history_bytes: u64,
    /// The longest line looked at (a longer one is looked at up to here).
    pub max_line_bytes: usize,
}

pub const DEFAULT_SCAN: ScanLimits = ScanLimits { max_findings: 1000, max_history_bytes: 512 * 1024 * 1024, max_line_bytes: 1024 * 1024 };
pub const HARD_SCAN: ScanLimits = ScanLimits { max_findings: 100_000, max_history_bytes: 8 * 1024 * 1024 * 1024, max_line_bytes: 16 * 1024 * 1024 };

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
    Some(Finding { path: path.to_string(), line: 0, kind, class: Class::Live, commit: None })
}

/// The findings in the bytes of one file (and in its name). A file with a NUL byte in its first 8000 bytes is binary: only its name
/// is looked at.
#[must_use]
pub fn scan_file(path: &str, bytes: &[u8], limits: ScanLimits) -> Vec<Finding> {
    let limits = limits.capped();
    let mut out: Vec<Finding> = scan_name(path).into_iter().collect();
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return out;
    }
    let browser = is_browser_file(path);
    // The whole file once more for the keys: keyfind reads the lines after a marker and says whether the key is encrypted.
    let keys = keyfind::scan(bytes, &keyfind::Limits { max_bytes: bytes.len().max(1), max_hits: limits.max_findings });
    let encrypted = |line: usize| keys.hits.iter().any(|hit| hit.line as usize == line && hit.encrypted == Some(true));
    for (at, line) in bytes.split(|&byte| byte == b'\n').enumerate() {
        if out.len() >= limits.max_findings {
            break;
        }
        let line = &line[..line.len().min(limits.max_line_bytes)];
        for (kind, class) in scan_line(line, browser) {
            let kind = if kind == "private-key" && encrypted(at + 1) { "private-key-encrypted" } else { kind };
            out.push(Finding { path: path.to_string(), line: at + 1, kind, class, commit: None });
        }
    }
    out.truncate(limits.max_findings);
    out
}

/// A file that a browser gets as it is: a key in it is public already.
fn is_browser_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".js", ".mjs", ".jsx", ".ts", ".tsx", ".vue", ".svelte", ".html", ".htm"].iter().any(|end| lower.ends_with(end))
}

/// The kinds found in one line, each once.
#[must_use]
pub fn scan_line(line: &[u8], browser: bool) -> Vec<(&'static str, Class)> {
    let mut out = Vec::new();
    if !keyfind::scan(line, &keyfind::Limits { max_bytes: line.len().max(1), max_hits: 1 }).hits.is_empty() {
        out.push(("private-key", Class::Live));
    }
    prefixed(line, &mut out);
    assignments(line, browser, &mut out);
    identified_by(line, &mut out);
    connect_calls(line, &mut out);
    let mut seen = Vec::new();
    out.retain(|item| {
        let fresh = !seen.contains(item);
        seen.push(*item);
        fresh
    });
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

fn prefixed(line: &[u8], out: &mut Vec<(&'static str, Class)>) {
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
                out.push((known.kind, known.class));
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
fn assignments(line: &[u8], browser: bool, out: &mut Vec<(&'static str, Class)>) {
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
                out.push(("laravel-app-key", Class::Live));
            }
            continue;
        }
        let Some(kind) = secret_name(&key, after_query) else { continue };
        if kind == "api-key" && value.len() < 16 {
            continue;
        }
        if literal_value(value, quoted) {
            let class = if kind == "api-key" && browser { Class::Public } else { Class::Live };
            out.push((kind, class));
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
fn identified_by(line: &[u8], out: &mut Vec<(&'static str, Class)>) {
    let lower = line.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = find(&lower, b"identified by", from) {
        from = at + 1;
        if let Some((value, true)) = value_at(line, skip_space(line, at + "identified by".len())) {
            if literal_value(value, true) {
                out.push(("sql-password", Class::Live));
            }
        }
    }
}

/// A literal password in the call that opens a database connection: the third argument of `new PDO(`, `new mysqli(`,
/// `mysqli_connect(`, `mysql_connect(`, the fourth of `mysqli_real_connect(`.
fn connect_calls(line: &[u8], out: &mut Vec<(&'static str, Class)>) {
    let lower = line.to_ascii_lowercase();
    for (call, index) in [("new pdo(", 2), ("new mysqli(", 2), ("mysqli_connect(", 2), ("mysql_connect(", 2), ("mysqli_real_connect(", 3)] {
        let call = call.as_bytes();
        let mut from = 0;
        while let Some(at) = find(&lower, call, from) {
            from = at + 1;
            if let Some((value, quoted)) = argument(line, at + call.len(), index) {
                if quoted && literal_value(value, true) {
                    out.push(("db-password", Class::Live));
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

/// What the history scan found.
#[derive(Clone, Debug, Default)]
pub struct History {
    pub findings: Vec<Finding>,
    /// More findings than the cap, or more history than the cap of bytes.
    pub capped: bool,
    pub commits: usize,
}

/// Reads the text of `git log -p` and finds what each commit added. The line numbers are those of the file in that commit.
#[derive(Debug, Default)]
pub struct LogScanner {
    commit: String,
    path: Option<String>,
    line: usize,
    added_left: usize,
    removed_left: usize,
    browser: bool,
    pub history: History,
    max_findings: usize,
}

impl LogScanner {
    #[must_use]
    pub fn new(limits: ScanLimits) -> LogScanner {
        LogScanner { max_findings: limits.capped().max_findings, ..LogScanner::default() }
    }

    fn push(&mut self, finding: Finding) {
        if self.history.findings.contains(&finding) {
            return;
        }
        if self.history.findings.len() >= self.max_findings {
            self.history.capped = true;
            return;
        }
        self.history.findings.push(finding);
    }

    /// One line of the log, without its newline.
    pub fn line(&mut self, text: &[u8]) {
        if self.added_left > 0 || self.removed_left > 0 {
            match text.first() {
                Some(b'+') if self.added_left > 0 => {
                    self.added_left -= 1;
                    let at = self.line;
                    self.line += 1;
                    if let Some(path) = self.path.clone() {
                        for (kind, class) in scan_line(&text[1..], self.browser) {
                            self.push(Finding { path: path.clone(), line: at, kind, class, commit: Some(self.commit.clone()) });
                        }
                    }
                    return;
                }
                Some(b'-') if self.removed_left > 0 => {
                    self.removed_left -= 1;
                    return;
                }
                Some(b'\\') => return,
                _ => {
                    self.added_left = 0;
                    self.removed_left = 0;
                }
            }
        }
        if let Some(rest) = text.strip_prefix(b"commit ") {
            self.commit = String::from_utf8_lossy(&rest[..rest.len().min(12)]).into_owned();
            self.path = None;
            self.history.commits += 1;
        } else if text.starts_with(b"diff --git ") {
            self.path = None;
        } else if let Some(rest) = text.strip_prefix(b"+++ ") {
            let shown = String::from_utf8_lossy(rest).trim_matches('"').to_string();
            self.path = shown.strip_prefix("b/").map(str::to_string);
            if let Some(path) = self.path.clone() {
                self.browser = is_browser_file(&path);
                if let Some(mut finding) = scan_name(&path) {
                    finding.commit = Some(self.commit.clone());
                    self.push(finding);
                }
            }
        } else if text.starts_with(b"@@ ") {
            let header = String::from_utf8_lossy(text);
            let mut parts = header.split(' ').skip(1);
            let (removed, added) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let count = |part: &str| -> (usize, usize) {
                let part = &part[1.min(part.len())..];
                let (start, count) = part.split_once(',').unwrap_or((part, "1"));
                (start.parse().unwrap_or(0), count.parse().unwrap_or(0))
            };
            let (_, removed_count) = count(removed);
            let (start, added_count) = count(added);
            self.line = start;
            self.added_left = added_count;
            self.removed_left = removed_count;
        }
    }
}

/// Scans the history of the repository at `repo`: what every commit of every branch and tag added. It runs `git log` with the hooks,
/// the file monitor, the text conversion and the external diff of the repository turned off (the repository is not trusted), and
/// reads at most `max_history_bytes` of its output.
///
/// # Errors
///
/// A sentence when git is not on this computer or `git log` fails. A folder that is no git repository has no history: no error.
pub fn scan_history(repo: &Path, limits: ScanLimits) -> Result<History, String> {
    let limits = limits.capped();
    if !repo.join(".git").exists() {
        return Ok(History::default());
    }
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "core.pager=cat", "-c", "log.showSignature=false", "-c", "core.quotePath=false", "-c", "log.showRoot=true"])
        .args(["--no-pager", "log", "--all", "-p", "-U0", "--no-textconv", "--no-ext-diff", "--no-color", "--no-renames", "--src-prefix=a/", "--dst-prefix=b/", "--format=commit %H"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("git cannot be started ({error}): the history of {} was not scanned", repo.display()))?;
    let stdout = child.stdout.take().ok_or("git gave no output")?;
    let mut reader = BufReader::new(stdout.take(limits.max_history_bytes));
    let mut scanner = LogScanner::new(limits);
    let mut buffer = Vec::new();
    let mut read: u64 = 0;
    loop {
        buffer.clear();
        let count = reader.read_until(b'\n', &mut buffer).map_err(|error| format!("the output of git log cannot be read: {error}"))?;
        if count == 0 {
            break;
        }
        read += count as u64;
        if buffer.last() == Some(&b'\n') {
            buffer.pop();
        }
        let line = &buffer[..buffer.len().min(limits.max_line_bytes)];
        scanner.line(line);
    }
    let mut history = std::mem::take(&mut scanner.history);
    if read >= limits.max_history_bytes {
        history.capped = true;
        let _ = child.kill();
        let _ = child.wait();
        return Ok(history);
    }
    let status = child.wait().map_err(|error| format!("git log did not end: {error}"))?;
    if !status.success() {
        return Err(format!("git log failed in {} ({status})", repo.display()));
    }
    Ok(history)
}

#[cfg(test)]
#[path = "secrets_test.rs"]
mod tests;
