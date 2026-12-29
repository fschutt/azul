//! The approved statements of a site and the check of one query against them (DESIGN 4.0 to 4.5).
//!
//! An entry is the template of a statement (as [`normalize`] writes it), its digest `id`, the keyed `handle` that the shipped code
//! calls (`CALL az_<handle>(?, ...)`), and one rule for each slot of the template: a value from the client, a value fixed in the
//! approved text, or a value bound from the visitor's token (`set:` replaces what the client sent, `check:` refuses a different one).
//!
//! The check is hash-first: a query passes only when its template (or its handle) is already in the list. The lookup is by the
//! template text in a map; the digest is computed once, when an entry is added, never per query. An entry that is disabled stays in
//! the list and is refused.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use azlin_sdt::text::hex;
use azul_crypto::{
    hash::{hash_parts, HashRole},
    kdf,
};

use super::gives::{with_marks, Gives};
use super::normalize::{normalize, Dialect, Limits, Normalized, Refusal, Slot, Value};
use super::tokens::{tokens, verb, Token};

/// The prefix of the name a rewritten call uses: `CALL az_<handle>(...)`.
pub const CALL_PREFIX: &str = "CALL az_";
/// The bytes of a handle (12 hex digits).
pub const HANDLE_BYTES: usize = 6;
/// The default and the hard cap of entries of one site (DESIGN 4.8).
pub const DEFAULT_MAX_ENTRIES: usize = 2000;
pub const HARD_MAX_ENTRIES: usize = 20_000;
/// The domain of the digest, so that the id of a template is never the digest of another kind of text.
const ID_DOMAIN: &[u8] = b"azl-sql-template-v1\0";
const HANDLE_DOMAIN: &[u8] = b"azl-sql-handle-v1\0";

/// What a statement does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Read,
    Write,
    /// A setting of the connection that a driver sends (`SET NAMES ...`); the relay answers it itself.
    Session,
}

impl Kind {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Kind::Read => "read",
            Kind::Write => "write",
            Kind::Session => "session",
        }
    }

    /// The kind of a template: `SELECT`, `VALUES`, `SHOW`, `EXPLAIN` and `DESCRIBE` read, `SET` is a session setting, every other
    /// statement writes. `WITH` is what the statement after its named queries is. A `SELECT` that locks rows, writes a file or a variable
    /// (`FOR UPDATE`, `INTO`) or takes a number of a sequence writes. What is not known writes.
    #[must_use]
    pub fn guess(template: &str) -> Kind {
        let tokens = tokens(template);
        let any = |words: &[&str]| tokens.iter().any(|token| token.is(words));
        let pair = |first: &str, second: &[&str]| tokens.windows(2).any(|pair| pair[0].is(&[first]) && pair[1].is(second));
        match verb(&tokens) {
            "SELECT" | "VALUES" => {
                let sequence = tokens.windows(2).any(|pair| matches!(&pair[0], Token::Word { text, .. } if text == "NEXTVAL" || text == "SETVAL") && pair[1] == Token::Open);
                if any(&["INTO"]) || pair("FOR", &["UPDATE", "SHARE"]) || pair("LOCK", &["IN"]) || pair("NEXT", &["VALUE"]) || sequence { Kind::Write } else { Kind::Read }
            }
            "SHOW" => Kind::Read,
            // `EXPLAIN ANALYZE` runs the statement.
            "EXPLAIN" | "DESCRIBE" | "DESC" if !any(&["ANALYZE", "INSERT", "UPDATE", "DELETE"]) => Kind::Read,
            "SET" => Kind::Session,
            _ => Kind::Write,
        }
    }
}

/// The rule of one slot of a template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    /// The client gives the value.
    Client,
    /// The value is part of the approved statement; a client that sends another one is refused.
    Fixed(Value),
    /// The value is the claim of the token with this name; what the client sent is replaced.
    Set(String),
    /// The client's value must equal the claim of the token with this name.
    Check(String),
    /// The client gives one of these.
    OneOf(Vec<Value>),
    /// The client gives a list of values: the slot is `(?+)`.
    List,
    /// A list of which each value is one of these.
    ListOf(Vec<Value>),
    /// The list is part of the approved statement.
    FixedList(Vec<Value>),
}

