//! Rules for incoming mail: a few conditions and a few actions, one definition that has two ways to run.
//!
//! A rule says "when a message is from this person, or has this word in its subject, or is bigger than this, or
//! came with a list header, then move it to a folder, mark it read, star it, give it a tag, delete it or forward it".
//! The definition is plain data in `rules.json` next to the account's files. It runs
//!
//! - on the server, as a Sieve script ([`to_sieve`]) that is uploaded over ManageSieve or JMAP: the server then
//!   files the mail before any client sees it, on every device;
//! - on this computer ([`plan`] and [`Facts`]): the new mail of a server that has no Sieve is looked at after each
//!   Send/Receive and the actions are carried out as the user would (move, mark, tag).
//!
//! Both read the same conditions, so a rule does what its name says on either. Where the two cannot be the same
//! the module says so: a Sieve test for "has an attachment" looks at the message's content type, the client at its
//! parts; a spam score is compared as a whole number on the server.
//!
//! No azul types, no network.

use serde::{Deserialize, Serialize};

/// The `format` of the rules file.
pub const FORMAT: &str = "azmail.rules";
/// The version this AzMail reads and writes.
pub const VERSION: u64 = 1;
/// The rules file in an account's folder.
pub const FILE: &str = "rules.json";
/// The most rules, conditions and actions that are read: more is an error, not a slow sync.
pub const MAX_RULES: usize = 200;
pub const MAX_PARTS: usize = 20;
/// The longest text of a condition or a folder name.
pub const MAX_TEXT: usize = 500;

/// How a text is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Contains,
    Equals,
    StartsWith,
    EndsWith,
    /// The domain of an address is exactly this (for From and To).
    Domain,
}

/// What a rule looks at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Condition {
    From { how: Match, value: String },
    /// To or Cc.
    To { how: Match, value: String },
    Subject { how: Match, value: String },
    /// Any header, by name.
    Header { name: String, how: Match, value: String },
    /// The `List-Id` header contains this.
    ListId { value: String },
    SizeOver { bytes: u64 },
    SizeUnder { bytes: u64 },
    HasAttachment,
    /// The `X-Spam-Score` the server wrote is above this (whole numbers on the server).
    SpamScoreOver { score: u32 },
}

/// What a rule does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// File in this folder (its name on the server, `Receipts` or `Projects/2026`).
    MoveTo { folder: String },
    MarkRead,
    Flag,
    /// Set this keyword (JMAP and IMAP keywords; no spaces).
    Tag { tag: String },
    /// Move to the Trash.
    Delete,
    /// Send a copy to this address.
    Forward { address: String },
}

/// One rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Every condition (`true`) or any of them.
    #[serde(default = "yes")]
    pub all: bool,
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
    /// The rules after this one do not look at a message it matched.
    #[serde(default)]
    pub stop: bool,
}

fn yes() -> bool {
    true
}

/// The rules of an account, in the order they run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleSet {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

