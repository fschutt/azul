//! The SQL of the source as approved statements, and the source rewritten to call them (DESIGN 4.0, 4.9).
//!
//! Two passes. The first takes every literal site of every file (`->query('SELECT ...')`, `$sql = '...'; ->query($sql)`) and makes
//! the statements: the template of [`normalize`], a value written in the text fixed, a `?` (or a `:name`) the client's. Two sites
//! with the same template and different written values share one statement, and the slots where they differ become the client's.
//! The second pass rewrites the string of each site to `'CALL az_<handle>(...)'`: the values that are fixed go, a value that the
//! site wrote and the statement leaves to the client is written into the call, and each mark of the client stays in its order, so
//! the code binds its values as before, with emulated or real prepares.
//!
//! A site that cannot be taken (a multi-statement, DDL, a written `IN` list, a mix of `?` and `:name`) is a note with its place.

use std::collections::HashMap;

use crate::sqlgate::{
    allowlist::{handle_of, statement_id, Entry, Kind, Rule, CALL_PREFIX},
    classify::hard_rule,
    normalize::{normalize, Limits, Slot, Value},
};
use crate::relay::{
    backend::BackendKind,
    store::{dialect_of, halves_of},
};

use super::phpscan::{Class, Site, Token};

/// A site that was not taken, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub place: String,
    pub code: &'static str,
    pub text: String,
}

/// One site that is rewritten.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Proposal {
    path: String,
    /// The byte span of the string in the file.
    span: (usize, usize),
    template: String,
    slots: Vec<Slot>,
    names: Vec<String>,
}

/// The statements of a site and the places that use each.
#[derive(Debug)]
pub struct Planner {
    pub entries: Vec<Entry>,
    /// The places of each entry, in the order of `entries`.
    pub places: Vec<Vec<String>>,
    by_template: HashMap<String, usize>,
    proposals: Vec<Proposal>,
    pub notes: Vec<Note>,
    site_key: Vec<u8>,
    alias: String,
    /// The database the code is written for: what is a comment, a name or a string differs.
    engine: BackendKind,
}

/// `:name` marks outside quotes become `?`; the names, in order.
#[must_use]
pub fn named_to_marks(sql: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(sql.len());
    let mut names = Vec::new();
    let chars: Vec<char> = sql.chars().collect();
    let mut quote: Option<char> = None;
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        match quote {
            Some(open) => {
                out.push(c);
                if c == '\\' && at + 1 < chars.len() {
                    out.push(chars[at + 1]);
                    at += 2;
                    continue;
                }
                if c == open {
                    quote = None;
                }
            }
            None if matches!(c, '\'' | '"' | '`') => {
                quote = Some(c);
                out.push(c);
            }
            None if c == ':' && at > 0 && chars[at - 1] == ':' => out.push(c),
            None if c == ':' && chars.get(at + 1).is_some_and(|next| next.is_ascii_alphabetic() || *next == '_') && chars.get(at + 1) != Some(&':') => {
                let mut end = at + 1;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                names.push(chars[at + 1..end].iter().collect());
                out.push('?');
                at = end;
                continue;
            }
            None => out.push(c),
        }
        at += 1;
    }
    (out, names)
}

/// Whether a statement changes the schema or the server: never through the relay.
fn is_ddl(template: &str) -> bool {
    let first = template.trim_start().split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_ascii_uppercase();
    ["CREATE", "ALTER", "DROP", "TRUNCATE", "GRANT", "REVOKE", "RENAME", "LOAD"].contains(&first.as_str()) || template.to_ascii_uppercase().contains("INTO OUTFILE")
}

/// A name for a statement from its first place: `User_26`.
fn name_of(path: &str, line: usize) -> String {
    let stem = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".php");
    let stem: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("{stem}_{line}")
}

/// A value written into a call, in SQL; `None` for a value that would need escapes.
fn sql_literal(value: &Value) -> Option<String> {
    match value {
        Value::Int(number) => Some(number.to_string()),
        Value::Number(text) => Some(text.clone()),
        Value::Bytes(bytes) => {
            let text = std::str::from_utf8(bytes).ok()?;
            (!text.contains(['\'', '\\']) && !text.chars().any(char::is_control)).then(|| format!("\\'{text}\\'"))
        }
    }
}

impl Planner {
    #[must_use]
    pub fn new(site_key: &[u8], alias: &str, engine: BackendKind) -> Planner {
        Planner { entries: Vec::new(), places: Vec::new(), by_template: HashMap::new(), proposals: Vec::new(), notes: Vec::new(), site_key: site_key.to_vec(), alias: alias.to_string(), engine }
    }

    /// The template of a text of this site, as the plan has it.
    #[must_use]
    pub fn template_of(&self, sql: &str) -> Option<String> {
        normalize(&named_to_marks(sql).0, dialect_of(self.engine), Limits::default()).ok().map(|normalized| normalized.template)
    }

    /// `statements.toml` and `statements.text.toml` of the plan.
    #[must_use]
    pub fn halves(&self) -> (String, String) {
        halves_of(&self.entries, self.engine)
    }

    fn note(&mut self, place: String, code: &'static str, text: impl Into<String>) {
        self.notes.push(Note { place, code, text: text.into() });
    }

