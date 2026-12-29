//! Which functions of a site have to stay on the server and are called by code that runs in the browser: the entries that `azproxy package`
//! proposes for `server_functions` (DESIGN 3B.1). Each has the reason with its place. A proposal is a first draft for a person: the types come
//! from the declaration of the function, and what cannot be told is written wide, for the person to narrow.
//!
//! A function has to stay for one of four reasons, each of which stands in its own body: it asks for a secret of the site, it speaks with
//! another server or sends mail, it uses the kit of a payment or mail service, or it writes to a table of orders, payments or money. A
//! function that only calls such a function stays as well, and the outermost one is proposed: the one that a page calls.

use std::collections::{BTreeMap, BTreeSet};

use azlin_sdt::sitemeta_web::{Code, ServerFunction};
use serde_json::{json, Map, Value};

use super::{
    outline::{Func, Outline},
    phpscan::{lex, looks_like_sql, Tok},
};

/// Calls that speak with another server or send mail.
static SPEAKS: &[&str] = &["curl_init", "curl_exec", "curl_multi_exec", "fsockopen", "pfsockopen", "stream_socket_client", "mail", "mb_send_mail", "wp_mail", "wp_remote_get", "wp_remote_post", "wp_remote_request", "wp_safe_remote_post", "wp_safe_remote_get"];
/// Classes of kits for payments and mail, by the start of their name with the namespace, and the host that the kit speaks with.
static KITS: &[(&str, &str)] = &[("stripe\\", "https://api.stripe.com"), ("paypal\\", "https://api-m.paypal.com"), ("paypalcheckoutsdk\\", "https://api-m.paypal.com"), ("braintree\\", "https://api.braintreegateway.com"), ("mollie\\", "https://api.mollie.com"), ("phpmailer", ""), ("swift_", ""), ("symfony\\component\\mailer\\", ""), ("twilio\\", "https://api.twilio.com")];
/// Parts of the names of tables that hold orders and money.
static MONEY: &[&str] = &["order", "payment", "invoice", "refund", "credit", "balance", "coupon", "subscription", "transaction"];
/// Parts of the names of fields that a visitor must not choose; the check of `azproxy.json` refuses them as input.
static SERVER_WORDS: &[&str] = &["price", "total", "amount", "sum", "discount", "paid", "role", "admin", "balance", "credit"];
/// The most entries that are proposed at once.
const MOST: usize = 64;

/// An entry for `server_functions`.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub name: String,
    /// The reason, with its place.
    pub because: String,
    /// The entry as it is written into the file.
    pub row: Value,
}

struct Site<'a> {
    path: &'a str,
    source: &'a [u8],
    outline: Outline,
}

/// The strings in the body of a function, with their lines.
fn strings(source: &[u8], function: &Func) -> Vec<(usize, String)> {
    let body = source.get(function.body.0..function.body.1).unwrap_or(&[]);
    let mut code = b"<?php ".to_vec();
    code.extend_from_slice(body);
    lex(&code, false).tokens.into_iter().filter_map(|token| if let Tok::Str(Some(text)) = token.tok { Some((function.line + token.line.saturating_sub(1), text)) } else { None }).collect()
}

/// Why a function has to stay on the server by its own body.
fn reason(site: &Site<'_>, function: &Func, secrets: &[String]) -> Option<String> {
    let uses = site.outline.uses_of(function);
    let place = |line: usize| format!("{}:{line}", site.path);
    let strings = strings(site.source, function);
    if let Some((line, name)) = strings.iter().find(|(_, text)| secrets.contains(text)) {
        return Some(format!("it asks for the secret {name} ({})", place(*line)));
    }
    if let Some((kit, _)) = uses.full.iter().find_map(|name| KITS.iter().find(|(kit, _)| name.starts_with(kit)).map(|_| (name.clone(), ()))) {
        return Some(format!("it uses {kit} ({})", place(function.line)));
    }
    if let Some(call) = SPEAKS.iter().find(|call| uses.functions.contains(**call)) {
        return Some(format!("it calls {call} ({})", place(function.line)));
    }
    strings.iter().find_map(|(line, text)| {
        let first = text.trim_start().split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_ascii_uppercase();
        let writes = looks_like_sql(text) && ["INSERT", "UPDATE", "DELETE", "REPLACE"].contains(&first.as_str());
        // The name of the table is the word after INTO, UPDATE or FROM.
        let words: Vec<String> = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|word| !word.is_empty()).map(str::to_ascii_lowercase).collect();
        let table = words.iter().position(|word| word == "into" || word == "update" || word == "from").and_then(|at| words.get(at + 1))?;
        (writes && MONEY.iter().any(|word| table.contains(word))).then(|| format!("it writes to the table {table} ({})", place(*line)))
    })
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (at, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() && at > 0 && !out.ends_with('_') {
            out.push('_');
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c.to_ascii_lowercase());
        }
    }
    out.trim_matches('_').chars().take(28).collect()
}

