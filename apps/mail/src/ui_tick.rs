//! The main window's clock. A mail client that waits for a click to look for mail is no mail
//! client: every few seconds the clock decides whether to set the marks made here on the server
//! (a few seconds after the last one, so a run of messages opened one after the other is one
//! connection) or to run Send / Receive by itself (every few minutes, each account in turn).
//!
//! [`Clock::plan`] decides and is pure: tested without a window. [`start`] and `on_tick` are
//! the timer. While a phone shows another app the system says when to look (`on_lifecycle`): the
//! clock of a sleeping phone stands still.

use std::{
    collections::BTreeSet,
    time::{Duration as Wait, Instant},
};

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    dom::LifecycleEvent,
    prelude::*,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};

use crate::{with_app, MailApp, SyncState};

/// How often the clock looks.
const TICK_MS: u64 = 2000;
/// How long after the last mark the marks are set on the server.
pub(crate) const MARKS_DELAY: Wait = Wait::from_secs(6);
/// How long an account waits for its next Send / Receive.
pub(crate) const AUTO_INTERVAL: Wait = Wait::from_secs(300);
/// How long after the start the first Send / Receive runs.
const FIRST_SYNC: Wait = Wait::from_secs(3);

/// What the clock does at a tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Tick {
    Nothing,
    /// Set the marks of the folder `folder` of the account `account` on the server.
    PushMarks { account: String, folder: String },
    /// Bring the folder `folder` of the account `account` up to date: the watch saw it change.
    Refresh { account: String, folder: String },
    /// Run Send / Receive of the account.
    SendReceive { account: String },
}

/// An account as the clock sees it.
pub(crate) struct Candidate<'a> {
    pub(crate) id: &'a str,
    /// Its secret is in memory: no keyring read is needed to sign in.
    pub(crate) has_secret: bool,
}

/// The clock's memory.
pub(crate) struct Clock {
    /// Whether Send / Receive runs by itself (not in a screenshot run, a test, or the sample).
    pub(crate) auto: bool,
    /// Folders with marks not set on the server yet: (account id, folder key), in the order made.
    dirty: Vec<(String, String)>,
    /// Folders the watch saw change and that are not brought up to date yet, in the order seen.
    changed: Vec<(String, String)>,
    marks_due: Option<Instant>,
    next_auto: Instant,
    next_account: usize,
    /// Accounts whose secret the clock asked the keyring for already: once per run, so a locked
    /// keyring is not asked again every five minutes.
    asked: BTreeSet<String>,
    /// Accounts whose Send / Receive the user's own Send needs now: mail waits in their Outbox for a
    /// password only the keyring has.
    wanted: Vec<String>,
    /// When each command on a server that runs now started (a move, a delete, a push of marks).
    running: Vec<Instant>,
}

/// How long a command on a server may run before the clock stops waiting for it: a thread that is
/// gone (a panic in a build that aborts does not leave one, but a hung connection does) must not
/// keep Send / Receive and the marks from going for ever. The connections time out well before.
pub(crate) const COMMAND_LIMIT: Wait = Wait::from_secs(600);

impl Clock {
    #[must_use]
    pub(crate) fn new(now: Instant, auto: bool) -> Clock {
        Clock {
            auto,
            dirty: Vec::new(),
            changed: Vec::new(),
            marks_due: None,
            next_auto: now + FIRST_SYNC,
            next_account: 0,
            asked: BTreeSet::new(),
            wanted: Vec::new(),
            running: Vec::new(),
        }
    }

    /// A mark was made in `folder` of `account`: it is set on the server [`MARKS_DELAY`] after
    /// the last one.
    pub(crate) fn marked(&mut self, now: Instant, account: &str, folder: &str) {
        let entry = (account.to_string(), folder.to_string());
        if !self.dirty.contains(&entry) {
            self.dirty.push(entry);
        }
        self.marks_due = Some(now + MARKS_DELAY);
    }

    /// Send / Receive of `account` runs at the next tick that has nothing else on the server to wait for,
    /// whether or not it reads the keyring: the user pressed Send.
    pub(crate) fn want(&mut self, account: &str) {
        if !self.wanted.iter().any(|a| a == account) {
            self.wanted.push(account.to_string());
        }
    }

    /// The system gives the app a moment in the background: each of `accounts` has its Send / Receive now, one after the other.
    pub(crate) fn look_now<'a>(&mut self, accounts: impl IntoIterator<Item = &'a str>) {
        if self.auto {
            accounts.into_iter().for_each(|account| self.want(account));
        }
    }

    /// The watch saw `folder` of `account` change: it is brought up to date at the next tick that has
    /// nothing else on the server to wait for. Many changes of one folder make one refresh.
    pub(crate) fn folder_changed(&mut self, account: &str, folder: &str) {
        let entry = (account.to_string(), folder.to_string());
        if !self.changed.contains(&entry) {
            self.changed.push(entry);
        }
    }

    /// A command on a server starts.
    pub(crate) fn started(&mut self, now: Instant) {
        self.running.push(now);
    }

    /// The oldest command on a server ended: it answered, or failed, or was stopped.
    pub(crate) fn finished(&mut self) {
        if !self.running.is_empty() {
            self.running.remove(0);
        }
    }

    /// What to do at `now`. `syncing`: Send / Receive runs or waits for the keyring. The marks
    /// come first; Send / Receive goes to the accounts in turn, and one that needs the keyring
    /// is asked once per run.
    pub(crate) fn plan(&mut self, now: Instant, syncing: bool, accounts: &[Candidate<'_>]) -> Tick {
        // A command that has run longer than the limit is given up: its answer, if it comes, is welcome.
        self.running.retain(|since| now.saturating_duration_since(*since) < COMMAND_LIMIT);
        if syncing || !self.running.is_empty() {
            return Tick::Nothing;
        }
        if !self.wanted.is_empty() {
            return Tick::SendReceive {
                account: self.wanted.remove(0),
            };
        }
        if self.marks_due.is_some_and(|due| now >= due) {
            if !self.dirty.is_empty() {
                let (account, folder) = self.dirty.remove(0);
                if self.dirty.is_empty() {
                    self.marks_due = None;
                }
                return Tick::PushMarks { account, folder };
            }
            self.marks_due = None;
        }
        if !self.changed.is_empty() {
            let (account, folder) = self.changed.remove(0);
            return Tick::Refresh { account, folder };
        }
        if !self.auto || accounts.is_empty() || now < self.next_auto {
            return Tick::Nothing;
        }
        // The account whose turn it is, or the next one that can sign in without a keyring read
        // this run has not made.
        for _ in 0..accounts.len() {
            let account = &accounts[self.next_account % accounts.len()];
            self.next_account += 1;
            if account.has_secret || self.asked.insert(account.id.to_string()) {
                self.next_auto = now + AUTO_INTERVAL / u32::try_from(accounts.len()).unwrap_or(1);
                return Tick::SendReceive {
                    account: account.id.to_string(),
                };
            }
        }
        self.next_auto = now + AUTO_INTERVAL;
        Tick::Nothing
    }
}

