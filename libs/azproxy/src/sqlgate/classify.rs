//! The classifier of a site's relay (DESIGN 10.1): allow or deny for an SQL text, a route or a function, in quick or manual mode.
//!
//! Deterministic, in this order:
//! 1. hard deny rules that nothing overrides (SQL only): a refusal of the normalizer (more than one statement, an executable comment,
//!    a variable, ...), DROP, GRANT, REVOKE, ALTER, CREATE USER, INTO OUTFILE/DUMPFILE, LOAD_FILE, LOAD DATA, the schemas
//!    `information_schema`, `performance_schema` and `mysql`, SLEEP and BENCHMARK, and everything that reads or leaves a state of the
//!    connection (LAST_INSERT_ID, CREATE TEMPORARY, USE, transactions): the next statement on it is of another visitor;
//! 2. the admin's own verdicts (a "mark as wrong" is one);
//! 3. the priors of the code scan: a subject found in the site's source is known-good;
//! 4. counts of features, integer only: naive Bayes in fixed point (log2 with 16 fraction bits). Unsure (a score of 0) is deny.
//!
//! The same input and the same training give the same decision: there is no model and no randomness, and the order of a map never
//! changes a sum. In manual mode, every decision of steps 3 and 4 is a proposal for the admin; hard denies and the admin's verdicts
//! stay decisions. For a function, allow means "may run in the visitor's PHP-wasm" and deny means "runs on the server".
//!
//! Caps (DESIGN 10.1): the stored counts and the log lines of a site, oldest out first.

use super::allowlist::statement_id;
use super::normalize::{normalize, Dialect, Limits as TextLimits};
use super::tokens::{tokens, Token};
use std::collections::{HashMap, HashSet, VecDeque};

/// Quick: the classifier decides. Manual: it proposes, the admin decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Quick,
    Manual,
}

/// Manual for a site with a login or payment form, quick otherwise (DESIGN 10.1).
#[must_use]
pub fn default_mode(login_or_payment: bool) -> Mode {
    if login_or_payment {
        Mode::Manual
    } else {
        Mode::Quick
    }
}

/// Whether a page source holds a login or payment form: a password field, a card number field, or the script of a payment provider.
#[must_use]
pub fn has_login_or_payment(source: &[u8]) -> bool {
    static SIGNS: [&[u8]; 9] = [
        b"type=\"password\"",
        b"type='password'",
        b"type=password",
        b"autocomplete=\"cc-number\"",
        b"js.stripe.com",
        b"paypal.com/sdk",
        b"braintreegateway.com",
        b"js.mollie.com",
        b"checkout.razorpay.com",
    ];
    let lower = source.to_ascii_lowercase();
    SIGNS.iter().any(|sign| lower.windows(sign.len()).any(|window| window == *sign))
}

/// What is classified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject<'a> {
    /// One SQL text, as the site sends it.
    Sql(&'a str),
    /// A request: the method and the path without the query.
    Route { method: &'a str, path: &'a str },
    /// A PHP function by name.
    Function(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Verdict {
    Allow,
    Deny,
}

impl Verdict {
    fn index(self) -> usize {
        match self {
            Verdict::Allow => 0,
            Verdict::Deny => 1,
        }
    }

    fn other(self) -> Verdict {
        match self {
            Verdict::Allow => Verdict::Deny,
            Verdict::Deny => Verdict::Allow,
        }
    }
}

/// Which step decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A hard deny rule, by its reason code.
    Hard(&'static str),
    Admin,
    Scan,
    Counts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub verdict: Verdict,
    pub source: Source,
    /// The score of the counts in log2 units with 16 fraction bits: above 0 leans to allow. 0 for the other sources.
    pub score: i64,
    /// One short reason for the log.
    pub reason: String,
}

/// A decision, or a proposal in manual mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Decided(Decision),
    Proposed(Decision),
}

impl Outcome {
    #[must_use]
    pub fn decision(&self) -> &Decision {
        match self {
            Outcome::Decided(decision) | Outcome::Proposed(decision) => decision,
        }
    }

    /// What the relay does now: a proposal is denied until the admin allows it.
    #[must_use]
    pub fn allowed(&self) -> bool {
        matches!(self, Outcome::Decided(Decision { verdict: Verdict::Allow, .. }))
    }
}

/// The caps of one site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Stored feature counts.
    pub max_counts: usize,
    /// Log lines.
    pub max_log: usize,
    /// Admin verdicts and scan priors, each.
    pub max_verdicts: usize,
    /// Features of one subject.
    pub max_features: usize,
}