impl RuleSet {
    /// The file's contents.
    pub fn to_json(&self) -> String {
        let file = RuleSet {
            format: FORMAT.to_string(),
            version: VERSION,
            rules: self.rules.clone(),
        };
        let mut text = serde_json::to_string_pretty(&file).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Reads a rules file.
    ///
    /// # Errors
    ///
    /// Why the file is no rules file this AzMail reads, or has a rule it cannot run ([`RuleSet::check`]).
    pub fn from_json(text: &str) -> Result<RuleSet, String> {
        let set: RuleSet = serde_json::from_str(text).map_err(|e| format!("not a rules file ({e})"))?;
        if set.format != FORMAT {
            return Err(format!("not a rules file (no \"format\": \"{FORMAT}\")"));
        }
        if set.version == 0 || set.version > VERSION {
            return Err(format!("rules of version {} (this AzMail reads up to {VERSION})", set.version));
        }
        set.check()?;
        Ok(set)
    }

    /// Whether every rule can run: names, folders and addresses that can be put in a script and a sentence.
    ///
    /// # Errors
    ///
    /// The first rule that cannot, and why.
    pub fn check(&self) -> Result<(), String> {
        if self.rules.len() > MAX_RULES {
            return Err(format!("{} rules: AzMail runs at most {MAX_RULES}", self.rules.len()));
        }
        for rule in &self.rules {
            let at = |why: &str| format!("rule {:?}: {why}", rule.name);
            if rule.conditions.is_empty() {
                return Err(at("it has no condition"));
            }
            if rule.actions.is_empty() {
                return Err(at("it does nothing"));
            }
            if rule.conditions.len() > MAX_PARTS || rule.actions.len() > MAX_PARTS {
                return Err(at("too many conditions or actions"));
            }
            for condition in &rule.conditions {
                let texts: Vec<&str> = match condition {
                    Condition::From { value, .. }
                    | Condition::To { value, .. }
                    | Condition::Subject { value, .. }
                    | Condition::ListId { value } => vec![value.as_str()],
                    Condition::Header { name, value, .. } => {
                        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                            return Err(at("a header name has letters, digits and hyphens only"));
                        }
                        vec![value.as_str()]
                    }
                    _ => Vec::new(),
                };
                if texts.iter().any(|t| t.is_empty() || t.len() > MAX_TEXT || t.contains(['\r', '\n', '\0'])) {
                    return Err(at("a condition's text is empty, too long or has a line break"));
                }
            }
            for action in &rule.actions {
                let bad = match action {
                    Action::MoveTo { folder } => folder.trim().is_empty() || folder.len() > MAX_TEXT || folder.contains(['\r', '\n', '\0']),
                    Action::Tag { tag } => {
                        tag.is_empty() || tag.len() > 100 || !tag.chars().all(|c| c.is_ascii_alphanumeric() || "-_.$".contains(c))
                    }
                    Action::Forward { address } => !crate::account::is_email(address),
                    _ => false,
                };
                if bad {
                    return Err(at("an action names a folder, a tag or an address that cannot be used"));
                }
            }
        }
        Ok(())
    }
}

// ==== What a message is, for the rules ====

/// The facts of a message the conditions look at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// The sender's address, lower case.
    pub from: String,
    /// The To and Cc addresses, lower case.
    pub to: Vec<String>,
    pub subject: String,
    /// Every header, the name in lower case, a folded line joined.
    pub headers: Vec<(String, String)>,
    pub size: u64,
    pub has_attachment: bool,
    pub spam_score: Option<f64>,
}

/// The addresses in `line` (`Name <a@b>, c@d`), lower case.
fn addresses_of(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in line.split(',') {
        let candidate = match (part.rfind('<'), part.rfind('>')) {
            (Some(open), Some(close)) if open < close => &part[open + 1..close],
            _ => part,
        };
        let candidate = candidate.trim().to_lowercase();
        if candidate.contains('@') && !candidate.contains(char::is_whitespace) {
            out.push(candidate);
        }
    }
    out
}

/// The header lines of a message as (lower-case name, value): the part before the first blank line, folded lines
/// joined, at most 200 headers.
fn header_lines(bytes: &[u8]) -> Vec<(String, String)> {
    let end = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .or_else(|| bytes.windows(2).position(|w| w == b"\n\n"))
        .unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let mut out: Vec<(String, String)> = Vec::new();
    for line in head.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = out.last_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
        } else if let Some((name, value)) = line.split_once(':') {
            if out.len() < 200 {
                out.push((name.trim().to_lowercase(), value.trim().to_string()));
            }
        }
    }
    out
}

impl Facts {
    /// The facts of a message: its index line (sender, recipients, subject as people read them) and its bytes (every
    /// header, whether it has an attachment).
    pub fn of(entry: &crate::store::IndexEntry, bytes: &[u8]) -> Facts {
        let headers = header_lines(bytes);
        let value = |name: &str| headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        let spam_score = value("x-spam-score")
            .and_then(|v| v.split_whitespace().next().map(str::to_string))
            .and_then(|v| v.parse::<f64>().ok());
        let mut to = addresses_of(&entry.to);
        if let Some(cc) = value("cc") {
            to.extend(addresses_of(cc));
        }
        Facts {
            from: addresses_of(&entry.from).into_iter().next().unwrap_or_default(),
            to,
            subject: entry.subject.clone(),
            size: if entry.size > 0 { entry.size } else { bytes.len() as u64 },
            has_attachment: crate::message::parse_view(bytes).is_some_and(|view| !view.attachments.is_empty()),
            spam_score,
            headers,
        }
    }
}

