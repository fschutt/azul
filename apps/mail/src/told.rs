//! What a Send / Receive is told as: news (mail came, a rule filed something), or a part that did not do its work while the rest went
//! on. A pass with a problem has not brought "all folders up to date", and the window does not say so.

use std::collections::BTreeMap;

use azul_appkit::l10n::{t, t_args, Arg};

use crate::{
    sync::{Problem, SyncReport},
    SyncState,
};

/// One sentence about a Send / Receive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    News(String),
    Problem(String),
}

impl std::ops::Deref for Told {
    type Target = str;

    fn deref(&self) -> &str {
        match self {
            Told::News(text) | Told::Problem(text) => text,
        }
    }
}

/// The steps before and after the folders that did not do their work.
#[must_use]
pub(crate) fn steps(report: &SyncReport) -> Vec<Told> {
    report.problems.iter().map(|problem| Told::Problem(step(problem))).collect()
}

fn step(problem: &Problem) -> String {
    let because = |key: &str, why: &crate::sync::SyncError| t_args(key, &[("why", Arg::from(crate::sync_error_text(why)))]);
    match problem {
        Problem::DraftsNotFiled(why) => because("azmail-sync-drafts-not-filed", why),
        Problem::OldDraftsStay(why) => because("azmail-sync-old-drafts-stay", why),
        Problem::SentNotFiled(why) => because("azmail-sync-sent-not-filed", why),
        Problem::SentTwice(why) => because("azmail-sync-sent-twice", why),
        Problem::NoFolders(why) => because("azmail-sync-no-folders", why),
        Problem::NotGiven(count) => t_args("azmail-sync-not-given", &[("count", Arg::from(*count))]),
        Problem::TooLarge(count) => t_args("azmail-sync-too-large", &[("count", Arg::from(*count))]),
        Problem::RuleFolderGone(folder) => t_args("azmail-rules-folder-gone", &[("folder", Arg::from(folder.as_str()))]),
    }
}

/// What a pass over an Outbox did: mail that did not go out is a problem.
#[must_use]
pub(crate) fn outbox((sent, queued, failed): (usize, usize, usize)) -> Option<Told> {
    let text = || {
        t_args(
            "azmail-outbox-counts",
            &[("sent", Arg::from(sent)), ("queued", Arg::from(queued)), ("failed", Arg::from(failed))],
        )
    };
    match (sent, queued + failed) {
        (0, 0) => None,
        (_, 0) => Some(Told::News(text())),
        (_, _) => Some(Told::Problem(text())),
    }
}

/// What came in, the first sentence of a Send / Receive with the rest of its sentences (`told`). One that brought nothing and did not do
/// all of its work does not call the folders up to date.
#[must_use]
pub(crate) fn received(fetched: u64, told: &[Told]) -> Option<Told> {
    match (fetched, first_problem(told)) {
        (0, None) => Some(Told::News(t("azmail-up-to-date"))),
        (0, Some(_)) => None,
        (new, _) => Some(Told::News(t_args("azmail-new-messages", &[("count", Arg::from(new))]))),
    }
}

fn first_problem(told: &[Told]) -> Option<&String> {
    told.iter().find_map(|sentence| match sentence {
        Told::News(_) => None,
        Told::Problem(text) => Some(text),
    })
}

/// How a Send / Receive with these sentences ended.
#[must_use]
pub(crate) fn ended(told: &[Told]) -> SyncState {
    let text = told.iter().map(|sentence| &**sentence).collect::<Vec<&str>>().join(" ");
    match first_problem(told) {
        None => SyncState::Done(text),
        Some(problem) => SyncState::Partly { text, problem: problem.clone() },
    }
}

/// What the last Send / Receive of an account left undone. The window has one line for the sync: a pass of the next account that went
/// well does not take it away.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Undone {
    /// It came to its end, and this part did not do its work.
    Partly(String),
    Failed(String),
}

/// What an account's pass that ended as `sync` left undone.
pub(crate) fn undone(sync: &SyncState) -> Option<Undone> {
    match sync {
        SyncState::Partly { problem, .. } => Some(Undone::Partly(problem.clone())),
        SyncState::Failed(text) => Some(Undone::Failed(text.clone())),
        SyncState::Idle | SyncState::Running { .. } | SyncState::Done(_) | SyncState::Waiting(_) | SyncState::Stopped(_) => None,
    }
}

/// The worst of what the passes of `accounts` (the id and the address) left undone, with the address when there is more than one account.
pub(crate) fn worst(undone: &BTreeMap<String, Undone>, accounts: &[(&str, &str)]) -> Option<Undone> {
    let named = |text: &str, address: &str| if accounts.len() > 1 { format!("{address}: {text}") } else { text.to_string() };
    let ends = || accounts.iter().filter_map(|(id, address)| undone.get(*id).map(|end| (end, *address)));
    let failed = ends().find_map(|(end, address)| match end {
        Undone::Failed(text) => Some(Undone::Failed(named(text, address))),
        Undone::Partly(_) => None,
    });
    failed.or_else(|| {
        ends().find_map(|(end, address)| match end {
            Undone::Partly(text) => Some(Undone::Partly(named(text, address))),
            Undone::Failed(_) => None,
        })
    })
}

#[cfg(test)]
#[path = "told_test.rs"]
mod told_test;
