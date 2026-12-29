//! Reads a filter file. It lists the statements of an app that a visitor's browser may run, and for each table the rows and columns that are public.
//! Everything that is special to one app, such as the names of WordPress's settings, is in its filter file.
//!
//! ```json
//! { "format": "azproxy-reads-1",
//!   "tables": { "{prefix}posts": { "columns": ["id", "title"], "rows": "state = 'live'" } },
//!   "statements": [ { "name": "post", "sql": "SELECT * FROM {prefix}posts WHERE id = ?", "rows": "one" } ] }
//! ```
//!
//! `{prefix}` and other words like it stand for what differs from site to site ([`entries`]). In `sql` a `?` is a value of the visitor and `(?+)` a list of them, `values` says
//! for a place which ones he may give, and every value that is written out is fixed. The rules themselves are in [`crate::sqlgate::gives`].

use std::{collections::BTreeMap, sync::Arc};

use serde_json::{json, Map, Value as Json};

use crate::sqlgate::{
    allowlist::{handle_of, statement_id, Entry, Kind, Rule},
    classify::hard_rule,
    gives::{lists, Gives},
    normalize::{normalize, Dialect, Limits, Slot, Value},
    resultcache::places,
    settings::private_with_rules,
    tokens::placed_by_the_gate,
};

/// The word that says what the file is.
pub const FORMAT: &str = "azproxy-reads-1";
/// The most bytes of a file.
pub const MOST_BYTES: usize = 4 * 1024 * 1024;

/// The approved statements that a filter file stands for. `words` are the ones of the site for `{prefix}` and the like.
///
/// # Errors
///
/// A sentence for a file that is none or has a word that is not in `words`, and for a statement that no visitor may run or that reads a table without a rule.
pub fn entries(text: &str, words: &BTreeMap<String, String>, dialect: Dialect, site_key: &[u8]) -> Result<Vec<Entry>, String> {
    if text.len() > MOST_BYTES {
        return Err(format!("the file with the reads is over {MOST_BYTES} bytes"));
    }
    let file: Json = serde_json::from_str(&filled(text, words)?).map_err(|error| format!("the file with the reads is no JSON: {error}"))?;
    let known = |map: &Map<String, Json>, names: &[&str], what: &str| match map.keys().find(|key| !names.contains(&key.as_str())) {
        Some(key) => Err(format!("{what} has {key:?}, which is not known")),
        None => Ok(()),
    };
    let map = file.as_object().filter(|map| map.get("format").and_then(Json::as_str) == Some(FORMAT)).ok_or_else(|| format!("the file with the reads does not say \"format\": {FORMAT:?}"))?;
    known(map, &["format", "tables", "statements"], "the file with the reads")?;
    let (Some(Json::Object(tables)), Some(Json::Array(statements))) = (map.get("tables"), map.get("statements")) else {
        return Err("the file with the reads has no \"tables\" or no \"statements\"".to_string());
    };
    let mut out: Vec<Entry> = Vec::with_capacity(statements.len());
    for statement in statements {
        let name = statement["name"].as_str().filter(|name| !name.is_empty()).ok_or("a statement of the file has no \"name\"")?;
        let entry = statement
            .as_object()
            .ok_or_else(|| "is no object".to_string())
            .and_then(|map| known(map, &["name", "sql", "rows", "values"], "it").and_then(|()| entry(name, map, tables, dialect, site_key)))
            .map_err(|why| format!("the statement {name}: {why}"))?;
        if let Some(same) = out.iter().find(|one| one.id == entry.id || one.name == entry.name) {
            return Err(format!("the statement {name} has the name or the text of {}: make one of them, with a ? where they differ", same.name));
        }
        out.push(entry);
    }
    Ok(out)
}

