//! What a failed fetch says on a page, in plain words - plain Rust, no azul types: a title, one
//! sentence and at most one button (start the local environment, open Setup). azctl's own
//! message only shows under Details. When the connection of the whole page is down (the local
//! environment does not run, the control database does not answer) the page shows one banner
//! over everything, not one per card ([`page_wide`]).

use azctl::api::Peer;

use crate::l10n::{t, t_args, t_label, Arg};
use crate::model::Failure;

/// The one button a banner offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    /// Start the local environment (again, with its data, when it is kept).
    Start,
    /// Open Setup at the control database.
    OpenSetup,
}

impl Fix {
    /// Its label: a key of the resources.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Fix::Start => "azctl-trouble-start",
            Fix::OpenSetup => "azctl-trouble-open-setup",
        }
    }
}

/// A banner's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub title: String,
    pub sentence: String,
    pub fix: Option<Fix>,
    /// azctl's message, for the Details toggle (empty: no toggle).
    pub details: String,
}

/// Whether `f` means the connection of the whole page is down on `env`: on dev the local
/// environment does not run; elsewhere the control database does not answer or refuses the key.
#[must_use]
pub fn page_wide(f: &Failure, env: &str) -> bool {
    let dev = env == "dev";
    match f.kind.as_str() {
        "no_environment" => dev,
        "unreachable" => f.peer == Some(Peer::ControlDb) || (dev && f.peer.is_none()),
        "denied" => f.peer == Some(Peer::ControlDb),
        // M51: a database of another schema, or one not set up yet; nothing on the page can be
        // read from it
        "refused" | "not_configured" => f.peer == Some(Peer::ControlDb),
        _ => false,
    }
}

/// The banner of `f` on `env`; `what` names what failed (a key of the resources).
#[must_use]
pub fn banner(what: &str, f: &Failure, env: &str) -> Banner {
    let dev = env == "dev";
    let host = [(
        "host",
        Arg::from(f.address.clone().unwrap_or_default()),
    )];
    let (title, sentence, fix) = match (f.kind.as_str(), f.peer) {
        ("no_environment", _) | ("unreachable", Some(Peer::ControlDb) | None) if dev => (
            t("azctl-trouble-local-down"),
            t("azctl-trouble-local-down-why"),
            Some(Fix::Start),
        ),
        ("unreachable", Some(Peer::ControlDb)) => (
            if f.address.is_some() {
                t_args("azctl-trouble-db-silent-at", &host)
            } else {
                t("azctl-trouble-db-silent")
            },
            t("azctl-trouble-db-silent-why"),
            Some(Fix::OpenSetup),
        ),
        ("denied", Some(Peer::ControlDb)) => (
            t("azctl-trouble-db-denied"),
            t("azctl-trouble-db-denied-why"),
            Some(Fix::OpenSetup),
        ),
        ("refused", Some(Peer::ControlDb)) => (
            t("azctl-trouble-db-schema"),
            t("azctl-trouble-db-schema-why"),
            None,
        ),
        ("not_configured", Some(Peer::ControlDb)) => (
            t("azctl-trouble-db-empty"),
            t("azctl-trouble-db-empty-why"),
            Some(Fix::OpenSetup),
        ),
        ("unreachable", Some(Peer::Other)) if f.address.is_some() => (
            t_args("azctl-trouble-silent-at", &host),
            t(crate::model::hint("unreachable")),
            None,
        ),
        (kind, _) => (
            format!("{}: {}", t(crate::ui::kind_words(kind)), t_label(what)),
            t(crate::model::hint(kind)),
            (kind == "not_configured" && !dev).then_some(Fix::OpenSetup),
        ),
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
