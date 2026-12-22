//! What a failed fetch says on a page, in plain words - plain Rust, no azul types: a title that
//! names what could not be loaded, a second line only when it adds a fact the title lacks, and at
//! most one button (rebuild an outdated local database, open Setup). azctl's own message only
//! shows under Details. When the connection of the whole page is down (the local environment
//! does not run, the control database does not answer, does not fit this AzCtl or lacks tables) the page
//! shows one banner over everything, not one per card ([`page_wide`]). Starting the local
//! environment is the sidebar's button alone: a banner never repeats it.

use azctl::api::{kinds, Peer};

use crate::l10n::{t, t_args, t_label, Arg};
use crate::model::Failure;

/// The one button a banner offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    /// Open Setup at the control database.
    OpenSetup,
    /// Open Setup at the control database's tables (one that lacks some).
    OpenTables,
    /// Make the local environment anew for this version: its database is from an older one.
    Rebuild,
}

impl Fix {
    /// Its label: a key of the resources (its tooltip is `<label>-tip`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Fix::OpenSetup | Fix::OpenTables => "azctl-trouble-open-setup",
            Fix::Rebuild => "azctl-trouble-rebuild",
        }
    }
}

/// A banner's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub title: String,
    /// A fact the title lacks; empty for none.
    pub sentence: String,
    pub fix: Option<Fix>,
    /// azctl's message, for the Details toggle (empty: no toggle).
    pub details: String,
}

/// Whether azctl's `message` says the database lacks a table or a column the code reads: its
/// tables are from an older version (SQLite's own words, which Turso and the local stand-in
/// pass on).
#[must_use]
pub fn outdated(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("no such table") || m.contains("no such column")
}

/// Whether `f` means the connection of the whole page is down on `env`: on dev the local
/// environment does not run; elsewhere the control database does not answer or refuses the key;
/// anywhere the database is from an older version.
#[must_use]
pub fn page_wide(f: &Failure, env: &str) -> bool {
    if outdated(&f.message) {
        return true;
    }
    let dev = azctl::api::Env::of(env).is_dev();
    match f.kind.as_str() {
        kinds::NO_ENVIRONMENT => dev,
        kinds::UNREACHABLE => f.peer == Some(Peer::ControlDb) || (dev && f.peer.is_none()),
        kinds::DENIED => f.peer == Some(Peer::ControlDb),
        // M51: a database of another schema, or one not set up yet; nothing on the page can be
        // read from it
        kinds::REFUSED | kinds::NOT_CONFIGURED => f.peer == Some(Peer::ControlDb),
        _ => false,
    }
}

/// The banner of `f` on `env`; `what` names what could not be loaded (a key of the resources).
#[must_use]
pub fn banner(what: &str, f: &Failure, env: &str) -> Banner {
    let dev = azctl::api::Env::of(env).is_dev();
    let address = f.address.clone().filter(|a| !a.trim().is_empty());
    let host = [("host", Arg::from(address.clone().unwrap_or_default()))];
    let named = [("what", Arg::from(t_label(what)))];
    let none = String::new;
    let (title, sentence, fix) = match (f.kind.as_str(), f.peer) {
        _ if outdated(&f.message) && dev => (t("azctl-trouble-db-old"), none(), Some(Fix::Rebuild)),
        _ if outdated(&f.message) => (t("azctl-trouble-db-tables"), none(), Some(Fix::OpenTables)),
        (kinds::NO_ENVIRONMENT, _) | (kinds::UNREACHABLE, Some(Peer::ControlDb) | None) if dev => {
            (t("azctl-trouble-local-down"), none(), None)
        }
        (kinds::UNREACHABLE, Some(Peer::ControlDb)) => (
            if address.is_some() {
                t_args("azctl-trouble-db-silent-at", &host)
            } else {
                t("azctl-trouble-db-silent")
            },
            none(),
            Some(Fix::OpenSetup),
        ),
        (kinds::DENIED, Some(Peer::ControlDb)) => (t("azctl-trouble-db-denied"), none(), Some(Fix::OpenSetup)),
        // M51: a newer AzCtl made it; what to do is the one fact the title lacks
        (kinds::REFUSED, Some(Peer::ControlDb)) => (t("azctl-trouble-db-schema"), t("azctl-trouble-db-schema-why"), None),
        (kinds::NOT_CONFIGURED, Some(Peer::ControlDb)) => (t("azctl-trouble-db-empty"), none(), Some(Fix::OpenSetup)),
        (kinds::UNREACHABLE, Some(Peer::Other)) if address.is_some() => {
            (t_args("azctl-trouble-silent-at", &host), none(), None)
        }
        (kinds::NOT_CONFIGURED, _) if !dev => (t_args("azctl-trouble-not-set-up", &named), none(), Some(Fix::OpenSetup)),
        // AzCtl itself asked wrong: that it is a bug is the one fact worth a line
        (kinds::USAGE, _) => (t_args("azctl-trouble-load-failed", &named), t("azctl-trouble-usage"), None),
        _ => (t_args("azctl-trouble-load-failed", &named), none(), None),
    };
    Banner {
        title,
        sentence,
        fix,
        details: f.message.clone(),
    }
}

/// The first failure of the slots `keys` (in their order) that takes the whole page down on
/// `env`.
#[must_use]
pub fn page_failure<'a>(failures: impl IntoIterator<Item = &'a Failure>, env: &str) -> Option<&'a Failure> {
    failures.into_iter().find(|f| page_wide(f, env))
}

#[cfg(test)]
#[path = "tests/trouble_tests.rs"]
mod tests;