impl Limits {
    pub const DEFAULT: Limits = Limits { max_counts: 50_000, max_log: 100_000, max_verdicts: 50_000, max_features: 256 };
    pub const HARD: Limits = Limits { max_counts: 1_000_000, max_log: 1_000_000, max_verdicts: 1_000_000, max_features: 4096 };

    /// Each value at least 1 and at most its hard cap.
    #[must_use]
    pub fn capped(self) -> Limits {
        Limits {
            max_counts: self.max_counts.clamp(1, Limits::HARD.max_counts),
            max_log: self.max_log.clamp(1, Limits::HARD.max_log),
            max_verdicts: self.max_verdicts.clamp(1, Limits::HARD.max_verdicts),
            max_features: self.max_features.clamp(1, Limits::HARD.max_features),
        }
    }
}

impl Default for Limits {
    fn default() -> Limits {
        Limits::DEFAULT
    }
}

/// One line of the decision log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub seq: u64,
    /// The key of the subject: `sql TEMPLATE`, `route METHOD PATH` or `fn NAME`.
    pub key: String,
    pub decision: Decision,
    pub proposed: bool,
    /// Marked as wrong by the admin.
    pub wrong: bool,
}

/// The classifier of one site. The caller keeps one per site; nothing here is global.
#[derive(Debug)]
pub struct Classifier {
    mode: Mode,
    limits: Limits,
    dialect: Dialect,
    known: HashSet<String>,
    known_order: VecDeque<String>,
    verdicts: HashMap<String, Verdict>,
    verdict_order: VecDeque<String>,
    counts: HashMap<String, [u32; 2]>,
    count_order: VecDeque<String>,
    /// The number of trained subjects of each class. A subject counts each of its features once, so a feature count is a number
    /// of subjects too.
    docs: [u64; 2],
    log: VecDeque<LogLine>,
    next_seq: u64,
    /// Decisions of the scan and the counts, and how many of them the admin marked as wrong.
    pub auto: u64,
    pub wrong: u64,
}

/// The key of a subject; `Err` with the reason code when an SQL text is refused by the normalizer.
fn key_of(subject: Subject<'_>, dialect: Dialect) -> Result<String, (&'static str, String)> {
    match subject {
        Subject::Sql(text) => normalize(text, dialect, TextLimits::default()).map(|normalized| format!("sql {}", normalized.template)).map_err(|refusal| (refusal.code(), refusal.to_string())),
        Subject::Route { method, path } => Ok(format!("route {} {}", method.to_ascii_uppercase(), path)),
        Subject::Function(name) => Ok(format!("fn {name}")),
    }
}

/// The words of a template: backticks and double quotes dropped, split at every byte outside letters, digits, `_`, `.` and `$`,
/// upper case.
fn words(template: &str) -> Vec<String> {
    template
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$' || c == '`' || c == '"'))
        .map(|word| word.replace(['`', '"'], "").to_ascii_uppercase())
        .filter(|word| !word.is_empty())
        .collect()
}

