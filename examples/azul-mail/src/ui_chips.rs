//! The category chips over the Inbox (File > Options > Mail > "Show the categories", beta) and the correction of a
//! category (Home > Categorize).
//!
//! The row has one chip for each category with the number of messages in it that are not read; a click lets only the
//! messages of that category through, a second click lets every message through ([`crate::chips`]). The layout of the
//! row is this module's `row`; the chips' counts and the filter are `crate::chips` and `MailApp::category`.
//!
//! A correction puts the selected messages in a category: their files, lines and the senders' list are written on a
//! Thread ([`crate::categorize::correct`]), one correction at a time, and the server is told with keywords
//! afterwards ([`crate::ImapAction::SetKeywords`]) where the account has one.

use std::collections::VecDeque;

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, str::String as AzString, widgets::ButtonType};
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{
    categories::{self, Category},
    categorize::{self, Corrected},
    chips, ids, spawn_io, ui_main, with_app, ImapAction, ImapContext, IoJob, MailApp, SyncState,
};

/// The most corrections that wait for the one that runs.
pub(crate) const MOST_WAITING: usize = 100;

/// A correction: the messages of a folder put in a category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Correction {
    pub(crate) account: String,
    pub(crate) folder: String,
    pub(crate) uids: Vec<u32>,
    pub(crate) category: Category,
}

/// What a correction that is asked for does now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Offered {
    /// Nothing runs: this one starts.
    Start(Correction),
    /// One runs: this one waits for it.
    Waits,
    /// Too many wait: this one is not taken.
    Full,
}

/// The corrections of the window: one runs at a time (two would write the same files), the others wait.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Corrections {
    running: bool,
    waiting: VecDeque<Correction>,
}

impl Corrections {
    pub(crate) fn offer(&mut self, correction: Correction) -> Offered {
        if !self.running {
            self.running = true;
            Offered::Start(correction)
        } else if self.waiting.len() >= MOST_WAITING {
            Offered::Full
        } else {
            self.waiting.push_back(correction);
            Offered::Waits
        }
    }

    /// The running correction is over: the one that waited longest, to start now, or none (and nothing runs).
    pub(crate) fn done(&mut self) -> Option<Correction> {
        let next = self.waiting.pop_front();
        self.running = next.is_some();
        next
    }
}

// ==== The row ====

/// The icon of a category's chip.
fn icon_of(category: Category) -> &'static str {
    match category {
        Category::Primary => "person",
        Category::Social => "group",
        Category::Promotions => "sell",
        Category::Updates => "notifications",
        Category::Forums => "forum",
    }
}

/// The words of a category: the name the chip, the menu and the notices say.
pub(crate) fn name_of(category: Category) -> String {
    t(&format!("azmail-category-{}", category.word()))
}

/// Whether the row is shown: the setting is on and the Inbox is.
pub(crate) fn shown(s: &MailApp) -> bool {
    s.show_chips && s.module == 0 && s.folder.as_deref() == Some(chips::FOLDER)
}

/// What a chip's click needs to find its chip.
struct ChipRef {
    app: RefAny,
    category: Category,
}

/// The row of chips above the Inbox; `None` where it is not shown.
pub(crate) fn row(s: &MailApp, app: &RefAny) -> Option<Dom> {
    if !shown(s) {
        return None;
    }
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; padding: 4px 6px;")
        .with_id(ids::CHIP_ROW);
    for chip in chips::chips(&s.entries, &s.flags, &s.categories) {
        let name = name_of(chip.category);
        let text = if chip.unread > 0 {
            t_args("azmail-chip-unread", &[("name", Arg::from(name)), ("unread", Arg::from(chip.unread))])
        } else {
            name
        };
        let kind = if s.category == Some(chip.category) { ButtonType::Primary } else { ButtonType::Default };
        row = row
            .with_child(
                Button::with_type(AzString::from(text), kind)
                    .with_icon(icon_of(chip.category))
                    .with_on_click(
                        RefAny::new(ChipRef { app: app.clone(), category: chip.category }),
                        on_chip as ButtonOnClickCallbackType,
                    )
                    .dom()
                    .with_id(ids::chip(chip.category)),
            )
            .with_child(Dom::create_div().with_css("width: 6px;"));
    }
    Some(row)
}