fn name_of(function: &Func) -> String {
    let own = snake(function.name.rsplit('\\').next().unwrap_or(&function.name));
    function.class.as_ref().map_or_else(|| own.clone(), |class| format!("{}.{own}", snake(class.rsplit('\\').next().unwrap_or(class))))
}

/// The keys of the list that the function returns, when it is written out: `return ['redirect' => ..., 'id' => ...];`.
fn returned(source: &[u8], function: &Func) -> Vec<String> {
    let mut code = b"<?php ".to_vec();
    code.extend_from_slice(source.get(function.body.0..function.body.1).unwrap_or(&[]));
    let tokens = lex(&code, false).tokens;
    let mut keys = Vec::new();
    for at in 0..tokens.len() {
        if !matches!(&tokens[at].tok, Tok::Ident(word) if word.eq_ignore_ascii_case("return")) || tokens.get(at + 1).is_none_or(|next| next.tok != Tok::Op("[")) {
            continue;
        }
        let mut depth = 0usize;
        for index in at + 1..tokens.len() {
            match &tokens[index].tok {
                Tok::Op("[" | "(" | "{") => depth += 1,
                Tok::Op("]" | ")" | "}") => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Str(Some(key)) if depth == 1 && tokens.get(index + 1).is_some_and(|next| next.tok == Tok::Op("=>")) && !keys.contains(key) => keys.push(key.clone()),
                _ => {}
            }
        }
    }
    keys.retain(|key| key.len() <= 64 && key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    keys
}

fn type_of(kind: &str) -> Option<&'static str> {
    match kind {
        "int" | "integer" => Some("int"),
        "float" | "double" => Some("float"),
        "bool" | "boolean" | "true" | "false" => Some("bool"),
        "string" => Some("str(256)"),
        _ => None,
    }
}

/// The entry for one function.
fn row(site: &Site<'_>, function: &Func, name: &str, because: &str, hosts: &BTreeSet<String>) -> Value {
    let mut input = Map::new();
    let mut bind = Map::new();
    let mut left = Vec::new();
    for param in &function.params {
        let words = snake(&param.name);
        if words == "user_id" {
            bind.insert(param.name.clone(), json!("token.sub"));
        } else if words.split('_').any(|word| SERVER_WORDS.contains(&word)) {
            left.push(format!("${}", param.name));
        } else {
            input.insert(param.name.clone(), json!(format!("{}{}", type_of(&param.kind).unwrap_or("str(256)"), if param.optional { "?" } else { "" })));
        }
    }
    let output = match type_of(&function.returns) {
        Some(kind) => json!({ "value": kind }),
        None => Value::Object(returned(site.source, function).into_iter().map(|key| (key, json!("str(1024)"))).collect()),
    };
    let mut why = because.to_string();
    if !left.is_empty() {
        why.push_str(&format!("; a visitor must not choose {}: the function has to compute it", left.join(", ")));
    }
    let mut row = json!({ "name": name, "code": function.full_name(), "who": ["user"], "input": input });
    if !bind.is_empty() {
        row["bind"] = Value::Object(bind);
    }
    row["output"] = output;
    if !hosts.is_empty() {
        row["reach"] = json!(hosts);
    }
    row["proposed"] = json!(why);
    row
}