/// The hard deny rule a template breaks, as (code, reason). The rules read tokens, so spaces, quotes and letter case around a name change
/// nothing.
#[must_use]
pub fn hard_rule(template: &str) -> Option<(&'static str, &'static str)> {
    // Statements that no visitor's browser runs, by their first word: they change the server, or what the next visitor of the same
    // connection finds.
    static FIRST: [(&str, &str); 38] = [
        ("TRUNCATE", "TRUNCATE"),
        ("RENAME", "RENAME"),
        ("SHUTDOWN", "SHUTDOWN"),
        ("RESTART", "RESTART"),
        ("KILL", "KILL"),
        ("INSTALL", "INSTALL"),
        ("UNINSTALL", "UNINSTALL"),
        ("LOAD", "LOAD"),
        ("IMPORT", "IMPORT"),
        ("CLONE", "CLONE"),
        ("CALL", "CALL"),
        ("DO", "DO"),
        ("HANDLER", "HANDLER"),
        ("FLUSH", "FLUSH"),
        ("RESET", "RESET"),
        ("PURGE", "PURGE"),
        ("CHANGE", "CHANGE"),
        ("STOP", "STOP"),
        ("BINLOG", "BINLOG"),
        ("PREPARE", "PREPARE"),
        ("EXECUTE", "EXECUTE"),
        ("DEALLOCATE", "DEALLOCATE"),
        ("GET", "GET DIAGNOSTICS"),
        ("BEGIN", "a transaction"),
        ("START", "a transaction"),
        ("COMMIT", "a transaction"),
        ("END", "a transaction"),
        ("ROLLBACK", "a transaction"),
        ("SAVEPOINT", "a transaction"),
        ("RELEASE", "a transaction"),
        ("XA", "a transaction"),
        ("LOCK", "LOCK"),
        ("UNLOCK", "UNLOCK"),
        ("USE", "USE"),
        ("PRAGMA", "PRAGMA"),
        ("ATTACH", "ATTACH"),
        ("DETACH", "DETACH"),
        ("VACUUM", "VACUUM"),
    ];
    // Keywords that are refused wherever they stand. Every database reserves them, so a name of the site is never one without quotes.
    static ANYWHERE: [(&str, &str); 4] = [("DROP", "DROP"), ("GRANT", "GRANT"), ("REVOKE", "REVOKE"), ("ALTER", "ALTER")];
    // Functions: a name with a parenthesis after it, in quotes or not. The second half answers with what another visitor left on the
    // connection.
    static CALLED: [(&str, &str); 23] = [
        ("LOAD_FILE", "LOAD_FILE"),
        ("LOAD_EXTENSION", "LOAD_EXTENSION"),
        ("SYS_EXEC", "SYS_EXEC"),
        ("SYS_EVAL", "SYS_EVAL"),
        ("SLEEP", "SLEEP"),
        ("BENCHMARK", "BENCHMARK"),
        ("GET_LOCK", "GET_LOCK"),
        ("RELEASE_LOCK", "RELEASE_LOCK"),
        ("RELEASE_ALL_LOCKS", "RELEASE_ALL_LOCKS"),
        ("IS_FREE_LOCK", "IS_FREE_LOCK"),
        ("IS_USED_LOCK", "IS_USED_LOCK"),
        ("MASTER_POS_WAIT", "MASTER_POS_WAIT"),
        ("SOURCE_POS_WAIT", "SOURCE_POS_WAIT"),
        ("MASTER_GTID_WAIT", "MASTER_GTID_WAIT"),
        ("WAIT_FOR_EXECUTED_GTID_SET", "WAIT_FOR_EXECUTED_GTID_SET"),
        ("LAST_INSERT_ID", "LAST_INSERT_ID (the answer of an insert says last_insert_id)"),
        ("LAST_INSERT_ROWID", "LAST_INSERT_ROWID (the answer of an insert says last_insert_id)"),
        ("FOUND_ROWS", "FOUND_ROWS"),
        ("ROW_COUNT", "ROW_COUNT (the answer of a write says affected)"),
        ("CHANGES", "CHANGES (the answer of a write says affected)"),
        ("TOTAL_CHANGES", "TOTAL_CHANGES"),
        ("LASTVAL", "LASTVAL"),
        ("CONNECTION_ID", "CONNECTION_ID"),
    ];
    static PAIRS: [(&str, &str, &str); 4] = [("INTO", "OUTFILE", "INTO OUTFILE"), ("INTO", "DUMPFILE", "INTO DUMPFILE"), ("PREVIOUS", "VALUE", "PREVIOUS VALUE"), ("FOR", "CONNECTION", "FOR CONNECTION")];
    static MADE: [(&str, &str); 10] = [
        ("TEMPORARY", "CREATE TEMPORARY"),
        ("TEMP", "CREATE TEMP"),
        ("USER", "CREATE USER"),
        ("ROLE", "CREATE ROLE"),
        ("FUNCTION", "CREATE FUNCTION"),
        ("PROCEDURE", "CREATE PROCEDURE"),
        ("TRIGGER", "CREATE TRIGGER"),
        ("EVENT", "CREATE EVENT"),
        ("SERVER", "CREATE SERVER"),
        ("PACKAGE", "CREATE PACKAGE"),
    ];
    static SCHEMAS: [&str; 4] = ["INFORMATION_SCHEMA", "PERFORMANCE_SCHEMA", "MYSQL", "SYS"];
    static CATALOGUES: [&str; 4] = ["SQLITE_MASTER", "SQLITE_SCHEMA", "SQLITE_TEMP_MASTER", "SQLITE_TEMP_SCHEMA"];
    let tokens = tokens(template);
    let word = |at: usize| tokens.get(at).and_then(Token::word);
    let named = |list: &'static [(&'static str, &'static str)], text: &str| list.iter().find(|(banned, _)| text == *banned).map(|(_, reason)| ("AZ_DENIED_HARD", *reason));
    if let Some(broken) = word(0).and_then(|first| named(&FIRST, first)) {
        return Some(broken);
    }
    if word(0) == Some("SHOW") && !shows_the_schema(&tokens) {
        return Some(("AZ_DENIED_HARD", "SHOW of the server or of the connection"));
    }
    for (at, token) in tokens.iter().enumerate() {
        let Token::Word { text, quoted } = token else { continue };
        let next = tokens.get(at + 1);
        let after_dot = at > 0 && tokens[at - 1] == Token::Dot;
        if !after_dot && SCHEMAS.contains(&text.as_str()) && (next == Some(&Token::Dot) || text == "INFORMATION_SCHEMA" || text == "PERFORMANCE_SCHEMA") || CATALOGUES.contains(&text.as_str()) {
            return Some(("AZ_DENIED_SCHEMA", "a system schema"));
        }
        if let Some(broken) = named(&CALLED, text).filter(|_| next == Some(&Token::Open)) {
            return Some(broken);
        }
        if *quoted || after_dot {
            continue;
        }
        if let Some(broken) = named(&ANYWHERE, text) {
            return Some(broken);
        }
        if let Some((_, _, reason)) = PAIRS.iter().find(|(first, second, _)| text == first && word(at + 1) == Some(*second)) {
            return Some(("AZ_DENIED_HARD", reason));
        }
    }
    if word(0) == Some("CREATE") {
        // `CREATE OR REPLACE DEFINER = x AGGREGATE FUNCTION ...`: what is made is the first of these words.
        for text in (1..tokens.len()).filter_map(word) {
            if ["TABLE", "VIEW", "INDEX", "DATABASE", "SCHEMA", "SEQUENCE"].contains(&text) {
                break;
            }
            if let Some(broken) = named(&MADE, text) {
                return Some(broken);
            }
        }
    }
    None
}

