//! The pages of an app where somebody signs in, works or sets it up, and the addresses where programs talk to each other: known by the words that such
//! addresses have, whatever the app is.
//!
//! It is a guess, and each caller takes the careful side of it: a page that is taken for one of these by mistake is made by the app each time, or a text
//! that somebody typed is not shown again.

/// What an address is for, when it is not for visitors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backstage {
    /// Somebody signs in or out, or gets a new password.
    SignIn,
    /// Somebody works on the site.
    Work,
    /// Programs talk to each other, or a job is started.
    Programs,
    /// An app that takes itself for a new one is set up.
    Setup,
}

/// The words, in small letters. One with a mark in it (`sign-in`, `xml-rpc`) is found too.
static WORDS: [(Backstage, &[&str]); 4] = [
    (Backstage::SignIn, &["auth", "login", "logon", "logout", "oauth", "password", "register", "saml", "signin", "signout", "signup", "sso"]),
    (Backstage::Work, &["admin", "administrator", "backend"]),
    (Backstage::Programs, &["api", "callback", "cron", "cronjob", "cronjobs", "crontab", "graphql", "json", "jsonrpc", "queue", "rpc", "scheduler", "soap", "webcron", "webhook", "webhooks", "worker", "xmlrpc"]),
    (Backstage::Setup, &["install", "installation", "installer", "migrate", "setup"]),
];

/// What a word is for, or several that are written as one.
fn meaning(word: &str) -> Option<Backstage> {
    WORDS.iter().find(|(_, words)| words.contains(&word)).map(|(what, _)| *what)
}

/// What a part of a path is for: it is one of the words, has it beside one other word (`shop-admin`, `lost-password`), or is one with a mark in it. A longer
/// name is the title of a page. Of two words the last one counts (`admin-login`).
fn backstage_of_part(part: &str) -> Option<Backstage> {
    let part = part.to_ascii_lowercase();
    let stem = part.rsplit_once('.').map_or(part.as_str(), |(stem, _)| stem);
    let words: Vec<&str> = stem.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect();
    if words.len() > 2 {
        return None;
    }
    meaning(&words.concat()).or_else(|| words.iter().rev().find_map(|word| meaning(word)))
}

/// What a path, decoded, is for: the last part of it that has a word says it (`/admin/login`). `None` for a page of the site.
#[must_use]
pub fn backstage_of(path: &str) -> Option<Backstage> {
    path.split('/').rev().find_map(backstage_of_part)
}

/// Whether a part of a path, decoded, is for a sign-in, also when a later one is for something else (`/login/api`).
#[must_use]
pub fn has_a_sign_in(path: &str) -> bool {
    path.split('/').any(|part| match backstage_of_part(part) {
        Some(Backstage::SignIn) => true,
        Some(Backstage::Work | Backstage::Programs | Backstage::Setup) | None => false,
    })
}

/// The same as [`backstage_of`] for an address as it stands in a `Location` header, with its host or without.
#[must_use]
pub fn backstage_of_address(address: &str) -> Option<Backstage> {
    let address = address.trim().split(['?', '#']).next().unwrap_or("");
    let after_the_scheme = address.split_once("://").filter(|(scheme, _)| !scheme.contains('/')).map(|(_, rest)| rest);
    let with_host = after_the_scheme.or_else(|| address.strip_prefix("//"));
    backstage_of(with_host.map_or(address, |rest| rest.split_once('/').map_or("", |(_, path)| path)))
}

#[cfg(test)]
#[path = "backstage_test.rs"]
mod tests;
