//! Tables that hold the settings, the sessions and the accounts of a site: what a visitor may not read out of them, whoever approves it.
//!
//! WordPress, Drupal, Joomla, phpBB and most systems like them keep all settings in one table, a name and a value in each row: the password of
//! the mail server, the keys of a payment provider, the salts. Their first query of every page reads that table whole, so one approved
//! `SELECT option_name, option_value FROM wp_options` would give all of it to everybody. The relay hides columns and no rows.
//!
//! So a statement that touches such a table is refused where all statements pass: when a person approves it, when a package brings it, and when a
//! server loads its list ([`crate::relay::store::sort_entries`]); it does not run either when an older program has approved it. The same holds for
//! a statement that names a column with a password or a key ([`is_secret_column`]), and such a column leaves with no answer of a `SELECT *`.
//!
//! The rules look at names and refuse in doubt. What everybody may read of a table with such a name is read through a view with another one. A
//! table that says nothing of itself in its name is not seen: there the person who approves is the only judge, and [`shown`] says which columns he
//! gives away.

use super::{
    allowlist::Kind,
    resultcache::{tables_of, Tables},
    tokens::{tokens, Token},
};

/// Parts of a name that say that a table holds settings.
static SETTINGS: [&str; 4] = ["OPTION", "CONFIG", "SETTING", "PREFERENCE"];
/// The ends of the names of other tables with settings, or with what stands for a person: a name with a prefix (`wp_signups`) counts too.
static OTHERS: [&str; 21] = [
    "VARIABLE", "VARIABLES", "EXTENSION", "EXTENSIONS", "KEY_VALUE", "KEY_VALUE_EXPIRE", "TEMPLATE_STYLES", "UPDATE_SITES", "WATCHDOG", "USERS_DATA", "USER_PROFILES", "DATASTORE", "SIGNUPS", "CREDENTIALS", "SECRETS", "API_KEYS", "SESSION", "SESSIONS",
    "SESSIONS_KEYS", "USER_KEYS", "REGISTRY",
];
/// Parts of the name of a column with a password, or with what is as good as one.
static SECRET_PARTS: [&str; 16] = ["PASSW", "PASS_HASH", "PWD", "KENNWORT", "SALT", "SECRET", "TOKEN", "API_KEY", "APIKEY", "PRIVATE_KEY", "ACTKEY", "LOGINKEY", "LOGIN_KEY", "ACTIVATION", "OTPKEY", "OTEP"];
/// The ends of such a name (`user_pass`).
static SECRET_ENDS: [&str; 2] = ["PASS", "PW"];

/// Whether `name` is one of `ends`, or one of them after a prefix (`wp_users`).
fn ends_as(name: &str, ends: &[&str]) -> bool {
    ends.iter().any(|end| name == *end || name.strip_suffix(end).is_some_and(|before| before.ends_with('_')))
}

/// Whether a column holds a password or a key by its name, in any case. No answer to a visitor has it, whatever the settings of the site say, and
/// no statement names it: not to compare with it either (each answer would be a guess that costs nothing), and not to write it, for signing in and
/// up is for the server.
#[must_use]
pub fn is_secret_column(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    SECRET_PARTS.iter().any(|part| name.contains(part)) || ends_as(&name, &SECRET_ENDS)
}

/// Whether `name`, in upper case, is the one of a table with settings, sessions or tokens.
fn is_private(name: &str) -> bool {
    // `wp_postmeta`, `wp_usermeta`: what plugins note at a post or a person. `jos_modules` has settings, the `modules` of a school have none.
    let with_prefix = name.len() > 4 && name.ends_with("META") || name.ends_with("_MODULES");
    SETTINGS.iter().any(|part| name.contains(part)) || ends_as(name, &OTHERS) || with_prefix || name.starts_with("CACHE") || name.contains("_CACHE")
}

/// Whether `template` asks for all columns: a star that is neither the one of `COUNT(*)` nor in a name.
fn has_star(template: &str) -> bool {
    let mut before: Vec<char> = Vec::with_capacity(template.len());
    let mut quote = None;
    for c in template.chars() {
        match quote {
            Some(end) if c == end => quote = None,
            Some(_) => continue,
            None if matches!(c, '`' | '"') => quote = Some(c),
            None if c == '[' => quote = Some(']'),
            None if c == '*' => {
                let text: String = before.iter().collect::<String>().to_ascii_uppercase();
                if !text.strip_suffix('(').is_some_and(|text| text.ends_with("COUNT")) {
                    return true;
                }
            }
            None => {}
        }
        if !c.is_whitespace() {
            before.push(c);
        }
    }
    false
}