/// Whether a `SHOW` tells about the tables of the site. Every other one tells what the server or another visitor does: `SHOW WARNINGS`
/// gives the values of the statement before, `SHOW PROCESSLIST` the ones that run.
fn shows_the_schema(tokens: &[Token]) -> bool {
    let mut words = tokens.iter().skip(1).filter_map(Token::word).filter(|word| !["FULL", "EXTENDED"].contains(word));
    let (kind, next) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let own = matches!((kind, next), ("TABLES" | "COLUMNS" | "FIELDS" | "INDEX" | "INDEXES" | "KEYS", _) | ("CREATE", "TABLE" | "VIEW") | ("TABLE", "STATUS"));
    own && !tokens.iter().any(|token| matches!(token, Token::Word { text, .. } if ["MYSQL", "SYS", "INFORMATION_SCHEMA", "PERFORMANCE_SCHEMA"].contains(&text.as_str())))
}

/// The features of a key: the words and the pairs of next words of a template, the parts of a route or a name, and the key itself.
fn features(key: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |feature: String, out: &mut Vec<String>| {
        if out.len() < max && !out.contains(&feature) {
            out.push(feature);
        }
    };
    if let Some(template) = key.strip_prefix("sql ") {
        push(format!("t:{}", statement_id(template)), &mut out);
        let words = words(template);
        for word in &words {
            push(format!("w:{word}"), &mut out);
        }
        for pair in words.windows(2) {
            push(format!("b:{} {}", pair[0], pair[1]), &mut out);
        }
    } else if let Some(route) = key.strip_prefix("route ") {
        push(format!("r:{route}"), &mut out);
        let (method, path) = route.split_once(' ').unwrap_or((route, ""));
        push(format!("m:{method}"), &mut out);
        for part in path.split('/').filter(|part| !part.is_empty()) {
            let shape: String = part.chars().map(|c| if c.is_ascii_digit() { '#' } else { c.to_ascii_lowercase() }).collect();
            push(format!("p:{shape}"), &mut out);
            if let Some((_, ext)) = part.rsplit_once('.') {
                push(format!("e:{}", ext.to_ascii_lowercase()), &mut out);
            }
        }
    } else if let Some(name) = key.strip_prefix("fn ") {
        push(format!("f:{}", name.to_ascii_lowercase()), &mut out);
        let mut part = String::new();
        let mut parts: Vec<String> = Vec::new();
        for c in name.chars() {
            if c == '_' || c == '\\' || (c.is_ascii_uppercase() && !part.is_empty()) {
                if !part.is_empty() {
                    parts.push(std::mem::take(&mut part));
                }
                if c == '_' || c == '\\' {
                    continue;
                }
            }
            part.push(c.to_ascii_lowercase());
        }
        if !part.is_empty() {
            parts.push(part);
        }
        for part in parts {
            push(format!("n:{part}"), &mut out);
        }
    }
    out
}

