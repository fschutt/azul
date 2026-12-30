//! X11 clipboard integration via `x11-clipboard` (handles CLIPBOARD and PRIMARY on a worker
//! thread -- see [`worker`]).
//!
//! - Reads probe [`PROBE_TARGETS`] rather than querying `TARGETS` because `x11-clipboard` 0.9.3's
//!   `Clipboard::load` rejects `ATOM`-typed `TARGETS` replies (`Error::UnexpectedType`), stopping on
//!   the first timeout when an owner is dead. Unlisted private formats cannot be recovered as
//!   `RichItem::Unknown` without `x11rb` or a `TARGETS`-tolerant fork.
//! - Writes publish plain UTF-8 text only (`x11-clipboard` stores one `(target, value)` per
//!   selection and answers `TARGETS` with that single target). A secret needs a second flavour, the
//!   one that says so: it has an owner of its own (`secret_owner.rs`).
//! - `INCR` (>~256 KB) is handled internally by `Clipboard::load`; because `SizeHint::AtLeast` is
//!   not surfaced, [`MAX_FLAVOR_BYTES`] is enforced post-read.

use std::{
    sync::{
        mpsc::{self, Sender, SyncSender},
        Mutex, MutexGuard, OnceLock,
    },
    time::Duration,
};

use rich_clipboard::{ClipboardItem, ClipboardPayload, Flavor, Platform};
use x11_clipboard::Clipboard;

use super::{
    super::super::common::{
        clipboard::{ClipboardCopy, Published, Secrecy, MAX_FLAVOR_BYTES},
        debug_server::LogCategory,
    },
    secret_owner,
};
use crate::{log_debug, log_warn};

/// Selection targets probed in `Flavor::read_rank` order (richest first).
///
/// Kept short because each entry is an X round trip; `text/plain;charset=utf-8` and legacy
/// `UTF8_STRING` act as universal plain-text fallbacks.
const PROBE_TARGETS: &[&str] = &[
    "text/uri-list",
    "text/rtf",
    "text/html",
    "image/png",
    "text/plain;charset=utf-8",
    "UTF8_STRING",
];

/// UI-thread timeout waiting on the clipboard worker for a selection read.
///
/// Selection reads are IPC to another process that may be wedged or gone after exit, so reads run
/// off the UI thread with a short deadline (live owners answer in milliseconds; dead ones cost
/// a brief hitch rather than stalling the event loop).
const PASTE_UI_DEADLINE: Duration = Duration::from_millis(400);

/// Per-selection worker timeout, bounded so reads do not hold the clipboard mutex against writes.
const SELECTION_LOAD_TIMEOUT: Duration = Duration::from_millis(600);

/// UI-thread timeout waiting on the clipboard worker for a copy.
///
/// A copy costs a few round trips to the X server, no other program has to answer. It waits longer than one read of the worker
/// ([`SELECTION_LOAD_TIMEOUT`]), so that a paste from a dead program just before does not make a copy fail.
const COPY_UI_DEADLINE: Duration = Duration::from_millis(800);

/// Process-wide persistent X11 clipboard owner. Only for the worker thread: the first use connects to the X server, and so does the
/// next one after a failure or a connection that ended ([`Connection::Renew`]).
///
/// `x11_clipboard::Clipboard` spawns the background thread that owns the X selection; dropping it
/// closes `_drop_fd` and immediately loses the selection. Keeping one `Send` instance alive in a
/// static `Mutex` lets `store()` update served contents across calls.
fn clipboard() -> Option<MutexGuard<'static, Option<Clipboard>>> {
    static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);
    let mut held = CLIPBOARD.lock().ok()?;
    if held.is_none() {
        *held = connect();
    }
    Some(held)
}

fn connect() -> Option<Clipboard> {
    match Clipboard::new() {
        Ok(clipboard) => Some(clipboard),
        // Not a warning: a Wayland session without XWayland comes by here with every paste of an empty clipboard.
        Err(why) => {
            log_debug!(
                LogCategory::Resources,
                "[X11] no connection for the clipboard: {why}"
            );
            None
        }
    }
}

