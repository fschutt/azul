//! New mail announced by the system: one notification per account and Send/Receive (or push), with
//! the sender and the subject, and a click opens the message.
//!
//! What is new is what the Inbox lists now and did not list before: [`Announcer`] keeps the messages
//! of each account's Inbox it knows. An account's first Send/Receive only fills that list, and so does
//! what the user does himself (a move into the Inbox, older mail loaded, mail put back). Mail in Junk
//! E-mail or in another folder, one's own mail and mail that is read already say nothing.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use azul::{
    notification::{Notification, NotificationEventType},
    prelude::*,
};
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{
    account::Account,
    compose,
    store::{self, IndexEntry, MailStore},
    ui_main, with_app, MailApp,
};

/// The local key of the Inbox.
pub(crate) const INBOX: &str = "inbox";
/// Up to so many new messages are named one by one.
const NAMED: usize = 3;
/// The most characters of a sender or a subject a notification shows.
const MAX_CHARS: usize = 120;
/// The setting of one account ([`setting`]) and the one that shows senders and subjects.
const SET_NOTIFY: &str = "notify_account";
pub(crate) const SET_NOTIFY_CONTENT: &str = "notify_content";

/// The settings.json key that switches the notifications of the account `account_id`.
#[must_use]
pub(crate) fn setting(account_id: &str) -> String {
    format!("{SET_NOTIFY}/{account_id}")
}

/// What the Inboxes held when they were last looked at, and what the user wants to be told.
#[derive(Default)]
pub(crate) struct Announcer {
    known: BTreeMap<String, HashSet<String>>,
    /// Accounts whose new mail is not announced.
    pub(crate) off: BTreeSet<String>,
    /// Only the number of new messages: no sender, no subject.
    pub(crate) hide_content: bool,
    /// The system was asked for the permission in this run.
    asked: bool,
}

/// A message by its Message-ID, else by its place: a server that renumbers a folder makes no new mail.
fn key_of(entry: &IndexEntry) -> String {
    if entry.message_id.is_empty() {
        entry.path.clone()
    } else {
        entry.message_id.clone()
    }
}

impl Announcer {
    /// The Inbox of `account_id` as it is now is no news, also after a message left it and came back.
    pub(crate) fn learn(&mut self, account_id: &str, inbox: &[IndexEntry]) {
        self.known
            .entry(account_id.to_string())
            .or_default()
            .extend(inbox.iter().map(key_of));
    }

    /// The new, unread messages of others in `inbox`, in its order, and all of it known from now on.
    /// Nothing for an account whose Inbox was never looked at: its first Send/Receive.
    pub(crate) fn fresh(&mut self, account_id: &str, own: &str, inbox: &[IndexEntry]) -> Vec<IndexEntry> {
        let fresh = match self.known.get(account_id) {
            None => Vec::new(),
            Some(known) => inbox
                .iter()
                .filter(|entry| !known.contains(&key_of(entry)))
                .filter(|entry| !entry.flags.iter().any(|flag| flag.eq_ignore_ascii_case("\\Seen")))
                .filter(|entry| !compose::same_address(&entry.from, own))
                .cloned()
                .collect(),
        };
        self.learn(account_id, inbox);
        fresh
    }
}