/// The hosts that a function speaks with, as far as they stand in its code.
fn hosts(site: &Site<'_>, function: &Func) -> BTreeSet<String> {
    let written = strings(site.source, function).into_iter().filter_map(|(_, text)| {
        let host = text.strip_prefix("https://")?.split(['/', '?', '#']).next()?.to_ascii_lowercase();
        (host.contains('.') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:".contains(&b))).then(|| format!("https://{host}"))
    });
    let uses = site.outline.uses_of(function);
    let kits = uses.full.iter().filter_map(|name| KITS.iter().find(|(kit, _)| name.starts_with(kit))).map(|(_, host)| (*host).to_string()).filter(|host| !host.is_empty());
    written.chain(kits).collect()
}

/// The functions that have to stay on the server, are called by code of the browser and are not in `known`.
#[must_use]
pub fn propose(files: &BTreeMap<String, Vec<u8>>, known: &[ServerFunction], secrets: &[String]) -> Vec<Proposal> {
    let sites: Vec<Site<'_>> = files.iter().filter(|(path, _)| !path.starts_with("vendor/") && !path.contains("/vendor/")).map(|(path, source)| Site { path, source, outline: Outline::read(source) }).collect();
    let listed = |function: &Func| {
        known.iter().any(|entry| match &entry.code {
            Code::Method { class, method } => function.class.as_ref().is_some_and(|have| have.eq_ignore_ascii_case(class)) && function.name.eq_ignore_ascii_case(method),
            Code::Function(name) => function.class.is_none() && function.name.eq_ignore_ascii_case(name),
            // Its code is in no PHP file.
            Code::Module { .. } => false,
        })
    };
    // Every function by its place, with what makes it stay: its own body first, then a call of one that stays.
    let mut stays: BTreeMap<(usize, usize), (String, BTreeSet<String>)> = BTreeMap::new();
    let mut names: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    for (file, site) in sites.iter().enumerate() {
        for (at, function) in site.outline.functions.iter().enumerate() {
            names.entry(function.short()).or_default().push((file, at));
            if let Some(why) = reason(site, function, secrets) {
                stays.insert((file, at), (why, hosts(site, function)));
            }
        }
    }
    loop {
        let mut more = Vec::new();
        for (file, site) in sites.iter().enumerate() {
            for (at, function) in site.outline.functions.iter().enumerate().filter(|(at, _)| !stays.contains_key(&(file, *at))) {
                let calls = site.outline.uses_of(function).functions;
                // A name that two functions have says nothing about which one is called: then the caller is left alone.
                let found = calls.iter().filter_map(|name| names.get(name).filter(|places| places.len() == 1).and_then(|places| stays.get(&places[0])).map(|stay| (name, stay))).next();
                if let Some((name, (why, hosts))) = found {
                    more.push(((file, at), (format!("it calls {name}, and {why}"), hosts.clone())));
                }
            }
        }
        if more.is_empty() {
            break;
        }
        stays.extend(more);
    }
    // What the browser's code calls: everything outside of the functions that stay or are in the list.
    let mut called: BTreeSet<String> = BTreeSet::new();
    for (file, site) in sites.iter().enumerate() {
        let out: BTreeSet<(usize, usize)> = site.outline.functions.iter().enumerate().filter(|(at, function)| stays.contains_key(&(file, *at)) || listed(function)).map(|(_, function)| function.body).collect();
        called.extend(site.outline.uses_without(&|function| out.contains(&function.body)).functions);
    }
    let mut out: Vec<Proposal> = Vec::new();
    for ((file, at), (because, hosts)) in &stays {
        let site = &sites[*file];
        let function = &site.outline.functions[*at];
        if listed(function) || !called.contains(&function.short()) || function.name.starts_with("__") || out.len() >= MOST {
            continue;
        }
        let mut name = name_of(function);
        if out.iter().any(|before| before.name == name) || known.iter().any(|entry| entry.name == name) {
            name.push_str(&format!("_{}", function.line));
        }
        out.push(Proposal { row: row(site, function, &name, because, hosts), name, because: because.clone() });
    }
    out
}

#[cfg(test)]
#[path = "propose_test.rs"]
mod tests;