/// Last text copied by this process; used as fallback in [`get_clipboard_content`] when an
/// immediate paste runs before X handoff completes or if the selection read is empty.
static LAST_WRITTEN: Mutex<Option<String>> = Mutex::new(None);

/// Separate fallback cell for PRIMARY so middle-click pastes selected text rather than copied text.
static LAST_PRIMARY: Mutex<Option<String>> = Mutex::new(None);

/// Updates the in-process PRIMARY fallback (shared by [`write_copy`] and
/// [`write_to_primary`]).
fn park_primary(text: &str) {
    if let Ok(mut parked) = LAST_PRIMARY.lock() {
        *parked = Some(text.to_owned());
    }
}

/// Puts a copy on CLIPBOARD (Ctrl+C/V) and, when it is no secret, on PRIMARY (middle-click).
///
/// The round trips to the X server happen on the worker thread. The UI thread waits for the answer, at most
/// [`COPY_UI_DEADLINE`]: a cut deletes its text on [`Published::Done`], so that has to mean that the X server named our window as
/// the owner of CLIPBOARD (ICCCM 2.1: claim it, then ask who owns it). No answer in time counts as [`Published::Refused`]: the
/// text stays where it is, also when the copy arrives on the clipboard a moment later.
pub fn write_copy(copy: &ClipboardCopy) -> Published {
    let Some(text) = copy.plain_text() else {
        return Published::Refused;
    };
    // A clone, so that nobody waits for the worker behind the lock of its handle.
    let Some(sender) = worker().map(|sender| Sender::clone(&sender)) else {
        return Published::Refused;
    };
    match copy.secrecy() {
        // A copy claims PRIMARY too, so both cells answer for it.
        Secrecy::Ordinary => park_primary(&text),
        Secrecy::Secret => {}
    }
    commit_copy(&LAST_WRITTEN, &sender, &text, COPY_UI_DEADLINE, |reply| {
        job_for(copy, &text, reply)
    })
}

/// The work that puts `copy`, whose text is `text`, on the selections, and says on `reply` what became of it.
fn job_for(copy: &ClipboardCopy, text: &str, reply: SyncSender<Published>) -> ClipboardJob {
    match copy.secrecy() {
        Secrecy::Ordinary => ClipboardJob::Store {
            text: text.to_owned(),
            reply,
        },
        Secrecy::Secret => ClipboardJob::StoreSecret {
            copy: copy.clone(),
            reply,
        },
    }
}

/// Parks `text` in-process, hands `job` to the worker and waits at most `deadline` for its answer.
fn commit_copy(
    park: &Mutex<Option<String>>,
    sender: &Sender<ClipboardJob>,
    text: &str,
    deadline: Duration,
    job: impl FnOnce(SyncSender<Published>) -> ClipboardJob,
) -> Published {
    // Park before queuing, so that a paste inside this process finds the text whatever the X server does.
    match park.lock() {
        Ok(mut parked) => *parked = Some(text.to_owned()),
        Err(_) => return Published::Refused,
    }
    let (reply, answer) = mpsc::sync_channel(1);
    if sender.send(job(reply)).is_err() {
        return Published::Refused;
    }
    match answer.recv_timeout(deadline) {
        Ok(published) => published,
        Err(why) => {
            log_warn!(
                LogCategory::Resources,
                "[X11] the clipboard did not take a copy within {deadline:?}: {why}"
            );
            Published::Refused
        }
    }
}

/// Claims only the PRIMARY selection on text selection without overwriting CLIPBOARD.
/// Queued to the worker so selection mouse-releases cannot block on the clipboard mutex; `Ok`
/// means queued rather than X-owned.
pub fn write_to_primary(text: &str) -> Result<(), ClipboardError> {
    let sender = worker().ok_or(ClipboardError::InitFailed)?;
    park_primary(text);
    sender
        .send(ClipboardJob::ClaimPrimary(text.to_string()))
        .map_err(|_| ClipboardError::WriteFailed)
}

/// Which selection a read targets.
#[derive(Debug, Copy, Clone)]
enum SelectionKind {
    /// CLIPBOARD (Ctrl+C/V), falling back to PRIMARY when it is empty.
    Clipboard,
    /// PRIMARY only (middle-click paste).
    Primary,
}

