//! File > Info > Restore Mail: what was removed on the server or in the drive and is held on this
//! computer ([`crate::held`]), one block for each Send/Receive that took mail out of a folder.

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*};
use azul_appkit::{
    backstage::{note, page as backstage_page},
    l10n::{self, t, t_args, Arg},
};

use crate::{
    account::{self, Account},
    announce,
    held::{self, Held, Place, Pull, Restored},
    ids, listing, message, spawn_io,
    store::{DriveFolder, MailStore},
    ui_backstage, ui_main, with_app, IoJob, MailApp, SyncState,
};

/// The page's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Page {
    /// The id of the account the page is for.
    pub(crate) account: String,
    /// The Thread reads or restores.
    pub(crate) busy: bool,
    pub(crate) pulls: Vec<Pull>,
    /// What the last restore did, or why the list cannot be read.
    pub(crate) notice: String,
}

/// The mailbox the Thread works on: an account's, or Local Folders'.
#[derive(Debug, Clone)]
pub(crate) struct Mailbox {
    pub(crate) id: String,
    /// Its mail folder.
    pub(crate) mail: DriveFolder,
    /// Its own folder, which has the Outbox.
    pub(crate) own: DriveFolder,
    /// Its local copy is of an Azlin drive.
    pub(crate) azlin: bool,
}

impl Mailbox {
    pub(crate) fn of(root: &DriveFolder, accounts: &[Account], id: &str) -> Option<Mailbox> {
        let own = account::account_dir(root, id);
        if id == account::LOCAL_ID {
            return Some(Mailbox {
                id: id.to_string(),
                mail: own.clone(),
                own,
                azlin: false,
            });
        }
        let account = accounts.iter().find(|account| account.id == id)?;
        Some(Mailbox {
            id: id.to_string(),
            mail: account::mail_root(root, account),
            own,
            azlin: account.is_azlin(),
        })
    }
}

/// What the page asks the Thread for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) folder: String,
    pub(crate) stamp: String,
    /// One message's file; `None`: the whole pull.
    pub(crate) only: Option<String>,
}

/// What the Thread did: the restore, if one was asked for, and the list as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) restored: Option<(String, Result<Restored, String>)>,
    pub(crate) pulls: Result<Vec<Pull>, String>,
}

/// The Thread's part (blocking).
pub(crate) fn work(mailbox: &Mailbox, wanted: Option<&Wanted>, now: i64) -> Answer {
    let place = Place {
        mail: MailStore::new(mailbox.mail.clone()),
        account: MailStore::new(mailbox.own.clone()),
    };
    // The local copy of an Azlin account is one Thread's at a time.
    let _cache = mailbox.azlin.then(crate::azlin_sync::lock_cache);
    // Send/Receive writes the Outbox too.
    let _outbox = crate::send::lock_outbox();
    let restored = wanted.map(|w| {
        let done = held::restore(&place, &w.folder, &w.stamp, w.only.as_deref(), now).map_err(|e| e.to_string());
        (w.folder.clone(), done)
    });
    Answer {
        restored,
        pulls: held::list(&place).map_err(|e| e.to_string()),
    }
}

/// Opens the page for the mailbox shown, else the first one.
pub(crate) fn open(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let mailbox = s.mailbox_id(s.current.unwrap_or(0));
    s.editor = None;
    s.backstage = Some(ui_backstage::PAGE_HELD);
    s.held_page = Page {
        account: mailbox.unwrap_or_default(),
        ..Page::default()
    };
    ask(s, info, app, None);
}

fn ask(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, wanted: Option<Wanted>) {
    let Some(mailbox) = Mailbox::of(&s.root, &s.accounts, &s.held_page.account) else {
        return;
    };
    if s.held_page.busy {
        return;
    }
    // Both write the same folders.
    if wanted.is_some() && matches!(s.sync, SyncState::Running { .. }) {
        s.held_page.notice = t("azmail-notice-sync-running");
        return;
    }
    s.held_page.busy = true;
    s.held_page.notice.clear();
    spawn_io(info, app, IoJob::Held { mailbox, wanted });
}

/// The Thread answered.
pub(crate) fn answered(s: &mut MailApp, account_id: &str, answer: Answer) {
    if let Some((folder, result)) = &answer.restored {
        println!("AZMAIL_HELD_RESTORED {account_id} {folder} {result:?}");
        // The user put it back himself: it is no new mail.
        announce::learn(s, account_id);
        s.reload_folders();
        s.reload_messages();
    }
    if s.held_page.account != account_id {
        return;
    }
    s.held_page.busy = false;
    if let Some((folder, result)) = answer.restored {
        s.held_page.notice = match result {
            Ok(done) => said(&folder_name(&folder), done),
            Err(why) => t_args("azmail-held-failed", &[("why", Arg::from(why))]),
        };
    }
    match answer.pulls {
        Ok(pulls) => s.held_page.pulls = pulls,
        Err(why) => {
            s.held_page.pulls.clear();
            s.held_page.notice = t_args("azmail-held-failed", &[("why", Arg::from(why))]);
        }
    }
}