impl Rule {
    /// Whether a call carries nothing for the slot.
    #[must_use]
    pub fn is_fixed(&self) -> bool {
        matches!(self, Rule::Fixed(_) | Rule::FixedList(_))
    }
}

/// One approved statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The digest of the template (hex), with the algorithm of the id role.
    pub id: String,
    /// The keyed handle (hex) that a rewritten call names.
    pub handle: String,
    pub name: String,
    pub alias: String,
    pub kind: Kind,
    /// The template, as [`normalize`] writes it. Server side only.
    pub template: String,
    /// One rule for each slot of the template.
    pub rules: Vec<Rule>,
    /// Which rows and columns it gives. `None`: what the text says, all of it.
    pub gives: Option<Arc<Gives>>,
    /// Where the proposal came from: `rewrite FILE:LINE`, `scan FILE:LINE`, `recorded`.
    pub origin: String,
}

/// The digest of a template: the id role of the crypto crate over the domain and the text.
#[must_use]
pub fn statement_id(template: &str) -> String {
    let digest = hash_parts(HashRole::Id.alg(), &[ID_DOMAIN, template.as_bytes()]);
    hex(&digest.bytes)
}

/// The keyed handle of an id: the first [`HANDLE_BYTES`] of a MAC under the site's statement key. Without the key the handle of a
/// guessed statement cannot be computed.
///
/// # Errors
///
/// The sentence of the crypto crate when the MAC refuses the key (it takes every length, so this does not happen).
pub fn handle_of(site_key: &[u8], id: &str) -> Result<String, String> {
    let mac = kdf::mac(site_key, &[HANDLE_DOMAIN, id.as_bytes()].concat()).map_err(|error| format!("the handle cannot be made: {error:?}"))?;
    Ok(hex(&mac[..HANDLE_BYTES]))
}

impl Entry {
    /// The entry for a statement found in the source: each value written in the text is fixed, each `?` is the client's.
    ///
    /// # Errors
    ///
    /// A sentence for a statement with a literal `IN` list (it has no fixed form yet), or when the handle cannot be made.
    pub fn from_source(normalized: &Normalized, name: &str, alias: &str, origin: &str, site_key: &[u8]) -> Result<Entry, String> {
        let mut rules = Vec::with_capacity(normalized.slots.len());
        for slot in &normalized.slots {
            rules.push(match slot {
                Slot::One(value) => Rule::Fixed(value.clone()),
                Slot::Param => Rule::Client,
                Slot::List(_) => return Err("a list of values written in the source (IN (1, 2)) is not taken yet: use one ? for each value".to_string()),
            });
        }
        let id = statement_id(&normalized.template);
        let handle = handle_of(site_key, &id)?;
        Ok(Entry { id, handle, name: name.to_string(), alias: alias.to_string(), kind: Kind::guess(&normalized.template), template: normalized.template.clone(), rules, gives: None, origin: origin.to_string() })
    }

    /// The statements that a call of this entry runs, with one value in each list: what a database can be asked to prepare.
    #[must_use]
    pub fn runs(&self) -> Vec<String> {
        let sizes = vec![1; self.rules.len()];
        match &self.gives {
            Some(gives) => std::iter::once(gives.sql()).chain(gives.held().iter().map(String::as_str)).chain(gives.pages()).map(|sql| with_marks(sql, &sizes)).collect(),
            None => vec![with_marks(&self.template, &sizes)],
        }
    }

    /// How many values a rewritten call of this entry carries: one for each slot that is not fixed. A list is one of them, as a JSON text.
    #[must_use]
    pub fn call_arity(&self) -> usize {
        self.rules.iter().filter(|rule| !rule.is_fixed()).count()
    }

    /// The text that the rewritten source sends: `CALL az_<handle>(?, ?)`.
    #[must_use]
    pub fn call_text(&self) -> String {
        let marks = vec!["?"; self.call_arity()].join(", ");
        format!("{CALL_PREFIX}{}({marks})", self.handle)
    }
}