/// Work handed to the clipboard thread.
#[derive(Debug)]
enum ClipboardJob {
    /// Read a selection and answer on `reply`.
    Load {
        kind: SelectionKind,
        reply: SyncSender<Option<String>>,
    },
    /// Read all supported targets offered by the selection on the worker thread.
    LoadPayload {
        reply: SyncSender<Option<ClipboardPayload>>,
    },
    /// Take ownership of PRIMARY with this text (fire and forget).
    ClaimPrimary(String),
    /// Take ownership of CLIPBOARD and PRIMARY with this text. `reply` hears about CLIPBOARD.
    Store {
        text: String,
        reply: SyncSender<Published>,
    },
    /// Take ownership of CLIPBOARD alone with this secret, marked as one.
    StoreSecret {
        copy: ClipboardCopy,
        reply: SyncSender<Published>,
    },
}

/// Handle to the single lazily spawned clipboard worker thread (serializes X reads/writes so slow
/// owners cannot accumulate threads).
fn worker() -> Option<MutexGuard<'static, Sender<ClipboardJob>>> {
    static WORKER: OnceLock<Mutex<Sender<ClipboardJob>>> = OnceLock::new();
    let m = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<ClipboardJob>();
        let _ = std::thread::Builder::new()
            .name("azul-x11-clipboard".to_string())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    match job {
                        // A reply nobody is waiting for any more (the UI thread
                        // hit its deadline and dropped the receiver) is
                        // discarded, not an error.
                        ClipboardJob::Load { kind, reply } => {
                            let _ = reply.try_send(load_selection(kind));
                        }
                        ClipboardJob::LoadPayload { reply } => {
                            let _ = reply.try_send(load_selection_payload());
                        }
                        ClipboardJob::ClaimPrimary(text) => claim_primary(&text),
                        ClipboardJob::Store { text, reply } => {
                            // drop: after the deadline nobody waits for the answer any more
                            let _ = reply.try_send(store_clipboard(&text));
                            // The cut waits for CLIPBOARD only.
                            claim_primary(&text);
                        }
                        ClipboardJob::StoreSecret { copy, reply } => {
                            // drop: after the deadline nobody waits for the answer any more
                            let _ = reply.try_send(after_claim(secret_owner::claim(&copy)));
                        }
                    }
                }
            });
        Mutex::new(tx)
    });
    m.lock().ok()
}

/// What a claim of CLIPBOARD means for the copy. Both ways of claiming ask the X server afterwards who owns it, and fail when
/// that is not their own window (`Error::Owner`, `SecretError::Taken`).
///
/// A secret that cannot be offered with its mark is refused too: the way of an ordinary copy would leave the password in every
/// history.
fn after_claim<E: std::fmt::Display>(claimed: Result<(), E>) -> Published {
    match claimed {
        Ok(()) => Published::Done,
        Err(why) => {
            log_warn!(
                LogCategory::Resources,
                "[X11] a copy is not on the clipboard, other programs will not see it: {why}"
            );
            Published::Refused
        }
    }
}

/// What to do with the connection to the X server after a claim or a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Connection {
    Keep,
    /// It works no more: XWayland was started again, for example. Kept, it would refuse every cut until the app ends.
    Renew,
}

fn connection_after(claimed: &Result<(), x11_clipboard::error::Error>) -> Connection {
    match claimed {
        // The X server answered, also when it named another owner.
        Ok(()) | Err(x11_clipboard::error::Error::Owner) => Connection::Keep,
        Err(_) => Connection::Renew,
    }
}

/// A read fails for many reasons that say nothing about the server: the owner of the selection is slow, or answers with another
/// type. Then the connection stays, for a copy of our own may be offered on it. Only an end of the connection itself renews it.
fn connection_after_read<T>(read: &Result<T, x11_clipboard::error::Error>) -> Connection {
    use x11_clipboard::error::Error;
    use x11rb::errors::{ReplyError, ReplyOrIdError};
    match read {
        Err(
            Error::XcbConnection(_)
            | Error::XcbReply(ReplyError::ConnectionError(_))
            | Error::XcbReplyOrId(ReplyOrIdError::ConnectionError(_)),
        ) => Connection::Renew,
        Ok(_) | Err(_) => Connection::Keep,
    }
}

