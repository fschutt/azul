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
//! a page without one may reach any host, and that is an ask of its own (`*`). The rules of single paths add their hosts. The proxy puts
//! these rules on the files it gives and not on what an app answers, so a page with an app asks for any host, whatever its rules say.
//! Links, navigation and WebRTC are nothing that a policy stops, and a script that a policy names by its hash may be asked for anywhere.
//!
//! Every text is made safe to show ([`written`]): a character that hides or turns text is written out. No text is cut, so two texts that
//! differ never give one line, and whoever shows a line can show all of it.

use std::fmt;

use crate::{
    access::Access,
    app::Network,
    error::{Result, SdtError},
    sdtfile::SdtFile,
    pack_checks::{why_suspect, SCAN_BYTES},
    path::secret_name,
    sitemeta::{HeaderRule, Routes, SiteMeta, Source},
    sitemeta_run::{LimitRule, MountSource, Port, Program, Rate, Relay, Run, RunLimits, When},
    sitemeta_web::{Code, CodeProgram, Field, FieldKind, FunctionLimits, Line, Mail, MailTo, Reach, Runs, Scheme, ServerFunction, Target, Web, Who},
    statements::{ENTRY, MAX_BYTES},
    source::ReadAt,
    suite::Suite,
    text::{hex, is_format_mark},
    tomlite::{self, Table, Value},
    zip::Part,
};

/// The first line of the text form.
pub const HEADER: &str = "azlin-asks 1";
/// The most bytes of files with the name of a secret that are read to see whether they hold one, and what a small file counts as: 1,024 files. The
/// others are judged by their name, so a package of somebody else cannot make the look slow.
const LOOK_BYTES: u64 = 16 * 1024 * 1024;
const LOOK_LEAST: u64 = 16 * 1024;
/// The most lines of one page: 20,000 statements and what else it asks for.
pub const MAX_ASKS: usize = 25_000;
/// The most bytes of the text form that are read.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// The most characters of a text that [`short`] leaves as it is.
pub const MAX_WORD_CHARS: usize = 300;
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
    /// What the page opens up: a file that looks like a secret, answers that other sites may read.
    Exposed,
    /// What the page closes: a path that nobody reaches, one for a preview only, a limit of requests. A build that has it no more asks for
    /// something new, so here a line of the approved build that is missing counts.
    Closed,
}