/// log2(x) with 16 fraction bits, for x ≥ 1 (0 for x = 0): integer only, the same on every machine.
#[must_use]
pub fn log2_fixed(x: u64) -> i64 {
    if x == 0 {
        return 0;
    }
    let int = 63 - i64::from(x.leading_zeros());
    // x / 2^int in [1, 2), with 32 fraction bits; each squaring gives one bit of the fraction.
    let mut y: u128 = (u128::from(x) << 32) >> int;
    let mut frac: i64 = 0;
    for bit in (0..16).rev() {
        y = (y * y) >> 32;
        if y >= 2u128 << 32 {
            y >>= 1;
            frac |= 1 << bit;
        }
    }
    (int << 16) | frac
}

impl Classifier {
    #[must_use]
    pub fn new(mode: Mode, limits: Limits) -> Classifier {
        Classifier {
            mode,
            limits: limits.capped(),
            dialect: Dialect::default(),
            known: HashSet::new(),
            known_order: VecDeque::new(),
            verdicts: HashMap::new(),
            verdict_order: VecDeque::new(),
            counts: HashMap::new(),
            count_order: VecDeque::new(),
            docs: [0; 2],
            log: VecDeque::new(),
            next_seq: 1,
            auto: 0,
            wrong: 0,
        }
    }