/// The value of one slot after the check, in the order of the template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arg {
    Value(Value),
    List(Vec<Value>),
    /// The value comes with the execution of a prepared statement; when `check` is set, it must equal it then.
    FromExecute { check: Option<Value> },
}

/// A query that may run: the stored template and its arguments.
#[derive(Debug)]
pub struct Approved<'a> {
    pub entry: &'a Entry,
    pub args: Vec<Arg>,
}

/// Why a query is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denied {
    Tokenize(Refusal),
    /// The template is in no entry.
    Unknown,
    /// The handle is in no entry.
    UnknownHandle,
    /// A text that is not a handle call, and the site takes handles only.
    TextOff,
    Disabled,
    /// A call with the wrong count or shape of arguments.
    Shape,
    Fixed { slot: usize },
    /// The value is none of the ones that the entry takes.
    Value { slot: usize },
    Bind { slot: usize },
    NoClaim { claim: String },
}

impl Denied {
    /// The reason code of the audit log (DESIGN 4.7).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Denied::Tokenize(refusal) => refusal.code(),
            Denied::Unknown => "AZ_DENIED_UNREGISTERED",
            Denied::UnknownHandle | Denied::Shape => "AZ_DENIED_HANDLE",
            Denied::TextOff => "AZ_DENIED_TEXT",
            Denied::Disabled => "AZ_DENIED_DISABLED",
            Denied::Fixed { .. } => "AZ_DENIED_FIXED",
            Denied::Value { .. } => "AZ_DENIED_VALUE",
            Denied::Bind { .. } | Denied::NoClaim { .. } => "AZ_DENIED_BIND",
        }
    }
}

/// The approved statements of one site and alias.
#[derive(Debug, Default)]
pub struct Allowlist {
    entries: Vec<Entry>,
    by_template: HashMap<String, usize>,
    by_handle: HashMap<String, usize>,
    disabled: HashSet<usize>,
    /// Whether a text that is not a handle call may pass (`sql = "text"`).
    allow_text: bool,
    max_entries: usize,
}

impl Allowlist {
    /// An empty list. `max_entries` is capped at [`HARD_MAX_ENTRIES`]; 0 means the default.
    #[must_use]
    pub fn new(allow_text: bool, max_entries: usize) -> Allowlist {
        let max_entries = if max_entries == 0 { DEFAULT_MAX_ENTRIES } else { max_entries.min(HARD_MAX_ENTRIES) };
        Allowlist { allow_text, max_entries, ..Allowlist::default() }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Adds an entry. Its id must be the digest of its template.
    ///
    /// # Errors
    ///
    /// A sentence when the list is full, the id does not match the template, or the template or the handle is there already.
    pub fn insert(&mut self, entry: Entry) -> Result<(), String> {
        if self.entries.len() >= self.max_entries {
            return Err(format!("the site has {} statements and the most is {}", self.entries.len(), self.max_entries));
        }
        if statement_id(&entry.template) != entry.id {
            return Err(format!("the statement {} does not have the id of its text", entry.name));
        }
        if self.by_template.contains_key(&entry.template) {
            return Err(format!("the text of {} is in the list already", entry.name));
        }
        if self.by_handle.contains_key(&entry.handle) {
            return Err(format!("the handle of {} is in the list already", entry.name));
        }
        let at = self.entries.len();
        self.by_template.insert(entry.template.clone(), at);
        self.by_handle.insert(entry.handle.clone(), at);
        self.entries.push(entry);
        Ok(())
    }

    /// Disables the entry with this id at once (the admin's deny list). Returns whether there was one.
    pub fn disable(&mut self, id: &str) -> bool {
        match self.entries.iter().position(|entry| entry.id == id) {
            Some(at) => {
                self.disabled.insert(at);
                true
            }
            None => false,
        }
    }

    /// Checks a text: normalizes it, then [`Allowlist::check`].
    ///
    /// # Errors
    ///
    /// [`Denied`] with the reason.
    pub fn check_text(&self, text: &str, dialect: Dialect, limits: Limits, claims: &dyn Fn(&str) -> Option<Value>) -> Result<Approved<'_>, Denied> {
        let normalized = normalize(text, dialect, limits).map_err(Denied::Tokenize)?;
        self.check(&normalized, claims)
    }

