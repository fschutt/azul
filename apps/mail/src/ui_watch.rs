//! The thread that waits for the server to say that the shown folder changed (`imap_watch.rs`), and
//! what the window does with the news: the clock brings the folder up to date at its next tick
//! (`ui_tick.rs`). The watch follows what the window shows: the shown folder of the shown IMAP or JMAP
//! account, on a desktop, once the account has signed in. A phone has one when the app runs on in the
//! background (`azul_appkit::background`), for the Inbox (see `imap_watch.rs`).
//! An IMAP server says it with IDLE for the folder. A JMAP server says it with its event stream for the
//! whole account (`event_stream.rs`), so the Inbox is brought up to date too, where it is not the folder
//! that shows. A server without IDLE or push, or a connection that breaks, leaves the five-minute
//! Send / Receive.

use std::{
    collections::BTreeSet,
    time::{Duration as Wait, Instant},
};

use azul::{option::OptionThreadSendMsg, prelude::*};

use crate::{
    event_stream::JmapPush,
    imap_client::ImapSource,
    imap_watch::{self, Ended},
    store::{self, FolderState, MailStore},
    with_app, ImapContext, MailApp,
};

/// The local key of the Inbox: where new mail arrives.
const INBOX: &str = "inbox";

/// How long after a connection broke the watch is tried again.
const RETRY: Wait = Wait::from_secs(60);

/// What the window wants watched: (account id, folder key).
pub(crate) type Target = (String, String);

/// What the window shows, for [`wanted`].
pub(crate) struct Shown<'a> {
    pub(crate) account: &'a str,
    /// An IMAP or JMAP account (an Azlin drive has neither IDLE nor push).
    pub(crate) pushes: bool,
    /// Its secret is in memory: the watch signs in with it.
    pub(crate) has_secret: bool,
    pub(crate) folder: &'a str,
    /// A folder of files that Send / Receive keeps (the Outbox is no folder of the server's).
    pub(crate) synced: bool,
}

/// The folder to watch, or none: not in an app that `sleeps` when another one is on the screen (a phone's),
/// not in a run that is a test or a picture, and only for an IMAP or JMAP account that has signed in.
pub(crate) fn wanted(sleeps: bool, auto: bool, shown: Option<&Shown<'_>>) -> Option<Target> {
    let shown = shown?;
    (!sleeps && auto && shown.pushes && shown.has_secret && shown.synced)
        .then(|| (shown.account.to_string(), shown.folder.to_string()))
}

/// The folder of the shown account that is watched: on a phone the Inbox, whichever shows, because the watch runs on when none does.
pub(crate) fn watched_folder(phone: bool, shown: Option<&str>) -> Option<&str> {
    if phone {
        Some(INBOX)
    } else {
        shown
    }
}

/// The running watch and what went wrong with the last ones.
#[derive(Default)]
pub(crate) struct Watching {
    current: Option<Running>,
    /// Accounts whose server has no IDLE: not tried again in this run.
    no_idle: BTreeSet<String>,
    /// A watch that broke is tried again after this.
    retry_at: Option<Instant>,
}

struct Running {
    thread: ThreadId,
    target: Target,
}

/// What [`Watching::step`] asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// Stop the running watch (it may be replaced).
    Stop,
    /// Start a watch (after the old one was stopped).
    Start(Target),
}

impl Watching {
    /// What to do now that `wanted` is what the window wants watched.
    pub(crate) fn step(&mut self, now: Instant, wanted: Option<Target>) -> Vec<Step> {
        let wanted = wanted.filter(|(account, _)| !self.no_idle.contains(account));
        let running = self.current.as_ref().map(|r| &r.target);
        if running == wanted.as_ref() {
            return Vec::new();
        }
        let mut steps = Vec::new();
        if running.is_some() {
            steps.push(Step::Stop);
        }
        if let Some(target) = wanted {
            if self.retry_at.is_none_or(|at| now >= at) {
                steps.push(Step::Start(target));
            }
        }
        steps
    }

    /// The thread `thread` watches `target` now.
    fn started(&mut self, thread: ThreadId, target: Target) {
        self.current = Some(Running { thread, target });
        self.retry_at = None;
    }

    /// The running watch is stopped: its late words are no news.
    fn stopped(&mut self) -> Option<ThreadId> {
        self.current.take().map(|running| running.thread)
    }

    fn is_current(&self, thread: ThreadId) -> bool {
        self.current.as_ref().is_some_and(|r| r.thread == thread)
    }

    /// The watch of `thread` ended: because the server has no IDLE (never tried again for the account),
    /// or because the connection broke (tried again after a minute).
    fn ended(&mut self, now: Instant, thread: ThreadId, account: &str, unsupported: bool) {
        if !self.is_current(thread) {
            return;
        }
        self.current = None;
        if unsupported {
            self.no_idle.insert(account.to_string());
        } else {
            self.retry_at = Some(now + RETRY);
        }
    }
}

/// Whether the account's server says its news over one connection for the whole account (JMAP), not for a folder
/// (IMAP).
fn account_wide(account: &crate::account::Account) -> bool {
    matches!(account.protocol, crate::account::Protocol::Jmap { .. })
}

/// What the watch thread starts with.
#[derive(Clone)]
struct Job {
    thread: ThreadId,
    context: ImapContext,
    folder: String,
}

