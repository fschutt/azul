//! File > Info > Spam check (beta): a second look at the Inbox and the Junk folder ([`crate::spam_run`]).
//!
//! The page looks at the newest mail of the two folders on a Thread and lists what it would move: spam the server let
//! into the Inbox, and mail it put into Junk. Each suggestion shows why and has two buttons: follow it, or leave the
//! message where it is. Nothing moves without the person pressing the button. A move is the same as a move by hand:
//! on the server and in the local copy ([`crate::ImapAction::Move`]). What the person decides is remembered for the
//! next look in `spam.json` of the account, one write at a time ([`crate::writes::Writes`]).
//!
//! The server is told the person's verdict with a keyword (`$junk`, `$notjunk`) on the message, for its own filter and
//! for every other program of the person; a server that takes no keyword keeps only the move. What AzMail learns about
//! the sender stays on this computer.

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, str::String as AzString};
use azul_appkit::{
    backstage::{command_button, note, page as backstage_page},
    help::with_help,
    l10n::{self, t, t_args, Arg},
};

use crate::{
    ids,
    spam::{Learned, Suggestion},
    spam_run::{self, LeftOut, Looked, Row, SpamLimits},
    spawn_io, ui_backstage, ui_rules, with_app, ImapAction, ImapContext, IoJob, MailApp, SyncState,
};

/// The page's state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Page {
    /// The id of the account the page is for.
    pub(crate) account: String,
    /// The look runs on a Thread.
    pub(crate) looking: bool,
    /// What the person decided before.
    pub(crate) learned: Learned,
    /// Why the list of senders cannot be used: nothing is suggested or written then.
    pub(crate) unreadable: Option<String>,
    /// The suggestions that are left.
    pub(crate) rows: Vec<Row>,
    /// What the look did not get to.
    pub(crate) left_out: Vec<LeftOut>,
    /// Why the mail could not be looked at, or what a move needs.
    pub(crate) notice: String,
}

impl Page {
    fn new(account: &str) -> Page {
        Page {
            account: account.to_string(),
            looking: false,
            learned: Learned::default(),
            unreadable: None,
            rows: Vec::new(),
            left_out: Vec::new(),
            notice: String::new(),
        }
    }

    /// The look is over: what it found is the page's now.
    pub(crate) fn found(&mut self, found: Looked) {
        self.looking = false;
        match found.learned {
            Ok(learned) => {
                self.learned = learned;
                self.unreadable = None;
            }
            Err(why) => self.unreadable = Some(why),
        }
        match found.rows {
            Ok(found) => (self.rows, self.left_out) = (found.rows, found.left_out),
            Err(why) => {
                self.rows.clear();
                self.left_out.clear();
                self.notice = t_args("azmail-spam-failed", &[("why", Arg::from(why))]);
            }
        }
    }

    /// The suggestion for the message `uid` of `folder` is gone from the list (decided, or left): the row, if it was there.
    pub(crate) fn take(&mut self, folder: &str, uid: u32) -> Option<Row> {
        let at = self.rows.iter().position(|r| r.folder == folder && r.uid == uid)?;
        Some(self.rows.remove(at))
    }

    /// The person followed the suggestion `row`: its sender is remembered. The file's new contents.
    pub(crate) fn remember(&mut self, row: &Row) -> String {
        self.learned.moved(&row.address, row.suggestion == Suggestion::ToJunk);
        spam_run::learned_json(&self.learned)
    }
}

/// Opens the page for the account shown (or the first one with folders on a server) and starts the look.
pub(crate) fn open(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    s.spam_page = ui_rules::account_with_server(s).map(|id| Page::new(&id));
    s.editor = None;
    s.backstage = Some(ui_backstage::PAGE_SPAM);
    look(s, info, app);
}

/// Starts a look at the mail of the page's account, unless one runs.
fn look(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let Some(page) = s.spam_page.as_mut().filter(|p| !p.looking) else {
        return;
    };
    let Some(account) = s.accounts.iter().find(|a| a.id == page.account).cloned() else {
        return;
    };
    page.looking = true;
    page.notice.clear();
    spawn_io(
        info,
        app,
        IoJob::SpamLook {
            own: s.accounts.iter().map(|a| a.email.clone()).collect(),
            contacts: crate::ui_fraud::contacts(s),
            root: s.root.clone(),
            account,
        },
    );
}

