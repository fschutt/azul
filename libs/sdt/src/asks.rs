//! What a page asks for: the facts of a signed `.sdt` file that an admin approves, as a sorted set of short lines.
//!
//! [`of`] reads them from an open file ([`SdtFile`]: its signature holds and its digests are listed), never from what a person wrote
//! beside it. A line is a group ([`Group`]), its words and, where it is an amount (memory, storage), a number. Two builds ask for the same
//! when their sets are the same; a build asks for something new when one of its lines is not covered by the approved set
//! ([`Asks::new_over`]): the same group and words, and an amount that is not larger. Files that changed are no ask.
//!
//! The rule is one set comparison on purpose. azproxy and AzWorkspace both make it with this code, so what the admin saw is what the
//! proxy holds a later version against.
//!
//! What a browser may reach is read from the `Content-Security-Policy` rules of `sdt.toml` that go with every answer (`match = "/*"`):
//! a page without one may reach any host, and that is an ask of its own (`*`). The rules of single paths add their hosts.
//!
//! Every text is made safe to show ([`shown`]): a character that hides or turns text is written out, and a long text ends in the hash of
//! the whole, so that two texts that differ never give one line.

use std::fmt;

use crate::{
    app::Network,
    error::{Result, SdtError},
    sdtfile::SdtFile,
    sitemeta::{HeaderRule, SiteMeta},
    sitemeta_run::{MountSource, Program, Run, When},
    source::ReadAt,
    suite::Suite,
    text::{hex, is_format_mark},
    tomlite::{self, Table, Value},
};

/// The first line of the text form.
pub const HEADER: &str = "azlin-asks 1";
/// The most lines of one page: 20,000 statements and what else it asks for.
pub const MAX_ASKS: usize = 25_000;
/// The most bytes of the text form that are read.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// The most characters of one word.
pub const MAX_WORD_CHARS: usize = 300;
/// The entry of a package that lists the statements a page proposes (`format = "azl-statement-manifest"`).
pub const STATEMENTS_ENTRY: &str = "files/_azl/statements.toml";
/// The most bytes of the list of statements that are read.
pub const MAX_STATEMENTS_BYTES: u64 = 1024 * 1024;
/// The word for "any host".
pub const ANY: &str = "*";

/// What kind of thing is asked for. The order is the order of the review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// An address the page answers on.
    Host,
    /// The program the app runner starts, its command, its memory, its jobs.
    App,
    /// A secret the app gets.
    Secret,
    /// Files that stay across versions, on the server or in the browser.
    Storage,
    /// A database, and whether the page writes to it.
    Database,
    /// A statement.
    Statement,
    /// A host the page sends to, loads from, runs script from, posts forms to or sends visitors to.
    Outgoing,
    /// How visitors sign in.
    SignIn,
    /// What the page opens up: a file that looks like a secret, answers that other sites may read.
    Exposed,
}

impl Group {
    /// Every group, in the order of the review.
    pub const ALL: [Group; 9] = [Group::Host, Group::App, Group::Secret, Group::Storage, Group::Database, Group::Statement, Group::Outgoing, Group::SignIn, Group::Exposed];

    /// The word of the text form.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Group::Host => "host",
            Group::App => "app",
            Group::Secret => "secret",
            Group::Storage => "storage",
            Group::Database => "database",
            Group::Statement => "statement",
            Group::Outgoing => "outgoing",
            Group::SignIn => "sign-in",
            Group::Exposed => "exposed",
        }
    }

    /// The group of a word.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|group| group.word() == word)
    }
}

/// One thing a page asks for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ask {
    pub group: Group,
    /// What it is, from the general to the exact. The first word says what the others are.
    pub words: Vec<String>,
    /// How much, for an ask that is an amount: approving 512 covers 256.
    pub amount: Option<u64>,
}

impl Ask {
    /// An ask with these words, each made safe to show.
    #[must_use]
    pub fn new(group: Group, words: &[&str], amount: Option<u64>) -> Ask {
        Ask { group, words: words.iter().map(|word| shown(word)).collect(), amount }
    }