    /// The dialect of the site's SQL (the alias of DESIGN 4.4).
    pub fn set_dialect(&mut self, dialect: Dialect) {
        self.dialect = dialect;
    }

    /// Switches the mode; the counts, verdicts and log stay.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// A subject found by the code scan: known-good. `false` for a text the normalizer refuses or one that breaks a hard rule.
    pub fn add_known(&mut self, subject: Subject<'_>) -> bool {
        let Ok(key) = key_of(subject, self.dialect) else { return false };
        if key.strip_prefix("sql ").is_some_and(|template| hard_rule(template).is_some()) {
            return false;
        }
        if self.known.insert(key.clone()) {
            self.known_order.push_back(key);
            while self.known_order.len() > self.limits.max_verdicts {
                if let Some(old) = self.known_order.pop_front() {
                    self.known.remove(&old);
                }
            }
        }
        true
    }

    /// Classifies one subject and logs the decision.
    pub fn decide(&mut self, subject: Subject<'_>) -> Outcome {
        let (key, decision) = match key_of(subject, self.dialect) {
            Err((code, reason)) => (String::new(), Decision { verdict: Verdict::Deny, source: Source::Hard(code), score: 0, reason }),
            Ok(key) => {
                let decision = self.decide_key(&key);
                (key, decision)
            }
        };
        let proposed = self.mode == Mode::Manual && matches!(decision.source, Source::Scan | Source::Counts);
        if matches!(decision.source, Source::Scan | Source::Counts) {
            self.auto += 1;
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.log.push_back(LogLine { seq, key, decision: decision.clone(), proposed, wrong: false });
        while self.log.len() > self.limits.max_log {
            self.log.pop_front();
        }
        if proposed {
            Outcome::Proposed(decision)
        } else {
            Outcome::Decided(decision)
        }
    }

    fn decide_key(&self, key: &str) -> Decision {
        if let Some((code, reason)) = key.strip_prefix("sql ").and_then(hard_rule) {
            return Decision { verdict: Verdict::Deny, source: Source::Hard(code), score: 0, reason: reason.to_string() };
        }
        if let Some(verdict) = self.verdicts.get(key) {
            return Decision { verdict: *verdict, source: Source::Admin, score: 0, reason: "the admin's verdict".to_string() };
        }
        if self.known.contains(key) {
            return Decision { verdict: Verdict::Allow, source: Source::Scan, score: 0, reason: "found in the site's code".to_string() };
        }
        let score = self.score(key);
        let verdict = if score > 0 { Verdict::Allow } else { Verdict::Deny };
        let reason = if self.docs == [0, 0] { "no verdicts yet: unsure is deny".to_string() } else { format!("counts: {} allowed and {} denied subjects", self.docs[0], self.docs[1]) };
        Decision { verdict, source: Source::Counts, score, reason }
    }

    /// The naive Bayes score of a key, in fixed point: log2 P(allow | features) - log2 P(deny | features) over the features that a
    /// verdict has seen, each P(feature | class) Laplace smoothed by the subjects of that class. A feature no verdict has seen is
    /// no evidence and adds nothing, so a key without a seen feature scores 0: unsure, and deny. (Smoothing over the features of
    /// a class instead would let one deny verdict lean every unseen subject to allow.)
    fn score(&self, key: &str) -> i64 {
        let [allows, denies] = self.docs;
        let mut seen = false;
        let mut score = 0;
        for feature in features(key, self.limits.max_features) {
            let Some(&[allow, deny]) = self.counts.get(&feature) else { continue };
            if allow == 0 && deny == 0 {
                continue;
            }
            seen = true;
            score += log2_fixed(u64::from(allow) + 1) - log2_fixed(allows + 2) - log2_fixed(u64::from(deny) + 1) + log2_fixed(denies + 2);
        }
        if !seen {
            return 0;
        }
        score + log2_fixed(allows + 1) - log2_fixed(denies + 1)
    }

    fn train(&mut self, key: &str, verdict: Verdict, add: bool) {
        let class = verdict.index();
        for feature in features(key, self.limits.max_features) {
            if add {
                if !self.counts.contains_key(&feature) {
                    self.count_order.push_back(feature.clone());
                }
                let entry = self.counts.entry(feature).or_insert([0, 0]);
                entry[class] = entry[class].saturating_add(1);
            } else if let Some(entry) = self.counts.get_mut(&feature) {
                entry[class] = entry[class].saturating_sub(1);
            }
        }
        if add {
            self.docs[class] += 1;
        } else {
            self.docs[class] = self.docs[class].saturating_sub(1);
        }
        while self.counts.len() > self.limits.max_counts {
            let Some(old) = self.count_order.pop_front() else { break };
            self.counts.remove(&old);
        }
    }

    /// The admin's verdict on a subject: it decides that subject from now on and moves the counts. `false` for a subject that a
    /// hard rule denies (nothing overrides those).
    pub fn verdict(&mut self, subject: Subject<'_>, verdict: Verdict) -> bool {
        let Ok(key) = key_of(subject, self.dialect) else { return false };
        self.verdict_key(&key, verdict)
    }

    fn verdict_key(&mut self, key: &str, verdict: Verdict) -> bool {
        if key.strip_prefix("sql ").is_some_and(|template| hard_rule(template).is_some()) {
            return false;
        }
        match self.verdicts.insert(key.to_string(), verdict) {
            Some(old) if old == verdict => return true,
            Some(old) => self.train(key, old, false),
            None => {
                self.verdict_order.push_back(key.to_string());
                while self.verdict_order.len() > self.limits.max_verdicts {
                    if let Some(gone) = self.verdict_order.pop_front() {
                        self.verdicts.remove(&gone);
                    }
                }
            }
        }
        self.train(key, verdict, true);
        true
    }

    /// "Mark as wrong" on a log line of the scan or the counts: the opposite becomes the admin's verdict. `false` for an unknown
    /// line, a line already marked, or a decision of a hard rule or of the admin.
    pub fn mark_wrong(&mut self, seq: u64) -> bool {
        let Some(index) = self.log.iter().position(|line| line.seq == seq) else { return false };
        let line = &self.log[index];
        if line.wrong || !matches!(line.decision.source, Source::Scan | Source::Counts) {
            return false;
        }
        let (key, verdict) = (line.key.clone(), line.decision.verdict.other());
        if key.is_empty() || !self.verdict_key(&key, verdict) {
            return false;
        }
        if self.known.remove(&key) {
            self.known_order.retain(|known| known != &key);
        }
        self.log[index].wrong = true;
        self.wrong += 1;
        true
    }

    /// The decisions of the scan and the counts that are not marked, most unsure first (the smallest |score|), then the oldest.
    #[must_use]
    pub fn review(&self, limit: usize) -> Vec<&LogLine> {
        let mut lines: Vec<&LogLine> = self.log.iter().filter(|line| !line.wrong && matches!(line.decision.source, Source::Scan | Source::Counts)).collect();
        lines.sort_by_key(|line| (line.decision.score.unsigned_abs(), line.seq));
        lines.truncate(limit);
        lines
    }

    /// Wrong decisions per thousand automatic ones; `None` before the first.
    #[must_use]
    pub fn wrong_per_mille(&self) -> Option<u64> {
        (self.auto > 0).then(|| self.wrong * 1000 / self.auto)
    }

    #[must_use]
    pub fn log(&self) -> &VecDeque<LogLine> {
        &self.log
    }

    /// The number of stored feature counts.
    #[must_use]
    pub fn counts_len(&self) -> usize {
        self.counts.len()
    }
}

#[cfg(test)]
#[path = "classify_test.rs"]
mod tests;