    /// Checks a normalized query against the list and the token's claims.
    ///
    /// # Errors
    ///
    /// [`Denied`] with the reason.
    pub fn check(&self, query: &Normalized, claims: &dyn Fn(&str) -> Option<Value>) -> Result<Approved<'_>, Denied> {
        if let Some(rest) = query.template.strip_prefix(CALL_PREFIX) {
            return self.check_call(rest, &query.slots, claims);
        }
        if !self.allow_text {
            return Err(Denied::TextOff);
        }
        let at = *self.by_template.get(&query.template).ok_or(Denied::Unknown)?;
        if self.disabled.contains(&at) {
            return Err(Denied::Disabled);
        }
        let entry = &self.entries[at];
        if entry.rules.len() != query.slots.len() {
            return Err(Denied::Shape);
        }
        let mut args = Vec::with_capacity(query.slots.len());
        for (slot, (rule, given)) in entry.rules.iter().zip(&query.slots).enumerate() {
            args.push(apply(rule, given, slot, claims)?);
        }
        Ok(Approved { entry, args })
    }

    /// The call that stands for a text: the handle of the entry with its template, and the values that are not fixed, in their order. This
    /// is a translation and no permission: the call has to pass [`Allowlist::check`] as any other.
    ///
    /// # Errors
    ///
    /// [`Denied`] when texts are off, no entry has the template, a fixed value is another one, or a list of values stands where the entry has none.
    pub fn call_of(&self, query: &Normalized) -> Result<(String, Vec<Slot>), Denied> {
        if !self.allow_text {
            return Err(Denied::TextOff);
        }
        let entry = self.by_template.get(&query.template).map(|at| &self.entries[*at]).ok_or(Denied::Unknown)?;
        if entry.rules.len() != query.slots.len() {
            return Err(Denied::Shape);
        }
        let mut values = Vec::with_capacity(query.slots.len());
        for (slot, (rule, given)) in entry.rules.iter().zip(&query.slots).enumerate() {
            match (rule, given) {
                (Rule::Fixed(fixed), Slot::One(value)) if fixed == value => {}
                (Rule::FixedList(fixed), Slot::List(values)) if fixed == values => {}
                (Rule::Fixed(_) | Rule::FixedList(_), _) => return Err(Denied::Fixed { slot }),
                (Rule::List | Rule::ListOf(_), Slot::List(list)) => values.push(Slot::List(list.clone())),
                (Rule::List | Rule::ListOf(_), _) | (_, Slot::List(_)) => return Err(Denied::Shape),
                (_, given) => values.push(given.clone()),
            }
        }
        Ok((entry.handle.clone(), values))
    }

    /// `az_<handle>(?, ?)`: the handle names the entry, the values go to the slots that are not fixed, in order.
    fn check_call(&self, rest: &str, given: &[Slot], claims: &dyn Fn(&str) -> Option<Value>) -> Result<Approved<'_>, Denied> {
        let (handle, marks) = rest.split_once('(').ok_or(Denied::Shape)?;
        let marks: String = marks.chars().filter(|c| !c.is_whitespace()).collect();
        let expected = if given.is_empty() { ")".to_string() } else { format!("{})", vec!["?"; given.len()].join(",")) };
        if marks != expected {
            return Err(Denied::Shape);
        }
        let at = *self.by_handle.get(handle).ok_or(Denied::UnknownHandle)?;
        if self.disabled.contains(&at) {
            return Err(Denied::Disabled);
        }
        let entry = &self.entries[at];
        if entry.call_arity() != given.len() {
            return Err(Denied::Shape);
        }
        let mut values = given.iter();
        let mut args = Vec::with_capacity(entry.rules.len());
        for (slot, rule) in entry.rules.iter().enumerate() {
            match rule {
                Rule::Fixed(value) => args.push(Arg::Value(value.clone())),
                Rule::FixedList(values) => args.push(Arg::List(values.clone())),
                _ => {
                    let given = values.next().ok_or(Denied::Shape)?;
                    if matches!(given, Slot::List(_)) {
                        return Err(Denied::Shape);
                    }
                    args.push(apply(rule, given, slot, claims)?);
                }
            }
        }
        Ok(Approved { entry, args })
    }
}