    /// The word at `at`, empty when there is none.
    #[must_use]
    pub fn word(&self, at: usize) -> &str {
        self.words.get(at).map_or("", String::as_str)
    }

    /// The line of the text form.
    #[must_use]
    pub fn to_line(&self) -> String {
        let amount = self.amount.map_or_else(|| "-".to_string(), |amount| amount.to_string());
        format!("{}\t{amount}\t{}", self.group.word(), self.words.join("\t"))
    }

    fn from_line(line: &str) -> Option<Ask> {
        let mut parts = line.split('\t');
        let group = Group::of_word(parts.next()?)?;
        let amount = match parts.next()? {
            "-" => None,
            number => Some(number.parse().ok()?),
        };
        let words: Vec<String> = parts.map(str::to_string).collect();
        let ask = Ask { group, words, amount };
        (!ask.words.is_empty() && ask.to_line() == line).then_some(ask)
    }

    /// Whether approving `self` approves `other`.
    #[must_use]
    pub fn covers(&self, other: &Ask) -> bool {
        if self.group != other.group {
            return false;
        }
        if self.words == other.words {
            return match (self.amount, other.amount) {
                (Some(have), Some(want)) => want <= have,
                (None, None) => true,
                _ => false,
            };
        }
        // Any host of one use covers each host of that use.
        self.group == Group::Outgoing && self.words.len() == 2 && other.words.len() == 2 && self.word(0) == other.word(0) && self.word(1) == ANY
    }
}

impl fmt::Display for Ask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.group.word(), self.words.join(" "))?;
        match self.amount {
            Some(amount) => write!(f, " {amount}"),
            None => Ok(()),
        }
    }
}

/// Everything one build asks for: each line once, sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asks {
    list: Vec<Ask>,
}

impl Asks {
    /// The set of these asks.
    ///
    /// # Errors
    ///
    /// `sdt-asks-many` for more than [`MAX_ASKS`].
    pub fn from_list(mut list: Vec<Ask>) -> Result<Asks> {
        list.sort();
        list.dedup();
        if list.len() > MAX_ASKS {
            return Err(SdtError::input("sdt-asks-many", format!("the page asks for {} things and at most {MAX_ASKS} are read", list.len())));
        }
        Ok(Asks { list })
    }

    /// The asks, sorted.
    #[must_use]
    pub fn list(&self) -> &[Ask] {
        &self.list
    }

    /// The asks of one group.
    pub fn of_group(&self, group: Group) -> impl Iterator<Item = &Ask> {
        self.list.iter().filter(move |ask| ask.group == group)
    }

    /// Whether `ask` is covered by this set.
    #[must_use]
    pub fn covers(&self, ask: &Ask) -> bool {
        // The exact line first. A statement is covered by nothing else, so a long list of them is looked up and never walked.
        self.list.binary_search(ask).is_ok() || (ask.group != Group::Statement && self.list.iter().filter(|have| have.group == ask.group).any(|have| have.covers(ask)))
    }

    /// The asks of this set that `approved` does not cover: empty when the build asks for nothing new.
    #[must_use]
    pub fn new_over(&self, approved: &Asks) -> Vec<&Ask> {
        self.list.iter().filter(|ask| !approved.covers(ask)).collect()
    }

    /// The text form: the header and one line for each ask.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        for ask in &self.list {
            text.push_str(&ask.to_line());
            text.push('\n');
        }
        text
    }

    /// Reads [`Asks::to_text`].
    ///
    /// # Errors
    ///
    /// `sdt-asks-text` for a text that is not written the one way it is written, `sdt-asks-many` over the cap.
    pub fn from_text(text: &str) -> Result<Asks> {
        let bad = |why: String| SdtError::input("sdt-asks-text", why);
        if text.len() > MAX_TEXT_BYTES {
            return Err(bad(format!("the list of what a page asks for is over {MAX_TEXT_BYTES} bytes")));
        }
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err(bad(format!("the list does not start with the line {HEADER:?}")));
        }
        let mut list = Vec::new();
        for (at, line) in lines.enumerate() {
            if list.len() >= MAX_ASKS {
                return Err(SdtError::input("sdt-asks-many", format!("the list has more than {MAX_ASKS} lines")));
            }
            list.push(Ask::from_line(line).ok_or_else(|| bad(format!("line {} is no line of the list", at + 2)))?);
        }
        let asks = Asks::from_list(list)?;
        if asks.to_text() != text {
            return Err(bad("the list is not sorted, or a line is there twice".to_string()));
        }
        Ok(asks)
    }
}