/// A notification's title and text for the new messages `fresh` of the account `address`.
#[must_use]
pub(crate) fn words(fresh: &[IndexEntry], address: &str, hide_content: bool) -> (String, String) {
    let count = || t_args("azmail-notify-count", &[("count", Arg::from(fresh.len()))]);
    let subject = |entry: &IndexEntry| {
        if entry.subject.trim().is_empty() {
            t("azmail-no-subject")
        } else {
            cut(&entry.subject)
        }
    };
    let sender = |entry: &IndexEntry| {
        if entry.from.trim().is_empty() {
            t("azmail-unclear-sender")
        } else {
            cut(&ui_main::display_name(&entry.from))
        }
    };
    match fresh {
        _ if hide_content || fresh.len() > NAMED => (count(), address.to_string()),
        [one] => (sender(one), subject(one)),
        some => (
            count(),
            some.iter()
                .map(|entry| format!("{}: {}", sender(entry), subject(entry)))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

/// One line of at most [`MAX_CHARS`] characters.
fn cut(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX_CHARS {
        return line;
    }
    let mut short: String = line.chars().take(MAX_CHARS - 1).collect();
    short.push('…');
    short
}

/// What a notification carries back: the account, and the message when there is one only.
fn payload(account_id: &str, fresh: &[IndexEntry]) -> String {
    let message = match fresh {
        [one] => key_of(one),
        _ => String::new(),
    };
    format!("{account_id}\n{message}")
}

/// The account's Inbox as the files have it; `None` where it was never filled or cannot be read. An Inbox
/// that cannot be read is not empty: taken for empty, all of it would be new the next time.
fn inbox_of(s: &MailApp, account: &Account) -> Option<Vec<IndexEntry>> {
    let store = MailStore::new(crate::account::mail_root(&s.root, account));
    match store.get(&store::index_key(INBOX)) {
        Ok(_) => Some(crate::read_index(&store, INBOX)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            store.get(&store::state_key(INBOX)).is_ok().then(Vec::new)
        }
        Err(_) => None,
    }
}

/// At the start: every Inbox a Send/Receive filled before is known, so that what came since is news.
pub(crate) fn start(s: &mut MailApp) {
    for account in s.accounts.clone() {
        if let Some(inbox) = inbox_of(s, &account) {
            s.announcer.learn(&account.id, &inbox);
        }
    }
}

/// The user changed the Inbox of `account_id` himself: what is in it now is no news. An Inbox that was
/// never looked at stays so.
pub(crate) fn learn(s: &mut MailApp, account_id: &str) {
    if !s.announcer.known.contains_key(account_id) {
        return;
    }
    let account = s.accounts.iter().find(|a| a.id == account_id).cloned();
    if let Some(inbox) = account.and_then(|account| inbox_of(s, &account)) {
        s.announcer.learn(account_id, &inbox);
    }
}

/// The new mail of `account_id` that is to be announced now that its Inbox was brought up to date. Nothing while
/// the user has that Inbox in front of him (`focused`: the window has the focus), nor for an account whose
/// notifications are off. It is known either way.
fn due(s: &mut MailApp, focused: bool, account: &Account) -> Vec<IndexEntry> {
    let Some(inbox) = inbox_of(s, account) else {
        return Vec::new();
    };
    let fresh = s.announcer.fresh(&account.id, &account.email, &inbox);
    let in_front = focused
        && s.module == 0
        && s.backstage.is_none()
        && s.folder.as_deref() == Some(INBOX)
        && s.current_account().is_some_and(|shown| shown.id == account.id);
    if in_front || s.announcer.off.contains(&account.id) {
        return Vec::new();
    }
    fresh
}

/// The Inbox of `account_id` was brought up to date: its new mail is announced.
pub(crate) fn announce(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, account_id: &str) {
    let Some(account) = s.accounts.iter().find(|a| a.id == account_id).cloned() else {
        return;
    };
    // Asked after the first Send/Receive of a run; the system shows its question once ever.
    if s.clock.auto && !s.announcer.asked && !s.announcer.off.contains(account_id) {
        s.announcer.asked = true;
        info.request_notification_permission();
    }
    let focused = info.get_current_window_state().flags.has_focus;
    let fresh = due(s, focused, &account);
    if fresh.is_empty() {
        return;
    }
    let (title, body) = words(&fresh, &account.email, s.announcer.hide_content);
    println!("AZMAIL_NOTIFY {account_id} {}", fresh.len());
    // A run that is a test or a picture posts nothing on the computer it runs on.
    if s.clock.auto {
        info.post_notification(
            Notification::create(format!("azmail-{account_id}"), title)
                .with_body(body)
                .with_payload(payload(account_id, &fresh))
                .with_callback(app.clone(), on_notification),
        );
    }
}

/// A click on a notification, also the one that started AzMail.
pub(crate) extern "C" fn on_notification(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = info.get_notification_event().into_option() else {
        return Update::DoNothing;
    };
    match event.kind {
        NotificationEventType::Activated | NotificationEventType::ActionInvoked => {}
        NotificationEventType::Failed => {
            eprintln!("[azmail] a notification was not shown: {}", event.reason.as_str());
            return Update::DoNothing;
        }
        NotificationEventType::Dismissed => return Update::DoNothing,
    }
    let payload = event.payload.as_str().to_string();
    let (account_id, message) = payload.split_once('\n').unwrap_or((payload.as_str(), ""));
    with_app(&mut data, |s, app| {
        if let Some(uid) = show(s, account_id, message) {
            ui_main::open_uid(s, &mut info, &app, uid);
        }
    });
    info.raise_window();
    Update::RefreshDomAllWindows
}

/// Shows the Inbox of `account_id`; the message `message` to open in it, if it is there still.
pub(crate) fn show(s: &mut MailApp, account_id: &str, message: &str) -> Option<u32> {
    let index = s.accounts.iter().position(|account| account.id == account_id)?;
    s.module = 0;
    s.backstage = None;
    s.search.clear();
    s.scope = 0;
    if s.current != Some(index) {
        s.show_account(index);
    }
    s.show_folder(INBOX);
    s.reload_messages();
    let entry = s.entries.iter().find(|entry| !message.is_empty() && key_of(entry) == message)?;
    Some(entry.uid)
}

#[cfg(test)]
#[path = "announce_test.rs"]
mod announce_test;