/// Starts the window's clock (the main window's create callback).
pub(crate) fn start(info: &mut CallbackInfo, app: &RefAny) {
    info.set_lifecycle_handler(app.clone(), on_lifecycle);
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_tick, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS))),
    );
}

/// The app's life: a phone lets the app look for mail now and then while it is not on the screen
/// (`azul_appkit::background`).
extern "C" fn on_lifecycle(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let event = info.get_lifecycle_event().into_option();
    with_app(&mut data, |s, _| match event {
        Some(LifecycleEvent::Paused) => s.kept_kev.away(true),
        Some(LifecycleEvent::Resumed) => s.kept_kev.away(false),
        Some(LifecycleEvent::LowMemory) => s.kept_kev.let_go(),
        _ => {}
    });
    if event != Some(LifecycleEvent::CheckNow) {
        return Update::DoNothing;
    }
    with_app(&mut data, |s, app| {
        // a Send / Receive that hangs since the last look would keep this one from starting
        crate::stop_sync(s, &mut info);
        // nobody is there to open a locked keyring
        let ready: Vec<String> =
            s.accounts.iter().filter(|account| !crate::needs_keyring_read(s, account)).map(|account| account.id.clone()).collect();
        s.clock.look_now(ready.iter().map(String::as_str));
        tick(s, &mut info, app);
    });
    Update::DoNothing
}

extern "C" fn on_tick(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut callback_info = info.callback_info;
    let changed = with_app(&mut data, |s, app| {
        // the model that sorted mail goes when nothing asked it for the time of the settings
        s.kept_kev.let_go_if_idle(azul_localai::keep::now_ms(), azul_appkit::ai_page::settings_of_ref(&s.kit).idle_minutes);
        tick(s, &mut callback_info, app)
    })
    .unwrap_or(false);
    if changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// One tick; whether the window has to be drawn again.
fn tick(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) -> bool {
    let syncing = matches!(s.sync, SyncState::Running { .. } | SyncState::Waiting(_));
    // The start reads no password: the timer takes an account that needs the keyring only after the
    // person's own action opened it (Send / Receive, a sign-in, a copy of mail).
    let opened = s.keyrings.gate().is_open();
    // "In the background" is the person's word that their passwords are read without them: on the phones that have the setting no
    // read of them asks anything. Else the app would look for mail in the background with none of them.
    if !opened && azul_appkit::background::chosen(&s.kit) != azul_appkit::background::InBackground::Off {
        // (the first read opens the gate)
        let unread: Vec<String> =
            s.accounts.iter().filter(|account| crate::needs_keyring_read(s, account)).map(|account| account.id.clone()).collect();
        s.clock.look_now(unread.iter().map(String::as_str));
    }
    let candidates: Vec<Candidate<'_>> = s
        .accounts
        .iter()
        .filter(|account| opened || !crate::needs_keyring_read(s, account))
        .map(|account| Candidate {
            id: account.id.as_str(),
            has_secret: s.secrets.contains_key(&account.id) || account.is_on_servers(),
        })
        .collect();
    let plan = s.clock.plan(Instant::now(), syncing, &candidates);
    let redraw = match plan {
        Tick::Nothing => false,
        Tick::PushMarks { account, folder } => {
            crate::spawn_imap_for(s, info, app.clone(), &account, crate::ImapAction::PushMarks { folder })
        }
        Tick::Refresh { account, folder } => {
            crate::spawn_imap_for(s, info, app.clone(), &account, crate::ImapAction::Refresh { folder })
        }
        Tick::SendReceive { account } => {
            crate::start_sync_for(s, info, app.clone(), &account);
            true
        }
    };
    // The watch for the folder the window shows follows what the window shows.
    crate::ui_watch::follow(s, info, &app) || redraw || new_day(s, crate::local_today())
}

/// Midnight passed while the window was open: "Today" and "Yesterday" in the list, the times beside the
/// messages and the To-Do bar's calendar are the new day's. Whether anything changed.
fn new_day(s: &mut MailApp, today: (u32, u32, u32)) -> bool {
    if s.today == today {
        return false;
    }
    // The calendar follows only when it showed the day that is over, not a day the user picked.
    if s.calendar == s.today {
        s.calendar = today;
    }
    s.today = today;
    s.rebuild_view();
    true
}

#[cfg(test)]
#[path = "ui_tick_test.rs"]
mod ui_tick_test;