/// `text` as a word that is safe to show and to compare: a control character, a mark that hides or turns text and a white space other than
/// a blank are written out (`\u{202e}`), and a text over [`MAX_WORD_CHARS`] is cut and ends in the hash of the whole.
#[must_use]
pub fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_WORD_CHARS * 4));
    let mut count = 0usize;
    for c in text.chars() {
        if count >= MAX_WORD_CHARS {
            let digest = Suite::DEFAULT.digest(&[b"azlin-asks word", text.as_bytes()]);
            out.push_str("... #");
            out.push_str(&hex(&digest[..16]));
            return out;
        }
        if c == '\\' || c.is_control() || is_format_mark(c) || (c.is_whitespace() && c != ' ') {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
        count += 1;
    }
    out
}

/// What the build in `file` asks for.
///
/// # Errors
///
/// `sdt-asks-statements` for a list of statements that is no such list, `sdt-asks-many` over the cap, and the errors of reading an entry
/// whose bytes are not the ones that were signed.
pub fn of<R: ReadAt + ?Sized>(file: &SdtFile, source: &R) -> Result<Asks> {
    let mut list = of_meta(&file.meta);
    if let Some(entry) = file.index.find(STATEMENTS_ENTRY) {
        if entry.unpacked > MAX_STATEMENTS_BYTES {
            return Err(SdtError::input("sdt-asks-statements", format!("{STATEMENTS_ENTRY} is {} bytes and at most {MAX_STATEMENTS_BYTES} are read", entry.unpacked)));
        }
        let bytes = file.read_verified(source, entry)?;
        let text = String::from_utf8(bytes).map_err(|_| SdtError::input("sdt-asks-statements", format!("{STATEMENTS_ENTRY} is not text")))?;
        list.extend(statements(&text)?);
    }
    Asks::from_list(list)
}

/// The asks that `sdt.toml` alone says.
#[must_use]
pub fn of_meta(meta: &SiteMeta) -> Vec<Ask> {
    let mut list: Vec<Ask> = meta.site.hosts.iter().map(|host| Ask::new(Group::Host, &[host], None)).collect();
    if let Some(run) = &meta.run {
        of_run(run, &mut list);
    }
    if let Some(app) = meta.client.as_ref().and_then(|client| client.app.as_ref()) {
        list.push(Ask::new(Group::App, &["browser"], None));
        if app.persist != crate::app::Persist::None {
            list.push(Ask::new(Group::Storage, &["browser", app.persist.word()], Some(app.quota_mb)));
        }
        if let Network::Hosts(hosts) = &app.network {
            list.extend(hosts.iter().map(|host| Ask::new(Group::Outgoing, &["load", host], None)));
        }
    }
    if let Some(relay) = &meta.relay {
        list.push(Ask::new(Group::Database, &[&relay.alias, relay.mode.word()], None));
        if relay.allow_write {
            list.push(Ask::new(Group::Database, &[&relay.alias, "write"], None));
        }
        for (word, amount) in [("rows", relay.row_cap), ("statements", relay.stmts_per_10s), ("running", relay.max_running), ("connections", relay.conns_per_token), ("session", relay.session_life_s)] {
            list.push(Ask::new(Group::Database, &[&relay.alias, word], Some(amount)));
        }
        list.push(Ask::new(Group::Secret, &[&relay.secret_name], None));
    }
    if let Some(mode) = &meta.sign_in {
        list.push(Ask::new(Group::SignIn, &[mode], None));
    }
    of_policy(&meta.headers, &mut list);
    for redirect in &meta.redirects {
        if let Some(host) = other_host(&redirect.to) {
            list.push(Ask::new(Group::Outgoing, &["redirect", host], None));
        }
    }
    for path in &meta.package.allow {
        list.push(Ask::new(Group::Exposed, &["secret-file", path], None));
    }
    for (name, value) in meta.headers.iter().flat_map(|rule| &rule.set) {
        if name.eq_ignore_ascii_case("Access-Control-Allow-Origin") {
            list.push(Ask::new(Group::Exposed, &["read-by", value.trim()], None));
        }
    }
    list
}