/// What the watch thread says.
#[derive(Clone)]
struct Message {
    thread: ThreadId,
    account: String,
    folder: String,
    /// The news is for the whole account.
    wide: bool,
    event: Event,
}

#[derive(Clone)]
enum Event {
    Changed,
    Ended { unsupported: bool, why: String },
}

/// Makes the running watch the one the window wants (the clock's tick calls it); whether the window
/// has to be drawn again (never: a watch starts without showing anything).
pub(crate) fn follow(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny) -> bool {
    let phone = s.form == azul::widgets::FormFactor::Phone;
    let shown = s.current_account().and_then(|account| {
        let folder = watched_folder(phone, s.folder.as_deref())?;
        Some(Shown {
            account: account.id.as_str(),
            pushes: !account.is_azlin()
                && matches!(account.protocol, crate::account::Protocol::Imap | crate::account::Protocol::Jmap { .. }),
            has_secret: s.secrets.contains_key(&account.id),
            folder,
            synced: folder != crate::listing::OUTBOX_KEY,
        })
    });
    let sleeps = phone && azul_appkit::background::chosen(&s.kit) != azul_appkit::background::InBackground::Always;
    let wanted = wanted(sleeps, s.clock.auto, shown.as_ref());
    for step in s.watching.step(Instant::now(), wanted) {
        match step {
            Step::Stop => {
                if let Some(thread) = s.watching.stopped() {
                    info.stop_thread(thread);
                }
            }
            Step::Start((account, folder)) => {
                let Some(context) = ImapContext::of(s, &account) else {
                    continue;
                };
                let thread = ThreadId::unique();
                let job = Job {
                    thread,
                    context,
                    folder: folder.clone(),
                };
                s.watching.started(thread, (account, folder));
                info.add_thread(thread, Thread::create(RefAny::new(job), app.clone(), watch_thread));
            }
        }
    }
    false
}

extern "C" fn watch_thread(mut init: RefAny, mut sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some(job) = init.downcast_ref::<Job>().map(|job| Job::clone(&job)) else {
        return;
    };
    let say = |sender: &mut ThreadSender, event: Event| {
        sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
            refany: RefAny::new(Message {
                thread: job.thread,
                account: job.context.account.id.clone(),
                folder: job.folder.clone(),
                wide: account_wide(&job.context.account),
                event,
            }),
            callback: WriteBackCallback {
                cb: on_watch_event,
                ctx: OptionRefAny::None,
            },
        }))
    };
    let result = crate::imap_actions::guarded(|| {
        let roots = azul_appkit::ui::trusted_roots_pem();
        let mut stopped = false;
        let mut stop = || {
            while let OptionThreadSendMsg::Some(message) = receiver.recv() {
                if matches!(message, ThreadSendMsg::TerminateThread) {
                    stopped = true;
                }
            }
            stopped
        };
        let mut changed = || say(&mut sender, Event::Changed);
        let ended = if account_wide(&job.context.account) {
            let mut push = JmapPush::connect(
                &job.context.account,
                &job.context.secret,
                crate::sources::jmap_transport(),
                Some(&roots),
                job.context.extra_ca.as_deref(),
            )
            .map_err(|e| e.to_string())?;
            imap_watch::watch(&mut push, &job.folder, imap_watch::SLICE, &mut stop, &mut changed)
        } else {
            let store = MailStore::new(job.context.store_root.clone());
            // The server's name of the folder is in the state its last sync wrote.
            let name = store
                .get(&store::state_key(&job.folder))
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| FolderState::from_json(&text))
                .map(|state| state.server_name)
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| String::from("the folder has not been synced yet"))?;
            let mut source = ImapSource::connect_remembering(
                &job.context.account,
                &job.context.secret,
                Some(&roots),
                job.context.extra_ca.as_deref(),
                &job.context.tls_memory,
            )
            .map_err(|e| e.to_string())?;
            imap_watch::watch(&mut source, &name, imap_watch::SLICE, &mut stop, &mut changed)
        };
        match ended {
            Ok(Ended::Unsupported) => Ok(1),
            Ok(Ended::Stopped) => Ok(0),
            Err(e) => Err(e.to_string()),
        }
    });
    // A watch the window stopped says nothing more.
    match result {
        Ok(0) => {}
        Ok(_) => {
            say(&mut sender, Event::Ended { unsupported: true, why: String::new() });
        }
        Err(why) => {
            say(&mut sender, Event::Ended { unsupported: false, why });
        }
    }
}

extern "C" fn on_watch_event(mut app: RefAny, mut payload: RefAny, _info: CallbackInfo) -> Update {
    let Some((thread, account, folder, wide, event)) = payload
        .downcast_ref::<Message>()
        .map(|m| (m.thread, m.account.clone(), m.folder.clone(), m.wide, m.event.clone()))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, _| {
        if !s.watching.is_current(thread) {
            return;
        }
        match event {
            Event::Changed => {
                s.clock.folder_changed(&account, &folder);
                // New mail arrives in the Inbox, whichever folder shows.
                if wide && folder != INBOX {
                    s.clock.folder_changed(&account, INBOX);
                }
            }
            Event::Ended { unsupported, why } => {
                if !why.is_empty() {
                    eprintln!("[azmail] the watch of {folder} ended: {why}");
                }
                s.watching.ended(Instant::now(), thread, &account, unsupported);
            }
        }
    });
    Update::DoNothing
}

#[cfg(test)]
#[path = "ui_watch_test.rs"]
mod ui_watch_test;
