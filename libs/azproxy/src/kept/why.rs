//! Why an address is not answered from the memory: for the owner of the site, who sees it beside the pages that are asked for most
//! ([`super::asked`]), for the report of a deploy and for the log.

use std::sync::Arc;

/// The longest name of a cookie, a header or a query that is told on.
const MOST_NAME: usize = 64;

/// The reason, each with the name that an owner needs to do something about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The settings of the site do not keep this path.
    Settings,
    /// The path needs a sign-in at the proxy.
    SignIn,
    /// It is an address of the proxy itself.
    OfTheProxy,
    /// This name of a query never makes a page: a search, a token.
    Query(Arc<str>),
    /// The query has this name twice.
    Twice(Arc<str>),
    /// No page of the site links to this query, and too few visitors asked for it.
    NobodyLinks,
    /// The links of the site with this name are ones that crawlers are told to leave alone: it does something.
    LeftAlone(Arc<str>),
    /// The address looks like one of a cart or a sign-in, like one that does something or like one for a single person, and the site does not name it as a page.
    NoLook,
    /// The app does not answer this address.
    NotOfTheApp,
    /// The page sets this cookie.
    SetsCookie(Arc<str>),
    IsPrivate,
    NoStore,
    NoCache,
    /// The page differs by this header of the visitor.
    Differs(Arc<str>),
    PackedByApp,
    FormToken,
    /// It does not say its length and may have been cut.
    NoLength,
    TooLarge,
    /// It is an answer without an end, for as long as the visitor listens.
    Stream,
    /// The app answers each visitor in another way: a redirect or a refusal of his own.
    EachInAnotherWay,
    /// The app has another answer than a page: a redirect, a 404.
    Answers(u16),
    /// The app failed.
    Fails,
    /// The app did not answer in time.
    OverTime,
    /// The memory is full of pages that are asked for more.
    NoRoom,
}

/// A name as it came from outside, for a person to read.
pub(super) fn name(from: &str) -> Arc<str> {
    from.chars().filter(char::is_ascii_graphic).take(MOST_NAME).collect::<String>().into()
}

impl Why {
    #[must_use]
    pub fn query(from: &str) -> Why {
        Why::Query(name(from))
    }

    #[must_use]
    pub fn twice(from: &str) -> Why {
        Why::Twice(name(from))
    }

    #[must_use]
    pub fn left_alone(from: &str) -> Why {
        Why::LeftAlone(name(from))
    }

    #[must_use]
    pub fn differs(from: &str) -> Why {
        Why::Differs(name(from))
    }

    /// For the value of a `Set-Cookie` header.
    #[must_use]
    pub fn sets_cookie(value: &str) -> Why {
        Why::SetsCookie(name(cookie_name(value)))
    }

    /// The word in the JSON of the status.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Why::Settings => "settings",
            Why::SignIn => "sign-in",
            Why::OfTheProxy => "of-the-proxy",
            Why::Query(_) => "query",
            Why::Twice(_) => "query-twice",
            Why::NobodyLinks => "nobody-links",
            Why::LeftAlone(_) => "left-alone",
            Why::NoLook => "no-look",
            Why::NotOfTheApp => "not-of-the-app",
            Why::SetsCookie(_) => "sets-cookie",
            Why::IsPrivate => "private",
            Why::NoStore => "no-store",
            Why::NoCache => "no-cache",
            Why::Differs(_) => "differs",
            Why::PackedByApp => "packed",
            Why::FormToken => "form-token",
            Why::NoLength => "no-length",
            Why::TooLarge => "too-large",
            Why::Stream => "stream",
            Why::EachInAnotherWay => "each-in-another-way",
            Why::Answers(_) => "answers",
            Why::Fails => "fails",
            Why::OverTime => "over-time",
            Why::NoRoom => "no-room",
        }
    }

    /// The name that goes with the reason: of the cookie, the header or the query.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            Why::Query(name) | Why::Twice(name) | Why::LeftAlone(name) | Why::SetsCookie(name) | Why::Differs(name) => Some(name),
            Why::Settings
            | Why::SignIn
            | Why::OfTheProxy
            | Why::NobodyLinks
            | Why::NoLook
            | Why::NotOfTheApp
            | Why::IsPrivate
            | Why::NoStore
            | Why::NoCache
            | Why::PackedByApp
            | Why::FormToken
            | Why::NoLength
            | Why::TooLarge
            | Why::Stream
            | Why::EachInAnotherWay
            | Why::Answers(_)
            | Why::Fails
            | Why::OverTime
            | Why::NoRoom => None,
        }
    }
}

/// The name of the cookie that a `Set-Cookie` header sets, as it is written there.
#[must_use]
pub fn cookie_name(value: &str) -> &str {
    let pair = value.split(';').next().unwrap_or("");
    pair.split_once('=').map_or(pair, |(name, _)| name).trim()
}

/// The reason as a sentence without its subject.
impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Settings => f.write_str("is not kept by the rules"),
            Why::SignIn => f.write_str("needs a sign-in"),
            Why::OfTheProxy => f.write_str("is an address of azproxy itself"),
            Why::Query(name) => write!(f, "has the query name {name}, which never makes a page"),
            Why::Twice(name) => write!(f, "has the query name {name} twice"),
            Why::NobodyLinks => f.write_str("has a query that nobody links to"),
            Why::LeftAlone(name) => write!(f, "has the query name {name}, whose links are marked nofollow"),
            Why::NoLook => f.write_str("looks like an address of a cart or a sign-in, or like one that does something or is for one person"),
            Why::NotOfTheApp => f.write_str("is no page of the app"),
            Why::SetsCookie(name) => write!(f, "sets the cookie {name}"),
            Why::IsPrivate => f.write_str("is private"),
            Why::NoStore => f.write_str("sends no-store"),
            Why::NoCache => f.write_str("sends no-cache"),
            Why::Differs(name) => write!(f, "differs by the header {name} of the visitor"),
            Why::PackedByApp => f.write_str("is packed by the app"),
            Why::FormToken => f.write_str("has a form token"),
            Why::NoLength => f.write_str("does not say its length and may have been cut"),
            Why::TooLarge => f.write_str("is larger than a page may be"),
            Why::Stream => f.write_str("is a stream"),
            Why::EachInAnotherWay => f.write_str("answers each visitor in another way"),
            Why::Answers(status) => write!(f, "answers {status}"),
            Why::Fails => f.write_str("could not be made by the app"),
            Why::OverTime => f.write_str("was not answered in time by the app"),
            Why::NoRoom => f.write_str("has no room beside the pages that are asked for more"),
        }
    }
}

#[cfg(test)]
#[path = "why_test.rs"]
mod tests;