fn text_matches(how: Match, text: &str, wanted: &str) -> bool {
    let (text, wanted) = (text.to_lowercase(), wanted.to_lowercase());
    match how {
        Match::Contains => text.contains(&wanted),
        Match::Equals => text == wanted,
        Match::StartsWith => text.starts_with(&wanted),
        Match::EndsWith => text.ends_with(&wanted),
        Match::Domain => text.rsplit_once('@').is_some_and(|(_, domain)| domain == wanted),
    }
}

impl Condition {
    /// Whether the message meets this condition.
    pub fn holds(&self, facts: &Facts) -> bool {
        match self {
            Condition::From { how, value } => text_matches(*how, &facts.from, value),
            Condition::To { how, value } => facts.to.iter().any(|to| text_matches(*how, to, value)),
            Condition::Subject { how, value } => text_matches(*how, &facts.subject, value),
            Condition::Header { name, how, value } => {
                let name = name.to_lowercase();
                facts.headers.iter().any(|(n, v)| *n == name && text_matches(*how, v, value))
            }
            Condition::ListId { value } => facts
                .headers
                .iter()
                .any(|(n, v)| n == "list-id" && text_matches(Match::Contains, v, value)),
            Condition::SizeOver { bytes } => facts.size > *bytes,
            Condition::SizeUnder { bytes } => facts.size < *bytes,
            Condition::HasAttachment => facts.has_attachment,
            Condition::SpamScoreOver { score } => facts.spam_score.is_some_and(|s| s > f64::from(*score)),
        }
    }
}

impl Rule {
    /// Whether the rule is on and the message meets its conditions.
    pub fn matches(&self, facts: &Facts) -> bool {
        self.enabled
            && if self.all {
                self.conditions.iter().all(|c| c.holds(facts))
            } else {
                self.conditions.iter().any(|c| c.holds(facts))
            }
    }
}

/// What to do with a message: the actions of every rule that matched, in the order of the rules, up to and
/// including the first matching rule that says `stop`. The same action twice is done once.
pub fn plan(rules: &RuleSet, facts: &Facts) -> Vec<Action> {
    let mut out: Vec<Action> = Vec::new();
    for rule in rules.rules.iter().filter(|r| r.matches(facts)) {
        for action in &rule.actions {
            if !out.contains(action) {
                out.push(action.clone());
            }
        }
        if rule.stop {
            break;
        }
    }
    out
}

// ==== Sieve ====

/// The start and end of what AzMail writes in a script: anything else in the script is the user's and stays.
pub const BEGIN: &str = "# BEGIN azlin-rules v1 (generated: edit the rules in AzMail)";
pub const END: &str = "# END azlin-rules";

/// A Sieve string: quoted, with `\` and `"` escaped.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn match_tag(how: Match) -> &'static str {
    match how {
        Match::Contains => ":contains",
        Match::Equals => ":is",
        Match::StartsWith | Match::EndsWith | Match::Domain => ":matches",
    }
}

/// The text of a Sieve `:matches` or `:contains` test for `how` over `value` (the wildcards of the value are
/// escaped).
fn pattern(how: Match, value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('*', "\\*").replace('?', "\\?");
    match how {
        Match::StartsWith => format!("{escaped}*"),
        Match::EndsWith => format!("*{escaped}"),
        _ => escaped,
    }
}