impl Group {
    /// Every group, in the order of the review.
    pub const ALL: [Group; 9] = [Group::Host, Group::App, Group::Secret, Group::Storage, Group::Database, Group::Statement, Group::Outgoing, Group::Exposed, Group::Closed];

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
            Group::Exposed => "exposed",
            Group::Closed => "closed",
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
        Ask { group, words: words.iter().map(|word| written(word)).collect(), amount }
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
    /// `sdt-asks-many` for more than [`MAX_ASKS`], and for a text form over [`MAX_TEXT_BYTES`].
    pub fn from_list(mut list: Vec<Ask>) -> Result<Asks> {
        list.sort();
        list.dedup();
        if list.len() > MAX_ASKS {
            return Err(SdtError::input("sdt-asks-many", format!("the page asks for {} things and at most {MAX_ASKS} are read", list.len())));
        }
        // the group, the amount and the marks between the words are under 64 bytes
        let bytes = list.iter().map(|ask| 64 + ask.words.iter().map(|word| word.len() + 1).sum::<usize>()).fold(0usize, usize::saturating_add);
        if bytes > MAX_TEXT_BYTES {
            return Err(SdtError::input("sdt-asks-many", format!("the page asks for things in {bytes} bytes of text and at most {MAX_TEXT_BYTES} are read")));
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

    /// The asks of this set that `approved` does not cover, and what `approved` closes and this set does not: empty when the build asks for
    /// nothing new.
    #[must_use]
    pub fn new_over<'a>(&'a self, approved: &'a Asks) -> Vec<&'a Ask> {
        self.added_to(approved).into_iter().chain(self.opened_over(approved)).collect()
    }

    /// The asks of this set that `approved` does not cover, without what is closed.
    #[must_use]
    pub fn added_to(&self, approved: &Asks) -> Vec<&Ask> {
        self.list.iter().filter(|ask| ask.group != Group::Closed && !approved.covers(ask)).collect()
    }

    /// What `approved` closes and this set does not close any more.
    #[must_use]
    pub fn opened_over<'a>(&self, approved: &'a Asks) -> Vec<&'a Ask> {
        approved.of_group(Group::Closed).filter(|ask| self.list.binary_search(ask).is_err()).collect()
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

/// `text` as it is safe to show and to compare: a control character, a character that hides or turns text and a white space other than a
/// blank are written out (`\u{202e}`). Two texts that differ stay different.
#[must_use]
pub fn written(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\\' || c.is_control() || is_format_mark(c) || (c.is_whitespace() && c != ' ') {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// The first [`MAX_WORD_CHARS`] characters of `text`, and the hash of the whole when that is not all of it.
#[must_use]
pub fn short(text: &str) -> String {
    let Some((end, _)) = text.char_indices().nth(MAX_WORD_CHARS) else { return text.to_string() };
    let digest = Suite::DEFAULT.digest(&[b"azlin-asks word", text.as_bytes()]);
    format!("{}... #{}", &text[..end], hex(&digest[..16]))
}

/// [`written`] and [`short`]: for a name in a line, where the rest of a long one is not missed.
#[must_use]
pub fn shown(text: &str) -> String {
    short(&written(text))
}

/// What the build in `file` asks for.
///
/// # Errors
///
/// `sdt-asks-statements` for a list of statements that is no such list, `sdt-asks-many` over the cap, and the errors of reading an entry
/// whose bytes are not the ones that were signed.
pub fn of<R: ReadAt + ?Sized>(file: &SdtFile, source: &R) -> Result<Asks> {
    let mut list = of_meta(&file.meta);
    // The packager asks before it takes such a file; whoever made this one may have used another.
    let mut left = LOOK_BYTES;
    for entry in file.index.entries.iter().filter(|entry| entry.part == Part::File) {
        let Some(name) = secret_name(&entry.path) else { continue };
        let cost = entry.unpacked.max(LOOK_LEAST);
        // What a `.env` or a file of `.git/` holds does not change the answer.
        let content = if !name.is_judged_by_content() || entry.unpacked > SCAN_BYTES || cost > left {
            None
        } else {
            left -= cost;
            Some(file.read_verified(source, entry)?)
        };
        if why_suspect(&entry.path, content.as_deref()).is_some() {
            list.push(Ask::new(Group::Exposed, &["secret-file", &entry.path], None));
        }
    }
    if let Some(entry) = file.index.find(ENTRY) {
        if entry.unpacked > MAX_BYTES {
            return Err(SdtError::input("sdt-asks-statements", format!("{ENTRY} is {} bytes and at most {MAX_BYTES} are read", entry.unpacked)));
        }
        let bytes = file.read_verified(source, entry)?;
        let text = String::from_utf8(bytes).map_err(|_| SdtError::input("sdt-asks-statements", format!("{ENTRY} is not text")))?;
        list.extend(statements(&text)?);
    }
    Asks::from_list(list)
}

/// The asks that `sdt.toml` alone says.
#[must_use]
pub fn of_meta(meta: &SiteMeta) -> Vec<Ask> {
    // No field is left out with `..`: a new key of the file does not compile here until somebody has said whether it is an ask.
    let SiteMeta { min_azproxy: _, site, package, access, routes, redirects, rewrites: _, headers, caches: _, limits, optimize: _, types: _, run, health: _, app_cache, relay, deploy: _, client, web, generated: _ } = meta;
    let Routes { index: _, not_found: _, error_403: _, error_500: _, error_503: _, deny, preview_only, statics } = routes;
    let mut list: Vec<Ask> = site.hosts.iter().map(|host| Ask::new(Group::Host, &[host], None)).collect();
    if let Some(run) = run {
        of_run(run, &mut list);
    }
    if let Some(app) = client.as_ref().and_then(|client| client.app.as_ref()) {
        list.push(Ask::new(Group::App, &["browser"], None));
        if app.persist != crate::app::Persist::None {
            list.push(Ask::new(Group::Storage, &["browser", app.persist.word()], Some(app.quota_mb)));
        }
        if let Network::Hosts(hosts) = &app.network {
            list.extend(hosts.iter().map(|host| Ask::new(Group::Outgoing, &["load", host], None)));
        }
    }
    if let Some(relay) = relay {
        // How long a read waits, how long an answer is kept and how many handles a visitor may name open nothing.
        let Relay { alias, mode, row_cap, secret_name, max_running, max_read_queue: _, max_write_queue: _, cache_ttl_s: _, cache_max_mb, stmts_per_10s, conns_per_token, handles_cap: _, session_life_s, allow_write } = relay;
        list.push(Ask::new(Group::Database, &[alias, mode.word()], None));
        if *allow_write {
            list.push(Ask::new(Group::Database, &[alias, "write"], None));
        }
        for (word, amount) in [("rows", row_cap), ("statements", stmts_per_10s), ("running", max_running), ("connections", conns_per_token), ("session", session_life_s), ("cache", cache_max_mb)] {
            list.push(Ask::new(Group::Database, &[alias, word], Some(*amount)));
        }
        list.push(Ask::new(Group::Secret, &[secret_name], None));
    }
    of_web(web, &mut list);
    of_policy(if run.is_some() { &[] } else { headers }, &mut list);
    if let Some(cache) = app_cache {
        list.push(Ask::new(Group::App, &["cache-mb"], Some(cache.max_mb)));
    }
    for route in statics {
        match &route.from {
            Source::Mount(name) => list.push(Ask::new(Group::Exposed, &["stored-files", name, &route.prefix], None)),
            // The files of the package itself, as a site of files only gives them.
            Source::Tree | Source::Folder(_) => {}
        }
    }
    for redirect in redirects {
        if let Some(host) = other_host(&redirect.to) {
            list.push(Ask::new(Group::Outgoing, &["redirect", host], None));
        }
    }
    for path in &package.allow {
        list.push(Ask::new(Group::Exposed, &["secret-file", path], None));
    }
    for (name, value) in headers.iter().flat_map(|rule| &rule.set) {
        if name.eq_ignore_ascii_case("Access-Control-Allow-Origin") {
            list.push(Ask::new(Group::Exposed, &["read-by", value.trim()], None));
        }
    }
    if let Some(Access { mode, require }) = access {
        list.extend(require.iter().map(|path| Ask::new(Group::Closed, &["sign-in", path, mode.word()], None)));
    }
    list.extend(deny.iter().map(|path| Ask::new(Group::Closed, &["deny", path], None)));
    list.extend(preview_only.iter().map(|path| Ask::new(Group::Closed, &["preview-only", path], None)));
    for LimitRule { pattern, method, per_address, per_site, app_only } in limits {
        let rate = |rate: &Option<Rate>| rate.as_ref().map_or_else(|| "-".to_string(), every);
        list.push(Ask::new(Group::Closed, &["limit", pattern, method.as_deref().unwrap_or(ANY), &rate(per_address), &rate(per_site), if *app_only { "app" } else { "all" }], None));
    }
    list
}

/// A word as a shell reads it back: as it is when it holds plain characters only, else in single quotes.
fn quoted(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:@=%+".contains(c)) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// The words of a command as one line. Two commands never give one line: `a "b c"` is not `"a b" c`.
fn joined(words: &[String]) -> String {
    words.iter().map(|word| quoted(word)).collect::<Vec<_>>().join(" ")
}

/// What `[run]` asks for.
fn of_run(run: &Run, list: &mut Vec<Ask>) {
    let Run { program, command, port, workdir: _, overlap: _, ask_ahead: _, cookies: _, processes: _, server: _, reach, secrets, env, limits, mounts, jobs, setup } = run;
    let RunLimits { memory_mb, site_memory_mb: _, request_seconds, body_mb, concurrency, queue: _, queue_seconds: _, start_seconds: _, drain_seconds: _ } = limits;
    match program {
        Program::Package { tool, version, sha256 } => list.push(Ask::new(Group::App, &["program", tool, version, sha256], None)),
        Program::Module(path) => list.push(Ask::new(Group::App, &["module", path], None)),
    }
    list.push(Ask::new(Group::App, &["command", &joined(command)], None));
    list.push(Ask::new(Group::App, &["memory-mb"], Some(*memory_mb)));
    list.push(Ask::new(Group::App, &["concurrency"], Some(*concurrency)));
    list.push(Ask::new(Group::App, &["body-mb"], Some(*body_mb)));
    list.push(Ask::new(Group::App, &["request-seconds"], Some(*request_seconds)));
    if let Port::Fixed(port) = port {
        list.push(Ask::new(Group::App, &["port", &port.to_string()], None));
    }
    for job in jobs {
        let when = match job.when {
            When::Every(seconds) => format!("every {seconds} s"),
            When::AfterStart => "after start".to_string(),
            When::BeforeSwitch => "before switch".to_string(),
        };
        list.push(Ask::new(Group::App, &["job", &job.name, &when, &joined(&job.command)], Some(job.timeout_seconds)));
    }
    for host in reach {
        list.push(Ask::new(Group::Outgoing, &["app", host], None));
    }
    if let Some(setup) = setup {
        list.push(Ask::new(Group::App, &["job", "setup", "before the first visitor", &joined(&setup.command)], Some(setup.timeout_seconds)));
    }
    for name in secrets {
        list.push(Ask::new(Group::Secret, &[name], None));
    }
    for (_, value) in env {
        for part in value.split("${secret:").skip(1) {
            if let Some((name, _)) = part.split_once('}') {
                list.push(Ask::new(Group::Secret, &[name], None));
            }
        }
    }
    for mount in mounts {
        if let MountSource::Persist { name, quota_mb, .. } = &mount.source {
            list.push(Ask::new(Group::Storage, &["server", name, &mount.guest], Some(*quota_mb)));
        }
    }
}

/// The uses of a host, each with the directives that decide it: the first one that a policy has is the one a browser obeys.
static USES: [(&str, &[&str]); 18] = [
    ("load", &["connect-src", "default-src"]),
    ("load", &["img-src", "default-src"]),
    ("load", &["media-src", "default-src"]),
    ("load", &["font-src", "default-src"]),
    ("load", &["manifest-src", "default-src"]),
    ("load", &["object-src", "default-src"]),
    ("load", &["prefetch-src", "default-src"]),
    ("load", &["style-src", "default-src"]),
    ("load", &["style-src-elem", "style-src", "default-src"]),
    ("load", &["style-src-attr", "style-src", "default-src"]),
    ("load", &["child-src", "default-src"]),
    ("load", &["frame-src", "child-src", "default-src"]),
    ("load", &["fenced-frame-src", "frame-src", "child-src", "default-src"]),
    ("script", &["script-src", "default-src"]),
    ("script", &["script-src-elem", "script-src", "default-src"]),
    ("script", &["script-src-attr", "script-src", "default-src"]),
    ("script", &["worker-src", "child-src", "script-src", "default-src"]),
    ("form", &["form-action"]),
];

/// The other directives that this program knows: none of them lets a host in.
static OTHERS: [&str; 13] = [
    "base-uri",
    "sandbox",
    "frame-ancestors",
    "report-uri",
    "report-to",
    "upgrade-insecure-requests",
    "block-all-mixed-content",
    "require-trusted-types-for",
    "trusted-types",
    "require-sri-for",
    "plugin-types",
    "referrer",
    "webrtc",
];

/// The hosts a browser may reach, from the header rules: the `Content-Security-Policy`, the hosts that a policy reports to (also one that
/// only reports), and the hosts of a `Link`.
fn of_policy(rules: &[HeaderRule], list: &mut Vec<Ask>) {
    let mut everywhere = false;
    let outgoing = |usage: &str, host: &str| Ask::new(Group::Outgoing, &[usage, host], None);
    for rule in rules {
        for (name, value) in &rule.set {
            let enforced = name.eq_ignore_ascii_case("Content-Security-Policy");
            if enforced || name.eq_ignore_ascii_case("Content-Security-Policy-Report-Only") {
                let policies: Vec<Policy<'_>> = value.split(',').map(Policy::parse).collect();
                list.extend(policies.iter().flat_map(Policy::reports).map(|host| outgoing("load", &host)));
                if enforced {
                    everywhere |= rule.pattern == "/*";
                    for (usage, chain) in USES {
                        list.extend(allowed(&policies, chain).iter().map(|host| outgoing(usage, host)));
                    }
                }
            } else if name.eq_ignore_ascii_case("Link") {
                let targets = value.split('<').skip(1).filter_map(|part| part.split('>').next());
                list.extend(targets.filter_map(host_of_address).map(|host| outgoing("load", &host)));
            }
        }
    }
    if !everywhere {
        list.extend(["load", "script", "form"].map(|usage| outgoing(usage, ANY)));
    }
    // Any host of a use says it all: the single hosts beside it are left out.
    for usage in ["load", "script", "form"] {
        if list.iter().any(|ask| ask.group == Group::Outgoing && ask.word(0) == usage && ask.word(1) == ANY) {
            list.retain(|ask| ask.group != Group::Outgoing || ask.word(0) != usage || ask.word(1) == ANY);
        }
    }
}

/// One policy: its directives, each once (a browser takes the first of two).
struct Policy<'a> {
    directives: Vec<(String, Vec<&'a str>)>,
}

impl<'a> Policy<'a> {
    fn parse(text: &'a str) -> Policy<'a> {
        let mut directives: Vec<(String, Vec<&'a str>)> = Vec::new();
        for part in text.split(';') {
            let mut words = part.split_ascii_whitespace();
            let Some(name) = words.next().map(str::to_ascii_lowercase) else { continue };
            if !directives.iter().any(|(have, _)| *have == name) {
                directives.push((name, words.collect()));
            }
        }
        Policy { directives }
    }

    fn get(&self, name: &str) -> Option<&[&'a str]> {
        self.directives.iter().find(|(have, _)| have == name).map(|(_, words)| words.as_slice())
    }

    /// The hosts that the first directive of `chain` names; any host when the policy has none of them. A directive that this program does
    /// not know may stand before the ones it knows, so with it a policy limits nothing here.
    fn hosts(&self, chain: &[&str]) -> Vec<String> {
        let any = || vec![ANY.to_string()];
        if chain != ["form-action"] && self.directives.iter().any(|(name, _)| !OTHERS.contains(&name.as_str()) && !USES.iter().any(|(_, known)| known.contains(&name.as_str()))) {
            return any();
        }
        let Some(sources) = chain.iter().find_map(|name| self.get(name)) else { return any() };
        let mut hosts: Vec<String> = sources.iter().filter_map(|source| host_of_source(source)).collect();
        hosts.sort();
        hosts.dedup();
        hosts
    }

    /// The hosts that a browser tells of a breach of the policy: with the address of the page and of what was blocked.
    fn reports(&self) -> Vec<String> {
        self.get("report-uri").unwrap_or_default().iter().filter_map(|address| host_of_address(address)).collect()
    }
}

/// The hosts that all of `policies` together let in for a use: a browser obeys every one of them, so the first one that limits the use is
/// the answer.
fn allowed(policies: &[Policy<'_>], chain: &[&str]) -> Vec<String> {
    policies.iter().map(|policy| policy.hosts(chain)).find(|hosts| !hosts.iter().any(|host| host == ANY)).unwrap_or_else(|| vec![ANY.to_string()])
}

/// The host of one source of a policy: nothing for the page itself and for what stands in the page; any host for `*`, a bare scheme, a
/// nonce (a script with it runs from every address, and here it is the same in every answer), `'strict-dynamic'` (such a script loads
/// more) and a keyword that this program does not know. A hash lets one script in by its content, wherever it comes from.
fn host_of_source(source: &str) -> Option<String> {
    let source = source.to_ascii_lowercase();
    if source.starts_with('\'') {
        let hash = ["'sha256-", "'sha384-", "'sha512-"].iter().any(|kind| source.starts_with(kind));
        let harmless = matches!(source.as_str(), "'self'" | "'none'" | "'unsafe-inline'" | "'unsafe-eval'" | "'wasm-unsafe-eval'" | "'unsafe-hashes'" | "'report-sample'" | "'inline-speculation-rules'");
        return (!hash && !harmless).then(|| ANY.to_string());
    }
    if matches!(source.as_str(), "data:" | "blob:" | "filesystem:" | "mediastream:") {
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

/// The host of an address in a header: nothing for a path of the page itself, any host for a form that this program does not read as a
/// browser does (`https:host`, a backslash).
fn host_of_address(address: &str) -> Option<String> {
    let address = address.trim();
    let own = match address.strip_prefix('/') {
        Some(rest) => !rest.starts_with(['/', '\\']),
        None => !address.starts_with('\\') && !address.contains(':'),
    };
    (!own).then(|| other_host(address).filter(|host| !host.contains('\\')).map_or_else(|| ANY.to_string(), str::to_ascii_lowercase))
}

/// `10 per 60 s`
fn every(rate: &Rate) -> String {
    format!("{} per {} s", rate.count, rate.per_seconds)
}

/// The visitors who may use something, as the file names them.
fn who_text(who: &[Who]) -> String {
    let words: Vec<String> = who
        .iter()
        .map(|one| match one {
            Who::Anyone => "anon".to_string(),
            Who::User => "user".to_string(),
            Who::Group(name) => format!("group:{}", quoted(name)),
        })
        .collect();
    words.join(", ")
}

/// Fields with their types, as the file writes them.
fn fields_text(fields: &[Field]) -> String {
    let list = |words: &[String]| words.iter().map(|word| quoted(word)).collect::<Vec<_>>().join(",");
    let one = |field: &Field| {
        let kind = match &field.kind {
            FieldKind::Int => "int".to_string(),
            FieldKind::Float => "float".to_string(),
            FieldKind::Bool => "bool".to_string(),
            FieldKind::Str(most) => format!("str({most})"),
            FieldKind::Enum(words) => format!("enum({})", list(words)),
            FieldKind::Url(addresses) => format!("url({})", list(addresses)),
        };
        format!("{} {kind}{}", quoted(&field.name), if field.optional { "?" } else { "" })
    };
    fields.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// What `[site.web]` opens: the functions that run on the server, the hosts that they reach, and what a page may send through the server.
/// Everything that decides who gets what is in the words, so a change of it asks again. What is rendered when, the title, the icon and the
/// languages open nothing.
fn of_web(web: &Web, list: &mut Vec<Ask>) {
    let Web { app: _, php, title: _, icon: _, languages: _, databases: _, idle_controls: _, prerender: _, prerender_max: _, pages, functions, line } = web;
    let Line { tcp, udp, mail } = line;
    if php.as_ref().is_some_and(|php| php.runs == Runs::Browser) || pages.iter().any(|page| page.runs == Some(Runs::Browser)) {
        list.push(Ask::new(Group::App, &["php-in-browser"], None));
        // Each variable of the program that every visitor can read.
        list.extend(php.iter().flat_map(|php| &php.env).map(|name| Ask::new(Group::App, &["php-in-browser", name], None)));
    }
    for function in functions {
        // Whoever left `proposed` in still has the function on the list: a proxy runs what is there.
        let ServerFunction { name, code, who, input, bind, output, reach, limits, hook, proposed: _, env: _ } = function;
        // The site brings this program itself, and each of its functions holds secrets of its own: another function that gets one asks again.
        match code.program() {
            CodeProgram::Php => {}
            CodeProgram::Module(file) => {
                list.push(Ask::new(Group::App, &["own-program", file, name], None));
                list.extend(function.secrets().iter().map(|secret| Ask::new(Group::Secret, &[secret, "function", name], None)));
                // A variable such as `DB_HOST` opens the way to the database of the site, and that is more than a value.
                if function.uses_database() {
                    list.push(Ask::new(Group::Database, &["site", "function", name], None));
                }
            }
        }
        let code = match code {
            Code::Method { class, method } => format!("{class}::{method}"),
            Code::Function(name) => name.clone(),
            Code::Module { file, function } => format!("{file}::{function}"),
        };
        let bound: Vec<String> = bind.iter().map(|(field, claim)| format!("{} {}", quoted(field), quoted(claim))).collect();
        let FunctionLimits { rate, time_ms, memory_bytes, input_bytes, output_bytes } = limits;
        let most = format!("{}, {time_ms} ms, {memory_bytes} bytes of memory, {input_bytes} bytes in, {output_bytes} bytes out", every(rate));
        // A webhook is open to every server, and gets the raw body and these headers: a function that becomes one asks again.
        let who = hook.as_ref().map_or_else(|| who_text(who), |headers| format!("{}, webhook ({})", who_text(who), headers.join(" ")));
        list.push(Ask::new(Group::App, &["function", name, &code, &who, &fields_text(input), &bound.join(", "), &fields_text(output), &most], None));
        for Reach { scheme, host, port } in reach {
            let scheme = match scheme {
                Scheme::Https => "https",
                Scheme::Tcp => "tcp",
            };
            list.push(Ask::new(Group::Outgoing, &["server", &format!("{scheme}://{host}:{port}"), name], None));
        }
    }
    for (word, targets) in [("tcp", tcp), ("udp", udp)] {
        list.extend(targets.iter().map(|Target { name, host, port, who }| Ask::new(Group::Outgoing, &[word, &format!("{host}:{port}"), &who_text(who), name], None)));
    }
    if let Some(Mail { to, per_visitor, per_site }) = mail {
        let to: Vec<String> = to
            .iter()
            .map(|to| match to {
                MailTo::Visitor => "self".to_string(),
                MailTo::Address(address) => quoted(address),
            })
            .collect();
        list.push(Ask::new(Group::Outgoing, &["mail", &to.join(", "), &every(per_visitor), &every(per_site)], None));
    }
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
    // The dialect says how the texts are read, so another one is another reading of the same text.
    let mut list = vec![Ask::new(Group::Database, &[text_of(&root, "dialect").unwrap_or("mysql"), "dialect"], None)];
    for row in rows {
        let Value::Table(row) = row else { return Err(bad("a statement is no table".to_string())) };
        let handle = text_of(row, "handle").filter(|handle| !handle.is_empty() && handle.bytes().all(|b| b.is_ascii_alphanumeric())).ok_or_else(|| bad(format!("line {}: a statement has no handle", row.line)))?;
        let kind = text_of(row, "kind").filter(|kind| matches!(*kind, "read" | "write" | "session")).ok_or_else(|| bad(format!("line {}: a statement says its kind: read, write or session", row.line)))?;
        let mut binds: Vec<String> = match row.get("bind") {
            None => Vec::new(),
            Some(Value::Table(binds)) => binds
                .entries
                .iter()
                .map(|bind| match &bind.value {
                    Value::Str(rule) => Ok(format!("{} {}", quoted(&bind.key), quoted(rule))),
                    _ => Err(bad(format!("line {}: a bind is a text", bind.line))),
                })
                .collect::<Result<_>>()?,
            Some(_) => return Err(bad(format!("line {}: bind is no table", row.line))),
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