/// Reads with the connection of `held`. When it ends during the read, `connect` makes a new one and the read runs once more, so
/// that the paste itself gets the text and not only the next one.
fn read_with<C, R>(
    held: &mut Option<C>,
    connect: impl FnOnce() -> Option<C>,
    read: impl Fn(&C) -> (Option<R>, Connection),
) -> Option<R> {
    let (got, after) = read(held.as_ref()?);
    match after {
        Connection::Keep => return got,
        Connection::Renew => *held = connect(),
    }
    let (got, after) = read(held.as_ref()?);
    match after {
        Connection::Keep => {}
        // The next use connects again.
        Connection::Renew => *held = None,
    }
    got
}

/// Worker-thread copy into CLIPBOARD (blocking; never call on UI thread).
fn store_clipboard(text: &str) -> Published {
    let Some(mut held) = clipboard() else {
        return Published::Refused;
    };
    let Some(clipboard) = held.as_ref() else {
        return Published::Refused;
    };
    let claimed = clipboard.store(
        clipboard.setter.atoms.clipboard,
        clipboard.setter.atoms.utf8_string,
        text.as_bytes(),
    );
    match connection_after(&claimed) {
        Connection::Keep => {}
        // The next use connects again.
        Connection::Renew => *held = None,
    }
    after_claim(claimed)
}

/// Worker-thread side of a PRIMARY claim.
fn claim_primary(text: &str) {
    let Some(mut held) = clipboard() else {
        return;
    };
    let Some(clipboard) = held.as_ref() else {
        return;
    };
    let claimed = clipboard.store(
        clipboard.setter.atoms.primary,
        clipboard.setter.atoms.utf8_string,
        text.as_bytes(),
    );
    match connection_after(&claimed) {
        Connection::Keep => {}
        // The next use connects again.
        Connection::Renew => *held = None,
    }
    if let Err(why) = claimed {
        log_warn!(
            LogCategory::Resources,
            "[X11] failed to claim the PRIMARY selection: {why}"
        );
    }
}

/// Worker-thread selection read (blocking; never call on UI thread).
fn load_selection(kind: SelectionKind) -> Option<String> {
    read_with(&mut *clipboard()?, connect, |clipboard| {
        load_text(clipboard, kind)
    })
}

fn load_text(clipboard: &Clipboard, kind: SelectionKind) -> (Option<String>, Connection) {
    // Try CLIPBOARD first, then PRIMARY within a single request deadline.
    let targets = match kind {
        SelectionKind::Clipboard => vec![
            clipboard.getter.atoms.clipboard,
            clipboard.getter.atoms.primary,
        ],
        SelectionKind::Primary => vec![clipboard.getter.atoms.primary],
    };

    for selection in targets {
        let loaded = clipboard.load(
            selection,
            clipboard.getter.atoms.utf8_string,
            clipboard.getter.atoms.property,
            SELECTION_LOAD_TIMEOUT,
        );
        match connection_after_read(&loaded) {
            Connection::Keep => {}
            Connection::Renew => return (None, Connection::Renew),
        }
        let Ok(data) = loaded else {
            continue;
        };
        if let Ok(s) = String::from_utf8(data) {
            if !s.is_empty() {
                return (Some(s), Connection::Keep);
            }
        }
    }

    (None, Connection::Keep)
}

/// Worker-thread multi-flavor read (blocking; never call on UI thread).
///
/// Probes [`PROBE_TARGETS`] in order and aborts remaining probes on the first error/timeout so a
/// wedged owner does not multiply [`SELECTION_LOAD_TIMEOUT`] across all targets.
fn load_selection_payload() -> Option<ClipboardPayload> {
    read_with(&mut *clipboard()?, connect, load_flavors)
}

