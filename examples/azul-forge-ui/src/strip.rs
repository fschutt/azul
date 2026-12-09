//! The source strip: the one line at the top of a repository page that says where the data comes
//! from (picture 01). The views never know which door answered; this line tells the person.
//!
//! - Live: "Live from github.com as acme-dev. Updated 12 s ago. 4,812 of 5,000 requests left."
//! - Public, with no sign-in: "Public view of github.com. 57 of 60 requests left. Sign in for more."
//! - Offline copy in the repository's own refs: "Offline copy from this repository (refs/azlin).
//!   Last drained from github.com on 2026-12-08."
//! - A sign-in that needs attention, a limit that is reached, a host that cannot be reached.

use azul::prelude::*;
use azul_appkit::{
    l10n::{grouped, t_args, Arg},
    pieces,
};
use azul_forge::{http::RateState, time::format_iso8601_ms, transport::TransportKind};

/// How the line is coloured: green, purple or amber.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Live data.
    Ok,
    /// Data that is not live: the offline copy.
    Wait,
    /// Something the person can fix or has to wait for.
    Warn,
}

/// Requests left and the hourly limit, when the host said.
pub type Quota = Option<(u64, u64)>;

/// Where what the page shows comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Asked just now through an account.
    Live {
        host: String,
        login: String,
        /// Through the user's own `gh` / `glab` rather than the stored token.
        via_cli: bool,
        /// When the last answer came (UTC ms).
        loaded_ms: i64,
        quota: Quota,
    },
    /// Asked with no account (a public repository).
    Public { host: String, quota: Quota },
    /// Read from the repository's own copy (`refs/azlin`).
    Offline {
        host: String,
        /// When the copy was last drained from the host (UTC ms); `None` when never.
        drained_ms: Option<i64>,
    },
    /// The account's sign-in was rejected.
    NeedsAttention { host: String, login: String },
    /// The hourly limit is reached.
    Limited {
        host: String,
        /// Seconds until it resets, when the host said.
        resets_in_secs: Option<u64>,
    },
    /// The host did not answer; what is shown was loaded earlier.
    Unreachable {
        host: String,
        loaded_ms: Option<i64>,
    },
}

/// The quota a [`RateState`] says: both numbers or nothing.
#[must_use]
pub fn quota_of(rate: &RateState) -> Quota {
    match (rate.remaining, rate.limit) {
        (Some(left), Some(limit)) => Some((left, limit)),
        _ => None,
    }
}

impl Source {
    /// A live source from what a session knows: the account (`None` for a public view), the door
    /// it asked through, its rate state and when the last answer came.
    #[must_use]
    pub fn live(
        host: &str,
        login: Option<&str>,
        door: TransportKind,
        rate: &RateState,
        loaded_ms: i64,
    ) -> Source {
        match login {
            Some(login) => Source::Live {
                host: host.to_string(),
                login: login.to_string(),
                via_cli: door == TransportKind::Cli,
                loaded_ms,
                quota: quota_of(rate),
            },
            None => Source::Public {
                host: host.to_string(),
                quota: quota_of(rate),
            },
        }
    }

    /// The colour of the line.
    #[must_use]
    pub fn tone(&self) -> Tone {
        match self {
            Source::Live { .. } | Source::Public { .. } => Tone::Ok,
            Source::Offline { .. } => Tone::Wait,
            Source::NeedsAttention { .. } | Source::Limited { .. } | Source::Unreachable { .. } => {
                Tone::Warn
            }
        }
    }

    /// The line, in the language of the window; `now_ms` is the time "updated" counts from.
    #[must_use]
    pub fn text(&self, now_ms: i64) -> String {
        match self {
            Source::Live { host, login, via_cli, loaded_ms, quota } => {
                let key = if *via_cli { "azforge-strip-live-cli" } else { "azforge-strip-live" };
                let mut line = t_args(
                    key,
                    &[
                        ("host", Arg::from(host.as_str())),
                        ("login", Arg::from(login.as_str())),
                        ("when", Arg::from(crate::ago::ago_text(now_ms, *loaded_ms))),
                    ],
                );
                push_quota(&mut line, *quota);
                line
            }
            Source::Public { host, quota } => {
                let mut line = t_args("azforge-strip-public", &[("host", Arg::from(host.as_str()))]);
                push_quota(&mut line, *quota);
                line.push(' ');
                line.push_str(&azul_appkit::l10n::t("azforge-strip-sign-in-for-more"));
                line
            }
            Source::Offline { host, drained_ms } => match drained_ms {
                Some(ms) => t_args(
                    "azforge-strip-offline",
                    &[
                        ("host", Arg::from(host.as_str())),
                        ("date", Arg::from(day_of(*ms))),
                    ],
                ),
                None => t_args("azforge-strip-offline-never", &[("host", Arg::from(host.as_str()))]),
            },
            Source::NeedsAttention { host, login } => t_args(
                "azforge-strip-attention",
                &[("host", Arg::from(host.as_str())), ("login", Arg::from(login.as_str()))],
            ),
            Source::Limited { host, resets_in_secs } => match resets_in_secs {
                Some(secs) => t_args(
                    "azforge-strip-limited-reset",
                    &[
                        ("host", Arg::from(host.as_str())),
                        ("minutes", Arg::from(secs.div_ceil(60).max(1))),
                    ],
                ),
                None => t_args("azforge-strip-limited", &[("host", Arg::from(host.as_str()))]),
            },
            Source::Unreachable { host, loaded_ms } => match loaded_ms {
                Some(ms) => t_args(
                    "azforge-strip-unreachable-since",
                    &[
                        ("host", Arg::from(host.as_str())),
                        ("when", Arg::from(crate::ago::ago_text(now_ms, *ms))),
                    ],
                ),
                None => t_args("azforge-strip-unreachable", &[("host", Arg::from(host.as_str()))]),
            },
        }
    }
}

/// The strip as a DOM: a dot in the colour of the tone, then the line. `now_ms` is the time
/// "updated" counts from.
#[must_use]
pub fn strip_dom(source: &Source, now_ms: i64) -> Dom {
    let (background, edge, ink, dot) = match source.tone() {
        Tone::Ok => ("#e9f3ea", "#b9d6bd", "#2f4a33", "#3d9a52"),
        Tone::Wait => ("#e9e3f4", "#c2b4de", "#4a3770", "#8f7bc0"),
        Tone::Warn => ("#fbf1dc", "#e3c98b", "#5c4a14", "#c98a1a"),
    };
    pieces::flex_row(
        &format!(
            "background: {background}; border: 1px solid {edge}; border-radius: 6px; \
             padding: 5px 12px; color: {ink}; font-size: 12px;"
        ),
        vec![
            Dom::create_div().with_css(&format!(
                "width: 8px; height: 8px; border-radius: 4px; background: {dot}; \
                 margin-right: 10px; flex-shrink: 0;"
            )),
            pieces::text(source.text(now_ms)),
        ],
    )
}

/// The calendar day of a time, `2026-12-08` (the same in every language).
fn day_of(ms: i64) -> String {
    format_iso8601_ms(ms).chars().take(10).collect()
}

fn push_quota(line: &mut String, quota: Quota) {
    if let Some((left, limit)) = quota {
        line.push(' ');
        line.push_str(&t_args(
            "azforge-strip-quota",
            &[
                ("left", Arg::from(grouped(left))),
                ("limit", Arg::from(grouped(limit))),
            ],
        ));
    }
}

#[cfg(test)]
#[path = "strip_test.rs"]
mod strip_test;
