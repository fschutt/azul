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
use crate::log_warn;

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

/// Process-wide persistent X11 clipboard owner.
///
/// `x11_clipboard::Clipboard` spawns the background thread that owns the X selection; dropping it
/// closes `_drop_fd` and immediately loses the selection. Keeping one `Send` instance alive in a
/// static `Mutex` lets `store()` update served contents across calls.
fn clipboard() -> Option<MutexGuard<'static, Option<Clipboard>>> {
    static CLIPBOARD: OnceLock<Mutex<Option<Clipboard>>> = OnceLock::new();
    let m = CLIPBOARD.get_or_init(|| Mutex::new(Clipboard::new().ok()));
    m.lock().ok()
}

/// Last text copied by this process; used as fallback in [`get_clipboard_content`] when an
/// immediate paste (or Cut) runs before X handoff completes or if the selection read is empty.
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

/// Puts a copy on CLIPBOARD (Ctrl+C/V) and, when it is no secret, on PRIMARY (middle-click), asynchronously.
///
/// Parks its text in [`LAST_WRITTEN`] before queuing the round trips to the X server on the worker thread, keeping the UI
/// thread non-blocking while [`Published::Done`] still means that Cut can safely delete the selection.
pub fn write_copy(copy: &ClipboardCopy) -> Published {
    let Some(text) = copy.plain_text() else {
        return Published::Refused;
    };
    let Some(sender) = worker() else {
        return Published::Refused;
    };
    match copy.secrecy() {
        // A copy claims PRIMARY too, so both cells answer for it.
        Secrecy::Ordinary => park_primary(&text),
        Secrecy::Secret => {}
    }
    commit_copy(&LAST_WRITTEN, &sender, &text, job_for(copy, &text))
}

/// The work that puts `copy`, whose text is `text`, on the selections.
fn job_for(copy: &ClipboardCopy, text: &str) -> ClipboardJob {
    match copy.secrecy() {
        Secrecy::Ordinary => ClipboardJob::Store(text.to_owned()),
        Secrecy::Secret => ClipboardJob::StoreSecret(copy.clone()),
    }
}

/// Parks `text` in-process and queues the X handoff without blocking the UI thread.
fn commit_copy(
    park: &Mutex<Option<String>>,
    sender: &Sender<ClipboardJob>,
    text: &str,
    job: ClipboardJob,
) -> Published {
    // Park before queuing so `Done` guarantees the text is immediately retrievable.
    match park.lock() {
        Ok(mut parked) => *parked = Some(text.to_owned()),
        Err(_) => return Published::Refused,
    }
    sender
        .send(job)
        .map_or(Published::Refused, |()| Published::Done)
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
    /// Take ownership of CLIPBOARD and PRIMARY with this text on the worker thread.
    Store(String),
    /// Take ownership of CLIPBOARD alone with this secret, marked as one.
    StoreSecret(ClipboardCopy),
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
                        ClipboardJob::Store(text) => store_both_selections(&text),
                        ClipboardJob::StoreSecret(copy) => store_secret(&copy),
                    }
                }
            });
        Mutex::new(tx)
    });
    m.lock().ok()
}

/// Worker-thread copy of a secret (blocking; never call on UI thread). When it cannot be done with the mark it is not done:
/// the way of an ordinary copy would leave the password in every history.
fn store_secret(copy: &ClipboardCopy) {
    if let Err(why) = secret_owner::claim(copy) {
        log_warn!(
            LogCategory::Resources,
            "[X11] a copied secret is not on the clipboard — pasting inside this app still works \
             from the parked copy, other apps will not see it: {why}"
        );
    }
}

/// Worker-thread copy into CLIPBOARD and PRIMARY (blocking; never call on UI thread).
fn store_both_selections(text: &str) {
    let Some(guard) = clipboard() else {
        return;
    };
    let Some(clipboard) = guard.as_ref() else {
        return;
    };
    for selection in [
        clipboard.setter.atoms.clipboard,
        clipboard.setter.atoms.primary,
    ] {
        if clipboard
            .store(
                selection,
                clipboard.setter.atoms.utf8_string,
                text.as_bytes(),
            )
            .is_err()
        {
            log_warn!(
                LogCategory::Resources,
                "[X11] failed to take a selection for the copied text — pasting inside this app \
                 still works from the parked copy, other apps will not see it"
            );
        }
    }
}

/// Worker-thread side of a PRIMARY claim.
fn claim_primary(text: &str) {
    let Some(guard) = clipboard() else {
        return;
    };
    let Some(clipboard) = guard.as_ref() else {
        return;
    };
    if clipboard
        .store(
            clipboard.setter.atoms.primary,
            clipboard.setter.atoms.utf8_string,
            text.as_bytes(),
        )
        .is_err()
    {
        log_warn!(
            LogCategory::Resources,
            "[X11] failed to claim the PRIMARY selection"
        );
    }
}