fn load_flavors(clipboard: &Clipboard) -> (Option<ClipboardPayload>, Connection) {
    let mut payload = ClipboardPayload::new(Platform::Unix);
    let mut seen: Vec<Flavor<'static>> = Vec::new();

    for target in PROBE_TARGETS {
        // Deduplicate alias targets (e.g. `UTF8_STRING` vs `text/plain;charset=utf-8`) before
        // issuing an X round trip.
        let flavor = Flavor::from_mime(target);
        if seen.contains(&flavor) {
            continue;
        }
        let atom = clipboard.getter.get_atom(target);
        match connection_after_read(&atom) {
            Connection::Keep => {}
            Connection::Renew => return (None, Connection::Renew),
        }
        let Ok(atom) = atom else {
            continue;
        };
        let loaded = clipboard.load(
            clipboard.getter.atoms.clipboard,
            atom,
            clipboard.getter.atoms.property,
            SELECTION_LOAD_TIMEOUT,
        );
        match connection_after_read(&loaded) {
            Connection::Keep => {}
            Connection::Renew => return (None, Connection::Renew),
        }
        let bytes = match loaded {
            Ok(bytes) => bytes,
            Err(_) => {
                // Owner failed/timed out; stop probing and return best flavors already collected.
                log_warn!(
                    LogCategory::Resources,
                    "[X11] selection owner stopped answering at target `{target}` — using the {} \
                     flavor(s) already read",
                    payload.len()
                );
                break;
            }
        };
        if bytes.is_empty() {
            // Target not offered. Cheap, and not an error.
            continue;
        }
        if bytes.len() as u64 > MAX_FLAVOR_BYTES {
            // Post-read cap only: `Clipboard::load` does not expose `INCR` size hints beforehand.
            log_warn!(
                LogCategory::Resources,
                "[X11] dropping selection target `{target}`: {} bytes exceeds the \
                 {MAX_FLAVOR_BYTES}-byte cap",
                bytes.len()
            );
            continue;
        }

        seen.push(flavor);
        payload.push(ClipboardItem::new(*target, bytes));
    }

    ((!payload.is_empty()).then_some(payload), Connection::Keep)
}

/// Reads all supported flavors from CLIPBOARD off the UI thread (bounded by [`PASTE_UI_DEADLINE`]),
/// falling back to [`LAST_WRITTEN`] when the selection is empty or times out.
pub fn read_payload() -> Option<ClipboardPayload> {
    let (reply, answer) = mpsc::sync_channel(1);
    {
        let sender = worker()?;
        sender.send(ClipboardJob::LoadPayload { reply }).ok()?;
    }
    let from_selection = match answer.recv_timeout(PASTE_UI_DEADLINE) {
        Ok(payload) => payload,
        Err(_) => {
            log_warn!(
                LogCategory::Resources,
                "[X11] selection owner did not answer within {PASTE_UI_DEADLINE:?} — pasting \
                 nothing"
            );
            None
        }
    };
    if let Some(payload) = from_selection {
        return Some(payload);
    }
    let parked = LAST_WRITTEN.lock().ok().and_then(|g| g.clone())?;
    rich_clipboard::encode(&rich_clipboard::RichItem::Text(parked), Platform::Unix).ok()
}

/// Hand a read to the worker and wait at most [`PASTE_UI_DEADLINE`] for it.
fn request(kind: SelectionKind) -> Option<String> {
    let (reply, answer) = mpsc::sync_channel(1);
    {
        let sender = worker()?;
        sender.send(ClipboardJob::Load { kind, reply }).ok()?;
    }
    await_selection_reply(&answer, PASTE_UI_DEADLINE)
}

/// Waits up to `deadline` for the clipboard worker's reply so a wedged owner cannot stall the
/// UI event loop.
fn await_selection_reply(
    answer: &mpsc::Receiver<Option<String>>,
    deadline: Duration,
) -> Option<String> {
    match answer.recv_timeout(deadline) {
        Ok(text) => text,
        Err(_) => {
            log_warn!(
                LogCategory::Resources,
                "[X11] selection owner did not answer within {:?} — pasting nothing",
                deadline
            );
            None
        }
    }
}