fn apply(rule: &Rule, given: &Slot, slot: usize, claims: &dyn Fn(&str) -> Option<Value>) -> Result<Arg, Denied> {
    let claim = |name: &str| claims(name).ok_or_else(|| Denied::NoClaim { claim: name.to_string() });
    match (rule, given) {
        (Rule::Client, Slot::One(value)) => Ok(Arg::Value(value.clone())),
        (Rule::Client, Slot::List(values)) => Ok(Arg::List(values.clone())),
        (Rule::Client, Slot::Param) => Ok(Arg::FromExecute { check: None }),
        (Rule::Fixed(fixed), Slot::One(value)) if fixed == value => Ok(Arg::Value(value.clone())),
        (Rule::Fixed(_), _) => Err(Denied::Fixed { slot }),
        (Rule::Set(name), Slot::One(_) | Slot::Param) => Ok(Arg::Value(claim(name)?)),
        (Rule::Check(name), Slot::One(value)) => {
            if claim(name)? == *value {
                Ok(Arg::Value(value.clone()))
            } else {
                Err(Denied::Bind { slot })
            }
        }
        (Rule::Check(name), Slot::Param) => Ok(Arg::FromExecute { check: Some(claim(name)?) }),
        (Rule::Set(_) | Rule::Check(_), Slot::List(_)) => Err(Denied::Bind { slot }),
        (Rule::OneOf(_) | Rule::List | Rule::ListOf(_), Slot::Param) => Ok(Arg::FromExecute { check: None }),
        (Rule::OneOf(allowed), Slot::One(value)) if allowed.contains(value) => Ok(Arg::Value(value.clone())),
        (Rule::List, Slot::List(values)) => Ok(Arg::List(values.clone())),
        (Rule::ListOf(allowed), Slot::List(values)) if values.iter().all(|value| allowed.contains(value)) => Ok(Arg::List(values.clone())),
        (Rule::FixedList(fixed), Slot::List(values)) if fixed == values => Ok(Arg::List(values.clone())),
        (Rule::OneOf(_) | Rule::ListOf(_), _) => Err(Denied::Value { slot }),
        (Rule::List, _) => Err(Denied::Shape),
        (Rule::FixedList(_), _) => Err(Denied::Fixed { slot }),
    }
}

/// A cache of normalized texts, so that a text that comes again is not tokenized again. It holds at most `cap` bytes of text and
/// template; when it is full it starts empty again (a site's hot texts come back in a moment).
#[derive(Debug)]
pub struct TextCache {
    map: HashMap<String, Normalized>,
    bytes: usize,
    cap: usize,
}

/// The default size of a [`TextCache`] (DESIGN 4.8) and its hard cap.
pub const DEFAULT_TEXT_CACHE: usize = 4 * 1024 * 1024;
pub const HARD_TEXT_CACHE: usize = 64 * 1024 * 1024;

impl TextCache {
    #[must_use]
    pub fn new(cap: usize) -> TextCache {
        TextCache { map: HashMap::new(), bytes: 0, cap: cap.min(HARD_TEXT_CACHE) }
    }