/// The Thread's look is over.
pub(crate) fn looked(s: &mut MailApp, account_id: &str, found: Looked) {
    let Some(page) = s.spam_page.as_mut().filter(|p| p.account == account_id) else {
        return;
    };
    page.found(found);
}

// ==== The page ====

/// The page's content.
pub(crate) fn page(s: &MailApp, app: &RefAny) -> Dom {
    let mut children = Vec::new();
    let account = s
        .spam_page
        .as_ref()
        .and_then(|p| s.accounts.iter().find(|a| a.id == p.account));
    let (Some(state), Some(account)) = (s.spam_page.as_ref(), account) else {
        children.push(note("azmail-spam-no-server"));
        return backstage_page("azmail-spam-title", children);
    };
    children.push(with_help(note(&t_args("azmail-spam-of", &[("account", Arg::from(account.sender()))])), "azmail-spam-intro"));
    if let Some(why) = &state.unreadable {
        children.push(note(&t_args("azmail-spam-unreadable", &[("why", Arg::from(why.as_str()))])));
        return backstage_page("azmail-spam-title", children);
    }
    if !state.notice.is_empty() {
        children.push(note(&state.notice));
    }
    if state.looking {
        children.push(note("azmail-spam-looking"));
    } else if state.rows.is_empty() && state.notice.is_empty() {
        children.push(note("azmail-spam-nothing"));
    }
    for row in &state.rows {
        children.push(row_view(row, app));
    }
    if !state.looking && !state.left_out.is_empty() {
        let said: Vec<String> = state.left_out.iter().map(|left| left_out(*left)).collect();
        children.push(note(&said.join(" ")));
    }
    if !state.looking {
        children.push(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; margin-top: 12px;")
                .with_child(command_button(
                    "azmail-spam-again",
                    "refresh",
                    ids::SPAM_AGAIN,
                    app.clone(),
                    on_again as ButtonOnClickCallbackType,
                )),
        );
    }
    backstage_page("azmail-spam-title", children)
}

/// The sentence about what a look did not get to.
fn left_out(left: LeftOut) -> String {
    let limits = SpamLimits::standard();
    match left {
        LeftOut::Older => t_args("azmail-spam-left-older", &[("most", Arg::from(limits.messages))]),
        LeftOut::NotHere(count) => t_args("azmail-spam-left-not-here", &[("count", Arg::from(count))]),
        LeftOut::ListFull => t_args("azmail-spam-left-full", &[("most", Arg::from(limits.suggestions))]),
    }
}

/// What a row's buttons need to find their row.
struct RowRef {
    app: RefAny,
    folder: String,
    uid: u32,
    /// The button follows the suggestion (`true`) or leaves the message where it is.
    follow: bool,
}

/// A suggestion: who and what, where it is, why, and the two buttons.
fn row_view(row: &Row, app: &RefAny) -> Dom {
    let key = if row.folder == spam_run::JUNK {
        "azmail-spam-row-junk"
    } else {
        "azmail-spam-row-inbox"
    };
    let heading = t_args(
        key,
        &[("from", Arg::from(row.from.as_str())), ("subject", Arg::from(row.subject.as_str()))],
    );
    let data = |follow: bool| {
        RefAny::new(RowRef {
            app: app.clone(),
            folder: row.folder.clone(),
            uid: row.uid,
            follow,
        })
    };
    let follow = Button::create(l10n::label(match row.suggestion {
        Suggestion::ToJunk => "azmail-spam-to-junk",
        Suggestion::ToInbox => "azmail-spam-to-inbox",
    }))
    .with_icon(match row.suggestion {
        Suggestion::ToJunk => "report",
        Suggestion::ToInbox => "inbox",
    })
    .with_on_click(data(true), on_decide as ButtonOnClickCallbackType)
    .dom();
    let keep = Button::create(l10n::label("azmail-spam-keep"))
        .with_on_click(data(false), on_decide as ButtonOnClickCallbackType)
        .dom();
    let mut view = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; padding: 8px 0px; max-width: 720px; \
             border-bottom: 1px solid system:separator;",
        )
        .with_child(Dom::create_span_with_text(AzString::from(heading)).with_css("font-size: 14px; overflow-wrap: anywhere;"));
    for reason in &row.reasons {
        view = view.with_child(note(reason.key()));
    }
    view.with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin-top: 6px;")
            .with_child(follow)
            .with_child(Dom::create_div().with_css("width: 8px;"))
            .with_child(keep),
    )
}

