//! The views of the forge layer (the pictures are in `design/forge`). Every view is a function
//! of a view state that returns a `Dom`; the app that embeds the views owns the state, the worker
//! threads and the windows. Nothing here calls a network: the data comes from `azlin-forge`.
//!
//! - [`action`]: what a click asks the app to do, and how the app hears it.
//! - [`actions`] and [`runlog`]: the Actions tab and a job's log as a terminal view.
//! - [`ago`]: "2 hours ago", "yesterday", "3 weeks ago", from two times.
//! - [`change`]: the inner tabs of a pull request: commits, checks, files with diffs.
//! - [`code`]: the Code tab (branch, latest commit, files, README, About).
//! - [`compose`]: the form for a new issue or pull request, and its creation through the provider's
//!   writes.
//! - [`copy`]: the copy of a repository's issues and pull requests in its own refs, read through git.
//! - [`commits`], [`commit`] and [`day`]: the commits of a branch with their filters, one commit
//!   with its diffs, and the calendar days of the list's headers.
//! - [`errors`]: the sentence for each way a call can fail.
//! - `preview` (feature `preview`): a window that shows the views on the stand-in GitHub.
//! - [`items`]: the Issues and Pull requests lists.
//! - [`mapping`]: the Git page of the options: which account serves which repository, and why.
//! - [`migrate`]: moving the issues and pull requests into the repository: the dry run and the copy.
//! - [`page`]: the page of one issue or pull request.
//! - [`place`]: the controller an app embeds: the state of one repository's views, what a click does
//!   to it, and the jobs (connect, ask) that a thread of the app's own runs; [`place_view`] draws it.
//! - [`accounts_page`]: the same for the accounts pages: the list, the Add account dialog, the Git
//!   page and the migration. Its jobs are the same [`place::Job`] and [`place::Done`].
//! - [`loader`]: fills a view from a provider, on a worker thread.
//! - [`languages`] and [`readme`]: the languages bar and the README as formatted plain text.
//! - [`strip`]: the source strip, the one line that says where the data comes from.
//! - [`tabs`]: the repository's tabs with their counts.

#![forbid(unsafe_code)]

pub mod accounts;
pub mod accounts_page;
pub mod action;
pub mod actions;
pub mod add;
pub mod ago;
pub mod change;
pub mod code;
pub mod compose;
pub mod copy;
pub mod commit;
pub mod commits;
pub mod day;
pub mod errors;
mod l10n;
pub mod items;
pub mod languages;
pub mod loader;
pub mod mapping;
pub mod migrate;
pub mod page;
pub mod place;
pub mod place_view;
#[cfg(feature = "preview")]
pub mod preview;
pub mod readme;
pub mod runlog;
pub mod strip;
pub mod tabs;
pub mod write_ui;

pub use l10n::{register, EN, DE};

#[cfg(test)]
mod l10n_test;