/// What `[run]` asks for.
fn of_run(run: &Run, list: &mut Vec<Ask>) {
    match &run.program {
        Program::Package { tool, version, sha256 } => list.push(Ask::new(Group::App, &["program", tool, version, sha256], None)),
        Program::Module(path) => list.push(Ask::new(Group::App, &["module", path], None)),
    }
    list.push(Ask::new(Group::App, &["command", &run.command.join(" ")], None));
    list.push(Ask::new(Group::App, &["memory-mb"], Some(run.limits.memory_mb)));
    list.push(Ask::new(Group::App, &["concurrency"], Some(run.limits.concurrency)));
    for job in &run.jobs {
        let when = match job.when {
            When::Every(seconds) => format!("every {seconds} s"),
            When::AfterStart => "after start".to_string(),
            When::BeforeSwitch => "before switch".to_string(),
        };
        list.push(Ask::new(Group::App, &["job", &job.name, &when, &job.command.join(" ")], None));
    }
    for name in &run.secrets {
        list.push(Ask::new(Group::Secret, &[name], None));
    }
    for (_, value) in &run.env {
        for part in value.split("${secret:").skip(1) {
            if let Some((name, _)) = part.split_once('}') {
                list.push(Ask::new(Group::Secret, &[name], None));
            }
        }
    }
    for mount in &run.mounts {
        if let MountSource::Persist { name, quota_mb, .. } = &mount.source {
            list.push(Ask::new(Group::Storage, &["server", name, &mount.guest], Some(*quota_mb)));
        }
    }
}

/// The directives that decide where a page loads from and sends to. Each one falls back to `default-src`.
static LOADS: [&str; 10] = ["connect-src", "img-src", "media-src", "font-src", "style-src", "frame-src", "child-src", "worker-src", "object-src", "manifest-src"];

/// The hosts a browser may reach, from the `Content-Security-Policy` rules.
fn of_policy(rules: &[HeaderRule], list: &mut Vec<Ask>) {
    let mut everywhere = false;
    for rule in rules {
        let Some((_, value)) = rule.set.iter().find(|(name, _)| name.eq_ignore_ascii_case("Content-Security-Policy")) else { continue };
        everywhere |= rule.pattern == "/*";
        for (usage, names) in [("load", LOADS.as_slice()), ("script", ["script-src"].as_slice()), ("form", ["form-action"].as_slice())] {
            for name in names {
                for host in hosts_of(value, name, *name != "form-action") {
                    list.push(Ask::new(Group::Outgoing, &[usage, &host], None));
                }
            }
        }
    }
    if !everywhere {
        for usage in ["load", "script", "form"] {
            list.push(Ask::new(Group::Outgoing, &[usage, ANY], None));
        }
    }
    // Any host of a use says it all: the single hosts beside it are left out.
    for usage in ["load", "script", "form"] {
        if list.iter().any(|ask| ask.group == Group::Outgoing && ask.word(0) == usage && ask.word(1) == ANY) {
            list.retain(|ask| ask.group != Group::Outgoing || ask.word(0) != usage || ask.word(1) == ANY);
        }
    }
}

