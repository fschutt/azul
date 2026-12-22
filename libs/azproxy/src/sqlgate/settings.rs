//! Tables that hold the settings, the sessions and the accounts of a site: what a visitor may not read out of them, whoever approves it.
//!
//! WordPress, Drupal, Joomla, phpBB and most systems like them keep all settings in one table, a name and a value in each row: the password of
//! the mail server, the keys of a payment provider, the salts. Their first query of every page reads that table whole. The relay hides columns
//! by their names (`secret_columns`) and no rows, so one approved `SELECT option_name, option_value FROM wp_options` would give all of it to
//! everybody. So a statement of such a table is refused where all statements pass: when a person approves it, when a package brings it, and
//! when a server loads its list ([`crate::relay::store::sort_entries`]). It does not run, also when an older program has approved it.
//!
//! The rule looks for names and refuses in doubt. A site of one's own that has a table `product_options` names the columns it wants; a table
//! that everybody may read is reached through a view with another name. What it cannot see is a view or a table that says nothing of itself
//! in its name: there the person who approves is the only judge, and [`shown`] says which columns he gives away.

use super::{
    allowlist::Kind,
    resultcache::{tables_of, Tables},
    tokens::{tokens, Token},
};

/// Parts of a name that say that a table holds settings.
static SETTINGS: [&str; 4] = ["OPTION", "CONFIG", "SETTING", "PREFERENCE"];
/// The ends of the names of other tables with settings, or with what stands for a person: a name with a prefix (`wp_usermeta`) counts too.
static OTHERS: [&str; 21] = [
    "VARIABLE", "VARIABLES", "EXTENSION", "EXTENSIONS", "KEY_VALUE", "KEY_VALUE_EXPIRE", "USERMETA", "SITEMETA", "USERS_DATA", "USER_PROFILES", "DATASTORE", "SIGNUPS", "CREDENTIALS", "SECRETS", "TOKENS", "TOKEN", "API_KEYS", "SESSION",
    "SESSIONS", "SESSIONS_KEYS", "USER_KEYS",
];
/// The columns of these tables that hold what nobody else may read.
static VALUES: [&str; 26] = [
    "VALUE", "VALUES_JSON", "OPTION_VALUE", "CONFIG_VALUE", "CONFIGURATION_VALUE", "SETTING_VALUE", "META_VALUE", "PROFILE_VALUE", "SESSION_VALUE", "DATA", "SESSION_DATA", "PARAMS", "CUSTOM_DATA", "MANIFEST_CACHE", "META", "SESSION", "SID", "SSID",
    "SESSION_ID", "SESSION_KEY", "KEY_ID", "TOKEN", "OAUTH_TOKEN", "SERIES", "CONSUMER_SECRET", "ACTIVATION_KEY",
];
/// The columns with the password of an account, or with what is as good as one. No statement of a visitor names one, not even to compare with it
/// (each answer would be a guess that costs nothing), and not to write it: signing in and up is for the server.
static PASSWORDS: [&str; 13] = [
    "USER_PASS", "USER_ACTIVATION_KEY", "USER_PASSWORD", "USER_ACTKEY", "USER_FORM_SALT", "OTPKEY", "OTEP", "PASSWORD", "PASSWORD_HASH", "PASS_HASH", "PASSWD", "PASSWORT", "SESSION_TOKENS",
];
/// As [`PASSWORDS`], in a table of accounts only: elsewhere these are words like others (the pass over a mountain).
static PASSWORDS_OF_ACCOUNTS: [&str; 4] = ["PASS", "PWD", "PW", "ACTIVATION"];
/// The ends of the names of tables of accounts.
static ACCOUNTS: [&str; 10] = ["USERS", "USER", "USERS_FIELD_DATA", "USERS_FIELD_REVISION", "ACCOUNTS", "ACCOUNT", "MEMBERS", "MEMBER", "CUSTOMERS", "CUSTOMER"];

/// The columns that the relay takes out of every answer, also of a `SELECT *`, whatever its settings say.
pub static ALWAYS_HIDDEN: [&str; 12] = ["user_pass", "user_activation_key", "user_password", "user_actkey", "user_form_salt", "otpkey", "otep", "pass", "password", "password_hash", "pass_hash", "session_tokens"];

/// Whether `name` is one of `ends`, or one of them after a prefix (`wp_users`).
fn ends_as(name: &str, ends: &[&str]) -> bool {
    ends.iter().any(|end| name == *end || name.strip_suffix(end).is_some_and(|before| before.ends_with('_')))
}

/// Whether `name`, in upper case, is the one of a table with settings, sessions or tokens.
fn is_private(name: &str) -> bool {
    SETTINGS.iter().any(|part| name.contains(part)) || ends_as(name, &OTHERS) || name.starts_with("CACHE") || name.contains("_CACHE")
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

/// Why no visitor may run `template`, a text of [`super::normalize::normalize`]: it reads what a site keeps for itself, or writes it. `None` for
/// every other statement.
#[must_use]
pub fn private(template: &str) -> Option<String> {
    let tokens = tokens(template);
    let words = || tokens.iter().filter_map(|token| if let Token::Word { text, .. } = token { Some(text.as_str()) } else { None });
    let of_accounts = words().any(|word| ends_as(word, &ACCOUNTS));
    if let Some(column) = words().find(|word| PASSWORDS.contains(word) || of_accounts && PASSWORDS_OF_ACCOUNTS.contains(word)) {
        return Some(format!("it names {}, the password of an account or what is as good as one", column.to_ascii_lowercase()));
    }
    let table = private_table(template, &tokens)?;
    let because = |what: String| Some(format!("{} is a table with settings or sessions by its name, and {what}: every visitor could read passwords and keys that are kept there. Name the columns that everybody may see, or read them through a view with another name", table.to_ascii_lowercase()));
    // Rules for who may write do not help here: a setting changes the site for everybody.
    if Kind::guess(template) != Kind::Read && SETTINGS.iter().any(|part| table.contains(part)) {
        return because("the statement writes it".to_string());
    }
    if has_star(template) || words().any(|word| word == "TABLE") {
        return because("the statement takes all its columns".to_string());
    }
    if let Some(column) = words().find(|word| VALUES.contains(word) && *word != table) {
        return because(format!("the statement names its column {}", column.to_ascii_lowercase()));
    }
    // An insert without a list of columns says nothing of them.
    if Kind::guess(template) != Kind::Read && !tokens.contains(&Token::Open) && words().any(|word| word == "INSERT" || word == "REPLACE") {
        return because("the statement does not name its columns".to_string());
    }
    None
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