    /// The first pass, for the sites of one file.
    pub fn add_file(&mut self, path: &str, tokens: &[Token], sites: &[Site]) {
        for site in sites {
            let token = match &site.class {
                Class::Literal { token } | Class::VarLiteral { token, .. } => *token,
                _ => continue,
            };
            let Some(sql) = &site.sql else { continue };
            let place = format!("{path}:{}", site.line);
            let (text, names) = named_to_marks(sql);
            if !names.is_empty() && text.matches('?').count() != names.len() {
                self.note(place, "pkg-sql-marks", "the statement mixes ? and :name marks: use one kind");
                continue;
            }
            let normalized = match normalize(&text, dialect_of(self.engine), Limits::default()) {
                Ok(normalized) => normalized,
                Err(refusal) => {
                    self.note(place, refusal.code(), format!("not taken: {refusal}"));
                    continue;
                }
            };
            if is_ddl(&normalized.template) {
                self.note(place, "pkg-sql-ddl", "a change of the schema: run it with the owner's credentials, never through the relay");
                continue;
            }
            if let Some((_, what)) = hard_rule(&normalized.template) {
                self.note(place, "pkg-sql-never", format!("not taken: {what} is never run for a visitor; the code of the site itself may use it"));
                continue;
            }
            if normalized.slots.iter().any(|slot| matches!(slot, Slot::List(_))) {
                self.note(place, "pkg-sql-list", "a list of values written in the text (IN (1, 2)): write one ? for each value, or leave it to the text mode");
                continue;
            }
            let rules: Vec<Rule> = normalized.slots.iter().map(|slot| if let Slot::One(value) = slot { Rule::Fixed(value.clone()) } else { Rule::Client }).collect();
            match self.by_template.get(&normalized.template) {
                Some(&at) => {
                    let entry = &mut self.entries[at];
                    for (known, new) in entry.rules.iter_mut().zip(&rules) {
                        if known != new {
                            *known = Rule::Client;
                        }
                    }
                    self.places[at].push(place);
                }
                None => {
                    let id = statement_id(&normalized.template);
                    let handle = match handle_of(&self.site_key, &id) {
                        Ok(handle) => handle,
                        Err(error) => {
                            self.note(place, "pkg-sql-handle", error);
                            continue;
                        }
                    };
                    self.by_template.insert(normalized.template.clone(), self.entries.len());
                    self.entries.push(Entry {
                        id,
                        handle,
                        name: name_of(path, site.line),
                        alias: self.alias.clone(),
                        kind: Kind::guess(&normalized.template),
                        template: normalized.template.clone(),
                        rules,
                        gives: None,
                        origin: format!("rewrite {place}"),
                    });
                    self.places.push(vec![place]);
                }
            }
            let span = (tokens[token].start, tokens[token].end);
            self.proposals.push(Proposal { path: path.to_string(), span, template: normalized.template, slots: normalized.slots, names });
        }
    }

    /// The call text of one proposal, with the entry as it is after the first pass.
    fn call_of(&self, proposal: &Proposal) -> Result<String, String> {
        let at = *self.by_template.get(&proposal.template).ok_or("the statement is not in the list")?;
        let entry = &self.entries[at];
        let mut names = proposal.names.iter();
        let mut marks = Vec::new();
        for (rule, slot) in entry.rules.iter().zip(&proposal.slots) {
            if rule.is_fixed() {
                continue;
            }
            marks.push(match slot {
                Slot::Param => names.next().map_or_else(|| "?".to_string(), |name| format!(":{name}")),
                Slot::One(value) => sql_literal(value).ok_or("a written value with a quote or a backslash, which another site of the same statement leaves to the client")?,
                Slot::List(_) => return Err("a list".to_string()),
            });
        }
        Ok(format!("'{CALL_PREFIX}{}({})'", entry.handle, marks.join(", ")))
    }

    /// The second pass: the file with each of its sites rewritten; `None` when it has none.
    pub fn rewrite(&mut self, path: &str, source: &[u8]) -> Option<Vec<u8>> {
        let mut mine: Vec<Proposal> = self.proposals.iter().filter(|proposal| proposal.path == path).cloned().collect();
        if mine.is_empty() {
            return None;
        }
        mine.sort_by_key(|proposal| proposal.span.0);
        mine.dedup_by_key(|proposal| proposal.span);
        let mut out = Vec::with_capacity(source.len());
        let mut at = 0;
        for proposal in &mine {
            match self.call_of(proposal) {
                Ok(call) if proposal.span.0 >= at => {
                    out.extend_from_slice(&source[at..proposal.span.0]);
                    out.extend_from_slice(call.as_bytes());
                    at = proposal.span.1;
                }
                Ok(_) => {}
                Err(why) => {
                    let line = source[..proposal.span.0].iter().filter(|&&byte| byte == b'\n').count() + 1;
                    self.note(format!("{path}:{line}"), "pkg-sql-rewrite", format!("not rewritten: {why}"));
                }
            }
        }
        out.extend_from_slice(&source[at..]);
        Some(out)
    }
}

#[cfg(test)]
#[path = "rewrite_test.rs"]
mod tests;