fn sieve_test(condition: &Condition, extensions: &mut std::collections::BTreeSet<&'static str>) -> String {
    match condition {
        Condition::From { how: Match::Domain, value } => {
            format!("address :domain :is \"from\" {}", quoted(&value.to_lowercase()))
        }
        Condition::From { how, value } => format!("header {} \"from\" {}", match_tag(*how), quoted(&pattern(*how, value))),
        Condition::To { how: Match::Domain, value } => {
            format!("address :domain :is [\"to\", \"cc\"] {}", quoted(&value.to_lowercase()))
        }
        Condition::To { how, value } => {
            format!("header {} [\"to\", \"cc\"] {}", match_tag(*how), quoted(&pattern(*how, value)))
        }
        Condition::Subject { how, value } => {
            format!("header {} \"subject\" {}", match_tag(*how), quoted(&pattern(*how, value)))
        }
        Condition::Header { name, how, value } => format!(
            "header {} {} {}",
            match_tag(*how),
            quoted(&name.to_lowercase()),
            quoted(&pattern(*how, value))
        ),
        Condition::ListId { value } => format!("header :contains \"list-id\" {}", quoted(value)),
        Condition::SizeOver { bytes } => format!("size :over {bytes}"),
        Condition::SizeUnder { bytes } => format!("size :under {bytes}"),
        Condition::HasAttachment => String::from(
            "anyof (header :contains \"content-type\" \"multipart/mixed\", header :contains \"content-type\" \"multipart/signed\")",
        ),
        Condition::SpamScoreOver { score } => {
            extensions.insert("relational");
            extensions.insert("comparator-i;ascii-numeric");
            format!("header :value \"gt\" :comparator \"i;ascii-numeric\" \"x-spam-score\" {}", quoted(&score.to_string()))
        }
    }
}

/// The Sieve script for `rules`: a block between [`BEGIN`] and [`END`], the `require` line first. Rules that are off
/// are left out. The flag actions come before the actions that file or send, so that the filed message has them.
pub fn to_sieve(rules: &RuleSet) -> String {
    let mut extensions: std::collections::BTreeSet<&'static str> = std::collections::BTreeSet::new();
    let mut body = String::new();
    for rule in rules.rules.iter().filter(|r| r.enabled) {
        body.push_str(&format!("# rule: {}\n", rule.name.replace(['\r', '\n'], " ")));
        let tests: Vec<String> = rule.conditions.iter().map(|c| sieve_test(c, &mut extensions)).collect();
        let joined = if tests.len() == 1 {
            tests[0].clone()
        } else {
            format!("{} ({})", if rule.all { "allof" } else { "anyof" }, tests.join(", "))
        };
        body.push_str(&format!("if {joined} {{\n"));
        // Flags first (imap4flags applies them to what is filed after), then the filing, then the stop.
        for action in &rule.actions {
            match action {
                Action::MarkRead => {
                    extensions.insert("imap4flags");
                    body.push_str("    addflag \"\\\\Seen\";\n");
                }
                Action::Flag => {
                    extensions.insert("imap4flags");
                    body.push_str("    addflag \"\\\\Flagged\";\n");
                }
                Action::Tag { tag } => {
                    extensions.insert("imap4flags");
                    body.push_str(&format!("    addflag {};\n", quoted(tag)));
                }
                _ => {}
            }
        }
        for action in &rule.actions {
            match action {
                Action::MoveTo { folder } => {
                    extensions.insert("fileinto");
                    extensions.insert("mailbox");
                    body.push_str(&format!("    fileinto :create {};\n", quoted(folder)));
                }
                Action::Delete => {
                    extensions.insert("fileinto");
                    extensions.insert("special-use");
                    body.push_str("    fileinto :specialuse \"\\\\Trash\" \"Trash\";\n");
                }
                Action::Forward { address } => {
                    extensions.insert("copy");
                    body.push_str(&format!("    redirect :copy {};\n", quoted(address)));
                }
                _ => {}
            }
        }
        if rule.stop {
            body.push_str("    stop;\n");
        }
        body.push_str("}\n");
    }
    let mut script = String::from(BEGIN);
    script.push('\n');
    if !extensions.is_empty() {
        let list: Vec<String> = extensions.iter().map(|e| quoted(e)).collect();
        script.push_str(&format!("require [{}];\n", list.join(", ")));
    }
    script.push_str(&body);
    script.push_str(END);
    script.push('\n');
    script
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod rules_test;