/// Reads text from CLIPBOARD (falling back to PRIMARY) off the UI thread within
/// [`PASTE_UI_DEADLINE`], returning `None` on timeout or empty selection.
pub fn get_clipboard_content() -> Option<String> {
    resolve_paste(
        request(SelectionKind::Clipboard),
        LAST_WRITTEN.lock().ok().and_then(|g| g.clone()),
    )
}

/// Prefers a non-empty live X selection over the local `parked` fallback so external copies win.
fn resolve_paste(from_selection: Option<String>, parked: Option<String>) -> Option<String> {
    from_selection.filter(|s| !s.is_empty()).or(parked)
}

/// Reads PRIMARY only (middle-click paste), falling back to `LAST_PRIMARY` so rapid middle-clicks
/// before worker handoff still succeed.
pub fn get_primary_content() -> Option<String> {
    resolve_paste(
        request(SelectionKind::Primary),
        LAST_PRIMARY.lock().ok().and_then(|g| g.clone()),
    )
}

#[derive(Debug, Copy, Clone)]
pub enum ClipboardError {
    InitFailed,
    WriteFailed,
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipboardError::InitFailed => write!(f, "failed to initialize X11 clipboard"),
            ClipboardError::WriteFailed => write!(f, "failed to write to X11 clipboard"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc, Mutex,
        },
        time::{Duration, Instant},
    };

    use super::{
        after_claim, await_selection_reply, commit_copy, connection_after, connection_after_read,
        job_for, read_with, resolve_paste, secret_owner::SecretError, ClipboardJob, Connection,
        COPY_UI_DEADLINE, PASTE_UI_DEADLINE, SELECTION_LOAD_TIMEOUT,
    };
    use crate::desktop::shell2::common::clipboard::{ClipboardCopy, Published};

    /// A copy of `text`, as a password field with a copy button makes it when `concealed`.
    fn copy_of(text: &str, concealed: bool) -> ClipboardCopy {
        ClipboardCopy::of(&azul_layout::managers::selection::ClipboardContent {
            plain_text: text.into(),
            concealed,
            ..Default::default()
        })
        .expect("a text can be copied")
    }

    /// XWayland was started again. The read of the old connection fails, and the same paste gets the text on a new one. The
    /// connection stayed until the next copy, and every paste until then was empty.
    ///
    /// Mutation: `connection_after_read` says `Keep` for each error.
    #[test]
    fn a_paste_after_the_x_server_was_started_again_gets_the_text() {
        use x11_clipboard::error::Error;
        use x11rb::errors::{ConnectionError, ReplyError};
        const OLD: u32 = 1;
        const NEW: u32 = 2;
        let read = |server: &u32| {
            let loaded = match *server {
                NEW => Ok("text"),
                _old => Err(Error::XcbReply(ReplyError::ConnectionError(
                    ConnectionError::UnknownError,
                ))),
            };
            let after = connection_after_read(&loaded);
            (loaded.ok(), after)
        };
        let mut held = Some(OLD);
        assert_eq!(read_with(&mut held, || Some(NEW), read), Some("text"));
        assert_eq!(held, Some(NEW));

        // The server is not there yet: the next paste connects.
        let mut held = Some(OLD);
        assert_eq!(read_with(&mut held, || Some(OLD), read), None);
        assert_eq!(held, None);
        let mut held = Some(OLD);
        assert_eq!(read_with(&mut held, || None, read), None);
        assert_eq!(held, None);
    }

    /// A slow owner or one that answers with another type: the server lives, and a copy of our own may be offered on this
    /// connection.
    #[test]
    fn a_slow_owner_does_not_cost_the_connection() {
        use x11_clipboard::error::Error;
        use x11rb::errors::ConnectionError;
        let after = |error| connection_after_read(&Err::<(), _>(error));
        assert_eq!(after(Error::Timeout), Connection::Keep);
        assert_eq!(after(Error::UnexpectedType(1)), Connection::Keep);
        assert_eq!(after(Error::Owner), Connection::Keep);
        assert_eq!(
            after(Error::XcbConnection(ConnectionError::UnknownError)),
            Connection::Renew
        );
        assert_eq!(connection_after_read(&Ok(())), Connection::Keep);
    }

    /// `x11-clipboard` can say nothing beside the text, so a secret must never go its way: a history would keep the password.
    #[test]
    fn a_copied_password_does_not_go_the_way_that_cannot_say_it_is_one() {
        let (reply, _answer) = mpsc::sync_channel(1);
        match job_for(&copy_of("hunter2", true), "hunter2", reply.clone()) {
            ClipboardJob::StoreSecret { copy, .. } => {
                assert_eq!(copy.plain_text().as_deref(), Some("hunter2"))
            }
            other => panic!("the password went out as {other:?}"),
        }
        match job_for(&copy_of("hello", false), "hello", reply) {
            ClipboardJob::Store { text, .. } => assert_eq!(text, "hello"),
            other => panic!("an ordinary text went out as {other:?}"),
        }
    }

    /// A silent or dead selection owner returns `None` at `deadline` instead of hanging.
    ///
    /// Negative control: replacing `answer.recv_timeout(deadline)` with `answer.recv()` hangs.
    #[test]
    fn a_dead_selection_owner_costs_only_the_deadline() {
        // Run the wait on a worker so a regression fails this test instead of
        // hanging the suite: the sender below stays alive for the whole test,
        // so a blocking receive would never return.
        let (keep_alive, answer) = mpsc::sync_channel::<Option<String>>(1);
        let (done_tx, done_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let started = Instant::now();
            let got = await_selection_reply(&answer, Duration::from_millis(80));
            let _ = done_tx.send((got, started.elapsed()));
        });

        let (got, elapsed) = done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a silent selection owner must not hold the caller forever");
        assert_eq!(got, None);
        assert!(
            elapsed < Duration::from_secs(2),
            "the UI thread waited {elapsed:?} on a silent owner"
        );
        drop(keep_alive);
    }

    /// A live owner answers promptly and its text is returned unchanged.
    #[test]
    fn a_live_selection_owner_is_pasted() {
        let (reply, answer) = mpsc::sync_channel(1);
        reply.send(Some("hello".to_string())).unwrap();

        assert_eq!(
            await_selection_reply(&answer, Duration::from_secs(5)),
            Some("hello".to_string())
        );
    }

    /// A cut of `text` with a worker that does `claim` for it on a thread of its own. Also gives back what was parked when the
    /// worker began.
    fn cut_with(
        text: &str,
        claim: impl FnOnce() -> Published + Send,
    ) -> (Published, Option<String>) {
        let park: &Mutex<Option<String>> = &Mutex::new(None);
        let (tx, rx) = mpsc::channel::<ClipboardJob>();
        std::thread::scope(|scope| {
            let parked = scope.spawn(move || match rx.recv() {
                Ok(ClipboardJob::Store { reply, .. }) => {
                    let parked = park.lock().unwrap().clone();
                    reply.send(claim()).expect("the cut waits for the answer");
                    parked
                }
                other => panic!("the copy never reached the worker: {other:?}"),
            });
            let copy = copy_of(text, false);
            let published = commit_copy(park, &tx, text, Duration::from_secs(5), |reply| {
                job_for(&copy, text, reply)
            });
            (published, parked.join().unwrap())
        })
    }

    /// The cut deletes its text only after the X server named our window as the owner. Before, "it is in the queue" was enough.
    #[test]
    fn a_cut_waits_for_the_owner_and_can_be_pasted_meanwhile() {
        let asked = AtomicBool::new(false);
        let (published, parked) = cut_with("cut me", || {
            std::thread::sleep(Duration::from_millis(30));
            asked.store(true, Ordering::SeqCst);
            after_claim(Ok::<(), SecretError>(()))
        });
        assert_eq!(published, Published::Done);
        assert!(
            asked.load(Ordering::SeqCst),
            "the answer came before the claim"
        );
        // Before any X traffic: a paste in this process at that moment finds the text.
        assert_eq!(resolve_paste(None, parked).as_deref(), Some("cut me"));
    }

    /// We claimed the clipboard, and the X server says that it belongs to another program: the text must stay in its document.
    #[test]
    fn a_cut_is_refused_when_the_owner_is_not_us() {
        let (published, _) = cut_with("cut me", || {
            after_claim(Err(x11_clipboard::error::Error::Owner))
        });
        assert_eq!(published, Published::Refused);
        assert!(
            !published.lets_a_cut_delete(),
            "the cut would delete the text"
        );
        assert_eq!(after_claim(Err(SecretError::Taken)), Published::Refused);
    }

    /// XWayland was started again: the connection from before fails every claim. It must not be kept, or every cut is refused
    /// until the app ends. Another owner is an answer of a living X server.
    #[test]
    fn a_dead_connection_is_not_kept_for_the_next_cut() {
        use x11_clipboard::error::Error;

        let ended = mpsc::SendError(1);
        assert_eq!(connection_after(&Err(Error::Set(ended))), Connection::Renew);
        assert_eq!(connection_after(&Err(Error::Lock)), Connection::Renew);
        assert_eq!(connection_after(&Err(Error::Owner)), Connection::Keep);
        assert_eq!(connection_after(&Ok(())), Connection::Keep);
    }

    /// A worker that hangs costs a cut the deadline and not its text, and so does one that is gone.
    #[test]
    fn a_cut_without_an_answer_is_refused() {
        let park = Mutex::new(None);
        let (tx, rx) = mpsc::channel::<ClipboardJob>();
        let copy = copy_of("cut me", false);
        let cut = || {
            commit_copy(&park, &tx, "cut me", Duration::from_millis(80), |reply| {
                job_for(&copy, "cut me", reply)
            })
        };

        let started = Instant::now();
        assert_eq!(cut(), Published::Refused);
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "the UI thread waited {elapsed:?}"
        );

        drop(rx);
        assert_eq!(cut(), Published::Refused);
    }

    /// CLIPBOARD and PRIMARY keep separate parked fallback cells (`LAST_WRITTEN` vs `LAST_PRIMARY`).
    ///
    /// Negative control: sharing `LAST_WRITTEN` across both selections.
    #[test]
    fn the_two_selections_do_not_share_a_parked_copy() {
        use super::{LAST_PRIMARY, LAST_WRITTEN};
        *LAST_WRITTEN.lock().unwrap() = Some("copied".to_string());
        *LAST_PRIMARY.lock().unwrap() = Some("selected".to_string());

        assert_eq!(
            resolve_paste(None, LAST_WRITTEN.lock().unwrap().clone()),
            Some("copied".to_string())
        );
        assert_eq!(
            resolve_paste(None, LAST_PRIMARY.lock().unwrap().clone()),
            Some("selected".to_string())
        );
    }

    /// Live X selection data overrides the local parked fallback.
    ///
    /// Negative control: `parked.or(from_selection)` in `resolve_paste`.
    #[test]
    fn a_live_selection_owner_beats_the_parked_copy() {
        assert_eq!(
            resolve_paste(Some("theirs".into()), Some("ours".into())),
            Some("theirs".to_string())
        );
        assert_eq!(
            resolve_paste(None, Some("ours".into())),
            Some("ours".to_string())
        );
        // An empty selection string falls through to the parked fallback.
        assert_eq!(
            resolve_paste(Some(String::new()), Some("ours".into())),
            Some("ours".to_string())
        );
        assert_eq!(resolve_paste(None, None), None);
    }

    /// `PASTE_UI_DEADLINE` and `SELECTION_LOAD_TIMEOUT` stay sub-second to avoid frame stalls.
    ///
    /// Negative control: restoring `PASTE_UI_DEADLINE` to 3 seconds.
    #[test]
    fn the_ui_paste_budget_stays_sub_second() {
        assert!(
            PASTE_UI_DEADLINE <= Duration::from_millis(500),
            "PASTE_UI_DEADLINE = {PASTE_UI_DEADLINE:?}"
        );
        assert!(
            SELECTION_LOAD_TIMEOUT < COPY_UI_DEADLINE && COPY_UI_DEADLINE < Duration::from_secs(1),
            "COPY_UI_DEADLINE = {COPY_UI_DEADLINE:?}"
        );
        assert!(
            SELECTION_LOAD_TIMEOUT <= Duration::from_millis(1000),
            "the worker must not hold the clipboard mutex for seconds"
        );
    }
}