    /// The normalized form of `text`, from the cache or made now.
    ///
    /// # Errors
    ///
    /// The [`Refusal`] of [`normalize`]; a refused text is not kept.
    pub fn get(&mut self, text: &str, dialect: Dialect, limits: Limits) -> Result<&Normalized, Refusal> {
        if !self.map.contains_key(text) {
            let normalized = normalize(text, dialect, limits)?;
            let cost = text.len() + normalized.template.len() + 64;
            if self.bytes.saturating_add(cost) > self.cap {
                self.map.clear();
                self.bytes = 0;
            }
            if cost <= self.cap {
                self.bytes += cost;
                self.map.insert(text.to_string(), normalized);
            } else {
                return Err(Refusal::TooLong { len: text.len(), max: self.cap });
            }
        }
        self.map.get(text).ok_or(Refusal::Empty)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// `statements.toml`: the manifest of the entries for the package (DESIGN 4.0). With `with_ids` false only the handles are written,
/// so a reader of the package cannot test a guessed text against a digest. The template text is never written here.
#[must_use]
pub fn manifest_toml(entries: &[Entry], with_ids: bool) -> String {
    let mut text = String::from("format = \"azl-statement-manifest\"\nversion = 1\n");
    text.push_str(&format!("hash = \"{}\"\n", HashRole::Id.alg().name()));
    for entry in entries {
        text.push_str("\n[[stmt]]\n");
        if with_ids {
            text.push_str(&format!("id = \"{}\"\n", entry.id));
        }
        text.push_str(&format!("handle = \"{}\"\n", entry.handle));
        text.push_str(&format!("name = {}\n", toml_string(&entry.name)));
        text.push_str(&format!("alias = {}\n", toml_string(&entry.alias)));
        text.push_str(&format!("kind = \"{}\"\n", entry.kind.word()));
        text.push_str(&format!("params = {}\n", entry.call_arity()));
        let binds: Vec<String> = entry
            .rules
            .iter()
            .enumerate()
            .filter_map(|(slot, rule)| match rule {
                Rule::Set(name) => Some(format!("{} = {}", slot + 1, toml_string(&format!("set:{name}")))),
                Rule::Check(name) => Some(format!("{} = {}", slot + 1, toml_string(&format!("check:{name}")))),
                _ => None,
            })
            .collect();
        if !binds.is_empty() {
            text.push_str(&format!("bind = {{ {} }}\n", binds.join(", ")));
        }
        text.push_str(&format!("origin = {}\n", toml_string(&entry.origin)));
    }
    text
}

/// The text store, id to template, that is sealed to the admin and then to the proxies (DESIGN 4.2). It never goes into the package.
#[must_use]
pub fn text_store_toml(entries: &[Entry]) -> String {
    let mut text = String::from("# The SQL of each statement, by id. Server side only: this file is never packaged and never served.\n");
    for entry in entries {
        text.push_str(&format!("\n[[stmt]]\nid = \"{}\"\nhandle = \"{}\"\ntemplate = {}\n", entry.id, entry.handle, toml_string(&entry.template)));
        let fixed: Vec<String> = entry
            .rules
            .iter()
            .enumerate()
            .filter_map(|(slot, rule)| match rule {
                Rule::Fixed(value) => Some(format!("{} = {}", slot + 1, toml_value(value))),
                Rule::FixedList(values) => Some(format!("{} = {}", slot + 1, toml_values(values))),
                _ => None,
            })
            .collect();
        if !fixed.is_empty() {
            text.push_str(&format!("fixed = {{ {} }}\n", fixed.join(", ")));
        }
        let allowed: Vec<String> = entry
            .rules
            .iter()
            .enumerate()
            .filter_map(|(slot, rule)| match rule {
                Rule::OneOf(values) | Rule::ListOf(values) => Some(format!("{} = {}", slot + 1, toml_values(values))),
                _ => None,
            })
            .collect();
        if !allowed.is_empty() {
            text.push_str(&format!("one_of = {{ {} }}\n", allowed.join(", ")));
        }
        if let Some(gives) = &entry.gives {
            text.push_str(&format!("gives = {}\n", toml_string(gives.source())));
        }
    }
    text
}

fn toml_values(values: &[Value]) -> String {
    format!("[{}]", values.iter().map(toml_value).collect::<Vec<_>>().join(", "))
}

fn toml_value(value: &Value) -> String {
    match value {
        Value::Int(number) => number.to_string(),
        // Named, so that a number is read back as a number and bytes that are no text are read back as they were.
        Value::Number(text) => format!("{{ number = {} }}", toml_string(text)),
        Value::Bytes(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => toml_string(text),
            Err(_) => format!("{{ hex = \"{}\" }}", hex(bytes)),
        },
    }
}

/// A TOML basic string with every character that needs it escaped.
#[must_use]
pub fn toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
#[path = "allowlist_test.rs"]
mod tests;