/// What a restore did.
pub(crate) fn said(folder: &str, done: Restored) -> String {
    let mut parts = Vec::new();
    if done.back > 0 {
        parts.push(t_args(
            "azmail-held-back",
            &[("count", Arg::from(done.back)), ("folder", Arg::from(folder))],
        ));
    }
    if done.there > 0 {
        parts.push(t_args("azmail-held-there", &[("count", Arg::from(done.there))]));
    }
    if done.missing > 0 {
        parts.push(t_args("azmail-held-missing", &[("count", Arg::from(done.missing))]));
    }
    parts.join(" ")
}

fn folder_name(key: &str) -> String {
    if key == crate::send::OUTBOX_DIR {
        return t("azmail-folder-outbox");
    }
    listing::folder_label(crate::folders::Role::of_key(key), key)
}

/// The page's content.
pub(crate) fn page(s: &MailApp, app: &RefAny) -> Dom {
    let state = &s.held_page;
    let mut children = Vec::new();
    match s.accounts.iter().find(|a| a.id == state.account) {
        Some(account) => children.push(note(&account.sender())),
        None => children.push(note(&listing::local_folders())),
    }
    if !state.notice.is_empty() {
        children.push(note(&state.notice));
    }
    if state.pulls.is_empty() && !state.busy && state.notice.is_empty() {
        children.push(note("azmail-held-none"));
    }
    for (index, pull) in state.pulls.iter().enumerate() {
        children.push(pull_view(index, pull, app));
    }
    backstage_page("azmail-held-title", children)
}

/// What a Restore button is for.
struct RestoreRef {
    app: RefAny,
    wanted: Wanted,
}

fn restore_button(app: &RefAny, pull: &Pull, only: Option<&Held>, name: &str) -> Dom {
    let wanted = Wanted {
        folder: pull.folder.clone(),
        stamp: pull.stamp.clone(),
        only: only.map(|mail| mail.file.clone()),
    };
    Button::create(l10n::label(name))
        .with_on_click(
            RefAny::new(RestoreRef {
                app: app.clone(),
                wanted,
            }),
            on_restore as ButtonOnClickCallbackType,
        )
        .dom()
        .with_css("flex-shrink: 0; margin-left: 8px; margin-top: 2px;")
}

/// A line of text with a Restore button at its right, or under it where the page is narrow.
fn row(text: &str, css: &str, button: Dom) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; padding: 4px 0px;")
        .with_child(
            Dom::create_span_with_text(text)
                .with_css(format!("flex-grow: 1; flex-shrink: 1; flex-basis: 200px; min-width: 0px; overflow-wrap: anywhere; {css}")),
        )
        .with_child(button)
}

fn pull_view(index: usize, pull: &Pull, app: &RefAny) -> Dom {
    let heading = t_args(
        "azmail-held-pull",
        &[
            ("folder", Arg::from(folder_name(&pull.folder))),
            ("date", Arg::from(message::short_date_in(&message::rfc3339_utc(pull.at), &chrono::Local))),
            ("count", Arg::from(pull.count)),
        ],
    );
    let mut view = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; padding: 8px 0px; max-width: 720px; \
             border-bottom: 1px solid system:separator;",
        )
        .with_child(row(&heading, "font-weight: 700;", restore_button(app, pull, None, "azmail-held-restore-all")))
        .with_id(ids::held_pull(index));
    for mail in &pull.mails {
        let subject = if mail.subject.is_empty() { t("azmail-no-subject") } else { mail.subject.clone() };
        let text = format!("{}: {subject}", ui_main::display_name(&mail.from));
        view.add_child(row(&text, "", restore_button(app, pull, Some(mail), "azmail-held-restore")));
    }
    let more = pull.count.saturating_sub(pull.mails.len());
    if more > 0 {
        view.add_child(note(&t_args("azmail-held-more", &[("count", Arg::from(more))])));
    }
    view
}

extern "C" fn on_restore(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, wanted)) = data
        .downcast_ref::<RestoreRef>()
        .map(|r| (r.app.clone(), r.wanted.clone()))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        ask(s, &mut info, app, Some(wanted));
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

#[cfg(test)]
#[path = "ui_held_test.rs"]
mod ui_held_test;