extern "C" fn on_again(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        look(s, &mut info, app);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_decide(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, folder, uid, follow)) = data
        .downcast_ref::<RowRef>()
        .map(|d| (d.app.clone(), d.folder.clone(), d.uid, d.follow))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        decide(s, &mut info, app, &folder, uid, follow);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// Whether a command to the server can start now: Send / Receive does not run (both write the same folders) and the
/// account is signed in. Otherwise the notice that says what is missing.
fn server_ready(s: &MailApp, account: &str) -> Result<(), &'static str> {
    if matches!(s.sync, SyncState::Running { .. }) {
        Err("azmail-notice-sync-running")
    } else if ImapContext::of(s, account).is_none() {
        Err("azmail-spam-send-receive-first")
    } else {
        Ok(())
    }
}

/// The person decided about the message `uid` of `folder`: follow the suggestion (move it, remember the sender) or
/// leave it (the suggestion goes away, and the server is told the message is where it belongs, so that it is not
/// suggested again). The server's word is `$junk` or `$notjunk` of the folder the message ends up in
/// ([`ImapAction::Judge`]).
fn decide(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, folder: &str, uid: u32, follow: bool) {
    let Some(page) = s.spam_page.as_mut() else {
        return;
    };
    let account = page.account.clone();
    if !page.rows.iter().any(|r| r.folder == folder && r.uid == uid) {
        return;
    }
    let ready = server_ready(s, &account);
    if !follow {
        // Nothing moves, so nothing needs the server: it is told when it can be.
        let Some(page) = s.spam_page.as_mut() else {
            return;
        };
        page.take(folder, uid);
        if ready.is_ok() {
            let junk = folder == spam_run::JUNK;
            crate::spawn_imap_for(
                s,
                info,
                app,
                &account,
                ImapAction::Judge {
                    folder: folder.to_string(),
                    uids: vec![uid],
                    junk,
                    to: None,
                },
            );
        }
        return;
    }
    // The move runs on the server: it needs the account signed in, and Send / Receive not writing the same folders.
    if let Err(key) = ready {
        if let Some(page) = s.spam_page.as_mut() {
            page.notice = t(key);
        }
        return;
    }
    let Some(page) = s.spam_page.as_mut() else {
        return;
    };
    let Some(row) = page.take(folder, uid) else {
        return;
    };
    page.notice.clear();
    let json = page.remember(&row);
    if let Some(json) = s.spam_writes.offer(&account, json) {
        save(s, info, app.clone(), account.clone(), json);
    }
    let to = spam_run::target_of(row.suggestion);
    crate::spawn_imap_for(
        s,
        info,
        app,
        &account,
        ImapAction::Judge {
            folder: row.folder,
            uids: vec![row.uid],
            junk: to == spam_run::JUNK,
            to: Some(to.to_string()),
        },
    );
}

/// Writes `json` as the list of senders of `account` on a Thread.
fn save(s: &MailApp, info: &mut CallbackInfo, app: RefAny, account: String, json: String) {
    spawn_io(
        info,
        app,
        IoJob::SaveSpam {
            root: s.root.clone(),
            account_id: account,
            json,
        },
    );
}

/// The write of `account`'s list of senders is over: what waited is written next; a write that failed is said.
pub(crate) fn written(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    account: &str,
    result: Result<(), String>,
) {
    if let Err(why) = &result {
        eprintln!("[azmail] what was decided about spam for {account} could not be written: {why}");
        s.notice = t_args("azmail-spam-error-write", &[("why", Arg::from(why.as_str()))]);
    }
    if let Some(json) = s.spam_writes.done(account) {
        save(s, info, app, account.to_string(), json);
    }
}

#[cfg(test)]
#[path = "ui_spam_test.rs"]
mod ui_spam_test;