/// Why no visitor may run `template`, a text of [`super::normalize::normalize`]: it touches what a site keeps for itself. `None` for every other
/// statement.
#[must_use]
pub fn private(template: &str) -> Option<String> {
    refused(template, true)
}

/// [`private`] for a statement with rules for its rows ([`super::gives`]): what it reads of a table with settings are the rows that the owner has
/// named, so the table itself is no reason.
#[must_use]
pub fn private_with_rules(template: &str) -> Option<String> {
    refused(template, false)
}

fn refused(template: &str, by_table: bool) -> Option<String> {
    const VIEW: &str = "Read what everybody may see through a view with another name";
    let tokens = tokens(template);
    let words = || tokens.iter().filter_map(|token| if let Token::Word { text, .. } = token { Some(text.as_str()) } else { None });
    if let Some(name) = words().find(|word| is_secret_column(word)) {
        return Some(format!("it names {}, a password or a key by its name. {VIEW}", name.to_ascii_lowercase()));
    }
    if let Some(table) = private_table(template, &tokens).filter(|_| by_table) {
        return Some(format!("{} is a table with settings or sessions by its name, and every visitor could read the passwords and keys that are kept there. {VIEW}", table.to_ascii_lowercase()));
    }
    // The columns of a second SELECT come under the names of the first one, a WITH may name them anew, and an INSERT writes them into others: the
    // password of an account would leave under a name that says nothing.
    let every = |part: &str| has_star(part) || words().any(|word| word == "TABLE");
    let renames = words().any(|word| matches!(word, "UNION" | "WITH" | "INTERSECT" | "EXCEPT")) || Kind::guess(template) != Kind::Read;
    if renames && every(template) || second_select(template).is_some_and(every) {
        return Some("it takes all columns of a table and can give them other names, the one of a password too: name the columns".to_string());
    }
    None
}

/// The text from the second `SELECT` on.
fn second_select(template: &str) -> Option<&str> {
    let upper = template.to_ascii_uppercase();
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '`' | '"' | '.');
    let starts = upper.match_indices("SELECT").map(|(at, _)| at).filter(|at| !upper[..*at].ends_with(in_name) && !upper[at + "SELECT".len()..].starts_with(in_name));
    starts.skip(1).map(|at| &template[at..]).next()
}

/// The first table of the statement that is one of [`is_private`], in upper case. A statement whose tables cannot be told is judged by all its
/// words.
fn private_table(template: &str, tokens: &[Token]) -> Option<String> {
    let behind = |at: usize| at.checked_sub(1).and_then(|at| tokens.get(at)).is_some_and(|before| before.is(&["FROM", "JOIN", "STRAIGHT_JOIN", "INTO", "UPDATE", "TABLE", "USING", "IGNORE", "REPLACE", "INSERT"]));
    let known = match tables_of(template) {
        Tables::Known(names) => names.into_iter().map(|name| name.to_ascii_uppercase()).find(|name| is_private(name)),
        Tables::Unknown => tokens.iter().find_map(|token| if let Token::Word { text, .. } = token { is_private(text).then(|| text.clone()) } else { None }),
    };
    known.or_else(|| tokens.iter().enumerate().find_map(|(at, token)| if let Token::Word { text, .. } = token { (behind(at) && is_private(text)).then(|| text.clone()) } else { None }))
}

/// What a statement shows to whoever may run it, for the person who approves it: the list behind `SELECT`, cut after 300 characters.
#[must_use]
pub fn shown(template: &str) -> String {
    let upper = template.to_ascii_uppercase();
    let Some(start) = upper.find("SELECT ").map(|at| at + "SELECT ".len()) else { return format!("no columns ({})", Kind::guess(template).word()) };
    let end = upper[start..].find(" FROM ").map_or(template.len(), |at| start + at);
    let list = template[start..end].trim();
    let stars = if has_star(list) { "ALL columns: " } else { "" };
    let cut: String = list.chars().take(300).collect();
    format!("{stars}{cut}{}", if cut.len() < list.len() { " ..." } else { "" })
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;