extern "C" fn on_chip(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, category)) = data.downcast_ref::<ChipRef>().map(|d| (d.app.clone(), d.category)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, _| {
        select(s, category);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The chip of `category` is clicked: only its messages show, or, when it was the chosen one, every message.
pub(crate) fn select(s: &mut MailApp, category: Category) {
    s.category = chips::after_click(s.category, category);
    s.first_row = 0;
    s.selection = azul::widgets::ListSelection::create();
    s.rebuild_view();
}

// ==== A correction ====

/// The ribbon's Categorize: the selected messages are put in `category`.
pub(crate) fn correct(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, category: Category) {
    let uids = ui_main::selected_uids(s);
    if uids.is_empty() {
        s.notice = t("azmail-notice-category-select");
        return;
    }
    let (Some(account), Some(folder)) = (s.current_account().map(|a| a.id.clone()), s.folder.clone()) else {
        return;
    };
    // The files, the lines and the index are written: Send / Receive writes the same ones.
    if matches!(s.sync, SyncState::Running { .. }) {
        s.notice = t("azmail-notice-sync-running");
        return;
    }
    match s.corrections.offer(Correction { account, folder, uids, category }) {
        Offered::Start(correction) => start(s, info, app, correction),
        Offered::Waits => {}
        Offered::Full => s.notice = t("azmail-notice-category-full"),
    }
}

/// Starts the correction on a Thread.
fn start(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, correction: Correction) {
    let Some(account) = s.accounts.iter().find(|a| a.id == correction.account).cloned() else {
        // The account is gone since: the next one waiting starts.
        if let Some(next) = s.corrections.done() {
            start(s, info, app, next);
        }
        return;
    };
    spawn_io(
        info,
        app,
        IoJob::Categorize {
            root: s.root.clone(),
            account,
            folder: correction.folder,
            uids: correction.uids,
            category: correction.category,
        },
    );
}

/// The Thread's correction is over: the list shows the new categories, the notice says what happened, the next
/// correction starts, and the server is told where the account has one.
pub(crate) fn corrected(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    account_id: &str,
    folder: &str,
    category: Category,
    result: Result<Corrected, String>,
) {
    if let Some(next) = s.corrections.done() {
        start(s, info, app.clone(), next);
    }
    let done = match result {
        Ok(done) => done,
        Err(why) => {
            s.notice = t_args("azmail-notice-category-failed", &[("why", Arg::from(why))]);
            return;
        }
    };
    if s.current_account().is_some_and(|a| a.id == account_id) && s.folder.as_deref() == Some(folder) {
        s.reload_messages();
    }
    s.notice = if let Some(first) = done.failed.first() {
        t_args(
            "azmail-notice-category-some-failed",
            &[("count", Arg::from(done.failed.len())), ("why", Arg::from(first.as_str()))],
        )
    } else if done.left_out > 0 {
        t_args(
            "azmail-notice-category-left-out",
            &[("count", Arg::from(done.left_out)), ("most", Arg::from(categorize::MOST_PER_CORRECTION))],
        )
    } else {
        t_args(
            "azmail-notice-category-done",
            &[("count", Arg::from(done.done.len())), ("category", Arg::from(name_of(category)))],
        )
    };
    tell_the_server(s, info, app, account_id, folder, category, &done.done);
}

/// The category keywords of the messages `uids` on the server of the account, where it has folders of its own.
fn tell_the_server(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    account_id: &str,
    folder: &str,
    category: Category,
    uids: &[u32],
) {
    let on_a_server = s
        .accounts
        .iter()
        .find(|a| a.id == account_id)
        .is_some_and(|a| !a.is_azlin() && crate::sources::has_server_folders(a));
    if !on_a_server || uids.is_empty() {
        return;
    }
    if matches!(s.sync, SyncState::Running { .. }) || ImapContext::of(s, account_id).is_none() {
        s.notice = t("azmail-notice-category-local");
        return;
    }
    let change = categories::keyword_change(None, category);
    crate::spawn_imap_for(
        s,
        info,
        app,
        account_id,
        ImapAction::SetKeywords {
            folder: folder.to_string(),
            uids: uids.to_vec(),
            add: change.add.into_iter().collect(),
            remove: change.remove,
        },
    );
}

#[cfg(test)]
#[path = "ui_chips_test.rs"]
mod ui_chips_test;