/// `text` with the word of the site for each `{name}`. A word is of letters, digits, `_` and `-`, so it changes nothing else.
fn filled(text: &str, words: &BTreeMap<String, String>) -> Result<String, String> {
    if let Some((name, word)) = words.iter().find(|(_, word)| word.len() > 64 || !word.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))) {
        return Err(format!("the word {word:?} for {name} is of up to 64 letters, digits, _ and -"));
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        let inside = &rest[at + 1..];
        let size = inside.bytes().take_while(u8::is_ascii_lowercase).count();
        out.push_str(&rest[..at]);
        if size > 0 && inside[size..].starts_with('}') {
            let name = &inside[..size];
            out.push_str(words.get(name).ok_or_else(|| format!("the file with the reads needs a word for {name}: --set {name}=WORD"))?);
            rest = &inside[size + 1..];
        } else {
            out.push('{');
            rest = inside;
        }
    }
    out.push_str(rest);
    Ok(out)
}

fn entry(name: &str, statement: &Map<String, Json>, tables: &Map<String, Json>, dialect: Dialect, site_key: &[u8]) -> Result<Entry, String> {
    let sql = statement.get("sql").and_then(Json::as_str).ok_or("it has no \"sql\"")?;
    let normalized = normalize(sql.trim(), dialect, Limits::default()).map_err(|refusal| refusal.to_string())?;
    let template = normalized.template;
    if Kind::guess(&template) != Kind::Read {
        return Err("it is no read".to_string());
    }
    if let Some((_, what)) = hard_rule(&template) {
        return Err(format!("no visitor may run {what}"));
    }
    if let Some(what) = private_with_rules(&template) {
        return Err(what);
    }
    let gives = Gives::read(&rules_for(&template, statement.get("rows"), tables)?, &template, dialect)?;
    let mut rules: Vec<Rule> = Vec::with_capacity(normalized.slots.len());
    for (slot, is_list) in normalized.slots.iter().zip(lists(&template)) {
        rules.push(match slot {
            Slot::One(value) => Rule::Fixed(value.clone()),
            Slot::List(values) => Rule::FixedList(values.clone()),
            Slot::Param if is_list => Rule::List,
            Slot::Param => Rule::Client,
        });
    }
    for (slot, values) in statement.get("values").map_or(Ok(None), |values| values.as_object().map(Some).ok_or("its \"values\" is no object"))?.into_iter().flatten() {
        let rule = slot.parse::<usize>().ok().and_then(|slot| slot.checked_sub(1)).and_then(|slot| rules.get_mut(slot)).ok_or_else(|| format!("it has no value {slot}"))?;
        let values = values.as_array().filter(|values| !values.is_empty()).ok_or_else(|| format!("the values {slot} are no list"))?;
        let values = values.iter().map(value_of).collect::<Option<Vec<Value>>>().ok_or_else(|| format!("the values {slot} are texts and whole numbers"))?;
        *rule = match rule {
            Rule::Client => Rule::OneOf(values),
            Rule::List => Rule::ListOf(values),
            _ => return Err(format!("the value {slot} is written out already")),
        };
    }
    let id = statement_id(&template);
    let handle = handle_of(site_key, &id)?;
    Ok(Entry { id, handle, name: name.to_string(), alias: "main".to_string(), kind: Kind::Read, template, rules, gives: Some(Arc::new(gives)), origin: "filter".to_string() })
}

fn value_of(value: &Json) -> Option<Value> {
    match value {
        Json::String(text) => Some(Value::Bytes(text.clone().into_bytes())),
        other => other.as_i64().map(Value::Int),
    }
}

/// The rules of the tables that `template` reads, as an entry keeps them.
fn rules_for(template: &str, rows: Option<&Json>, tables: &Map<String, Json>) -> Result<String, String> {
    let read = placed_by_the_gate(template);
    let words: Vec<_> = read.iter().map(|(token, _)| token.clone()).collect();
    let mut names: Vec<&str> = Vec::new();
    for place in places(&words).ok_or("it cannot be told which tables it reads")? {
        let name = template[read[place.at].1.clone()].trim_matches(['`', '"', '[', ']']);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let mut rule = tables.get(name).and_then(Json::as_object).cloned().ok_or_else(|| format!("{name} has no rule for its rows"))?;
        if rule.insert("name".to_string(), json!(name)).is_some() {
            return Err(format!("the rule of {name} has a \"name\""));
        }
        out.push(Json::Object(rule));
    }
    Ok(json!({ "tables": out, "rows": rows.cloned().unwrap_or_else(|| json!("any")) }).to_string())
}

#[cfg(test)]
#[path = "filter_test.rs"]
mod tests;