/// The hosts that `directive` of a policy names. A header holds several policies with a comma between them, and a browser obeys all of
/// them: the first one that limits the directive is the answer. A policy that has neither the directive nor its fallback limits nothing.
fn hosts_of(header: &str, directive: &str, falls_back: bool) -> Vec<String> {
    for policy in header.split(',') {
        let find = |name: &str| {
            policy.split(';').find_map(|part| {
                let mut words = part.split_ascii_whitespace();
                words.next().filter(|word| word.eq_ignore_ascii_case(name)).map(|_| words.collect::<Vec<&str>>())
            })
        };
        let found = find(directive).or_else(|| if falls_back { find("default-src") } else { None });
        if let Some(sources) = found {
            let mut hosts: Vec<String> = sources.into_iter().filter_map(host_of_source).collect();
            hosts.sort();
            hosts.dedup();
            return hosts;
        }
    }
    vec![ANY.to_string()]
}

/// The host of one source of a policy: nothing for a keyword, a hash, a nonce, `data:` and `blob:`; any host for a bare scheme and `*`.
fn host_of_source(source: &str) -> Option<String> {
    let source = source.to_ascii_lowercase();
    if source.starts_with('\'') || matches!(source.as_str(), "data:" | "blob:" | "filesystem:" | "mediastream:") {
        return None;
    }
    if source == ANY || source.ends_with(':') {
        return Some(ANY.to_string());
    }
    let rest = source.split_once("://").map_or(source.as_str(), |(_, rest)| rest);
    let host = rest.split('/').next().unwrap_or(rest);
    let bare = host.split(':').next().unwrap_or(host);
    Some(if bare == ANY { ANY.to_string() } else { host.to_string() })
}

/// The host of a redirect that leaves the site.
fn other_host(to: &str) -> Option<&str> {
    let rest = to.strip_prefix("//").or_else(|| to.split_once("://").map(|(_, rest)| rest))?;
    rest.split(['/', '?', '#']).next().filter(|host| !host.is_empty())
}

/// The asks of a list of statements (`statements.toml`): one line for each, with its database, its kind, its name, what is bound from the
/// visitor's sign-in, and the keyed handle that stands for its exact text.
///
/// # Errors
///
/// `sdt-asks-statements` for a text that is no such list, and for a statement without a handle.
pub fn statements(text: &str) -> Result<Vec<Ask>> {
    let bad = |why: String| SdtError::input("sdt-asks-statements", format!("the list of statements: {why}"));
    let root = tomlite::parse(text).map_err(|error| bad(format!("line {}: {}", error.line, error.what)))?;
    if text_of(&root, "format") != Some("azl-statement-manifest") {
        return Err(bad("it does not say format = \"azl-statement-manifest\"".to_string()));
    }
    let rows = match root.get("stmt") {
        None => return Ok(Vec::new()),
        Some(Value::Arr(rows)) => rows,
        Some(_) => return Err(bad("stmt is no list".to_string())),
    };
    let mut list = Vec::with_capacity(rows.len().min(MAX_ASKS));
    for row in rows {
        let Value::Table(row) = row else { return Err(bad("a statement is no table".to_string())) };
        let handle = text_of(row, "handle").filter(|handle| !handle.is_empty() && handle.bytes().all(|b| b.is_ascii_alphanumeric())).ok_or_else(|| bad(format!("line {}: a statement has no handle", row.line)))?;
        let kind = text_of(row, "kind").filter(|kind| matches!(*kind, "read" | "write" | "session")).ok_or_else(|| bad(format!("line {}: a statement says its kind: read, write or session", row.line)))?;
        let mut binds: Vec<String> = match row.get("bind") {
            Some(Value::Table(binds)) => binds.entries.iter().map(|bind| format!("{} {}", bind.key, if let Value::Str(rule) = &bind.value { rule.as_str() } else { "?" })).collect(),
            _ => Vec::new(),
        };
        binds.sort();
        list.push(Ask::new(Group::Statement, &[text_of(row, "alias").unwrap_or("main"), kind, text_of(row, "name").unwrap_or(""), &binds.join(", "), handle], None));
    }
    Ok(list)
}

fn text_of<'a>(table: &'a Table, key: &str) -> Option<&'a str> {
    match table.get(key) {
        Some(Value::Str(text)) => Some(text),
        _ => None,
    }
}

#[cfg(test)]
#[path = "asks_test.rs"]
mod tests;