/// Worker-thread selection read (blocking; never call on UI thread).
fn load_selection(kind: SelectionKind) -> Option<String> {
    let guard = clipboard()?;
    let clipboard = guard.as_ref()?;

    // Try CLIPBOARD first, then PRIMARY within a single request deadline.
    let targets = match kind {
        SelectionKind::Clipboard => vec![
            clipboard.getter.atoms.clipboard,
            clipboard.getter.atoms.primary,
        ],
        SelectionKind::Primary => vec![clipboard.getter.atoms.primary],
    };

    for selection in targets {
        let Ok(data) = clipboard.load(
            selection,
            clipboard.getter.atoms.utf8_string,
            clipboard.getter.atoms.property,
            SELECTION_LOAD_TIMEOUT,
        ) else {
            continue;
        };
        if let Ok(s) = String::from_utf8(data) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }

    None
}

/// Worker-thread multi-flavor read (blocking; never call on UI thread).
///
/// Probes [`PROBE_TARGETS`] in order and aborts remaining probes on the first error/timeout so a
/// wedged owner does not multiply [`SELECTION_LOAD_TIMEOUT`] across all targets.
fn load_selection_payload() -> Option<ClipboardPayload> {
    let guard = clipboard()?;
    let clipboard = guard.as_ref()?;

    let mut payload = ClipboardPayload::new(Platform::Unix);
    let mut seen: Vec<Flavor<'static>> = Vec::new();

    for target in PROBE_TARGETS {
        // Deduplicate alias targets (e.g. `UTF8_STRING` vs `text/plain;charset=utf-8`) before
        // issuing an X round trip.
        let flavor = Flavor::from_mime(target);
        if seen.contains(&flavor) {
            continue;
        }
        let Ok(atom) = clipboard.getter.get_atom(target) else {
            continue;
        };
        let loaded = clipboard.load(
            clipboard.getter.atoms.clipboard,
            atom,
            clipboard.getter.atoms.property,
            SELECTION_LOAD_TIMEOUT,
        );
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

    (!payload.is_empty()).then_some(payload)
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
        sync::{mpsc, Mutex},
        time::{Duration, Instant},
    };

    use super::{
        await_selection_reply, commit_copy, job_for, resolve_paste, ClipboardJob,
        PASTE_UI_DEADLINE, SELECTION_LOAD_TIMEOUT,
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

    /// `x11-clipboard` can say nothing beside the text, so a secret must never go its way: a history would keep the password.
    #[test]
    fn a_copied_password_does_not_go_the_way_that_cannot_say_it_is_one() {
        match job_for(&copy_of("hunter2", true), "hunter2") {
            ClipboardJob::StoreSecret(copy) => {
                assert_eq!(copy.plain_text().as_deref(), Some("hunter2"))
            }
            other => panic!("the password went out as {other:?}"),
        }
        match job_for(&copy_of("hello", false), "hello") {
            ClipboardJob::Store(text) => assert_eq!(text, "hello"),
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

    /// `commit_copy` queues the selection handoff without performing blocking X round trips inline.
    ///
    /// Negative control: removing `sender.send(...)` yields `Empty` on `rx.try_recv()`.
    #[test]
    fn a_copy_queues_the_selection_handoff_instead_of_performing_it() {
        let park = Mutex::new(None);
        let (tx, rx) = mpsc::channel::<ClipboardJob>();

        let started = Instant::now();
        assert_eq!(
            commit_copy(&park, &tx, "hello", ClipboardJob::Store("hello".to_owned())),
            Published::Done
        );
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_millis(50),
            "the UI thread spent {elapsed:?} on a copy"
        );
        match rx.try_recv() {
            Ok(ClipboardJob::Store(text)) => assert_eq!(text, "hello"),
            other => panic!("the copy never reached the worker: {other:?}"),
        }
    }

    /// `commit_copy` parks text in-process before queuing so immediate Cut/paste cannot lose it.
    ///
    /// Negative control: omitting `*parked = Some(...)` leaves the parked cell `None`.
    #[test]
    fn a_copy_is_retrievable_before_any_x_traffic_has_happened() {
        let park = Mutex::new(None);
        let (tx, _rx) = mpsc::channel::<ClipboardJob>();

        assert_eq!(
            commit_copy(
                &park,
                &tx,
                "cut me",
                ClipboardJob::Store("cut me".to_owned())
            ),
            Published::Done
        );

        assert_eq!(
            resolve_paste(None, park.lock().unwrap().clone()),
            Some("cut me".to_string()),
            "the worker has not run yet, so only the parked copy can answer"
        );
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
            SELECTION_LOAD_TIMEOUT <= Duration::from_millis(1000),
            "the worker must not hold the clipboard mutex for seconds"
        );
    }
}
