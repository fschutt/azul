//! The UI side of `store.rs`: the main window's timer hands each write queue's batch to a file
//! thread (`azul_appkit::shared_folder`), which merges it with what another device wrote, and the
//! thread's answer finishes the batch. The same threads look for such changes (`outside.rs`).
//!
//! Only the MAIN window's timer starts file threads: a thread started from the editor window
//! would answer a window that Save & Close just closed. A write that did not land is kept for
//! a retry (the timer queues it again) and said in the notice line. On stdout, for
//! scripts, once the file landed: `AZCAL_SAVED <path>` (an event), `AZCAL_SYNCED <link>`,
//! `AZCAL_EXPORTED <count> <path>`; `AZCAL_SAVE_FAILED <key> <why>` when it did not.

use std::path::PathBuf;

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    prelude::*,
};
use azul_appkit::{
    files::{FileJob, FileOutcome},
    l10n::{t_args, Arg},
    shared_folder, ui as kit,
};
use azul_pim::{
    task_sync,
    write_queue::{MainClose, Write},
};

use crate::{store, CalState};

/// How often the main window's timer looks for writes to start.
pub(crate) const WRITE_TICK_MS: u64 = 100;

/// A batch on its way, and the lines it prints once its writes landed: the lines announced
/// for its keys before it was taken (a line announced later waits for the next write of its
/// key - an `AZCAL_SYNCED` is not said by the write that still says "pending").
#[derive(Debug, Default)]
pub(crate) struct InFlight {
    pub(crate) batch: Vec<Write>,
    pub(crate) lines: Vec<(String, String)>,
}

impl InFlight {
    /// `batch` on its way, taking the waiting lines of its keys out of `waiting`.
    fn start(batch: Vec<Write>, waiting: &mut Vec<(String, String)>) -> InFlight {
        let (lines, rest): (Vec<_>, Vec<_>) = std::mem::take(waiting)
            .into_iter()
            .partition(|(key, _)| batch.iter().any(|w| w.key() == key));
        *waiting = rest;
        InFlight { batch, lines }
    }
}

/// Starts each queue's next batch on a file thread (when none is on its way). Called from the
/// main window only.
pub(crate) fn pump(s: &mut CalState, info: &mut CallbackInfo, app: &RefAny) {
    if let Some(batch) = s.data.pump(&mut s.data_writes, info, app, on_folder_done) {
        s.data_flight = InFlight::start(batch, &mut s.on_landing);
    }
    if let Some(batch) = s.todo.pump(&mut s.task_writes, info, app, on_folder_done) {
        s.task_flight = InFlight::start(batch, &mut s.on_landing);
    }
}

/// Looks whether another device changed the files, once the batches on their way are done.
pub(crate) fn look(s: &mut CalState, info: &mut CallbackInfo, app: &RefAny) {
    s.data.look(&s.data_writes, info, app, on_folder_done);
    s.todo.look(&s.task_writes, info, app, on_folder_done);
}

/// Reads the .ics file at `path` on a file thread (a drive on its folder); its answer hands
/// the text to `chrome::import`. Called from the main window only.
pub(crate) fn read_import(s: &mut CalState, info: &mut CallbackInfo, app: &RefAny, path: PathBuf) {
    let folder = path.parent().map(PathBuf::from).unwrap_or_default();
    let key = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    s.import_pending = Some(path);
    kit::spawn_file_jobs(
        info,
        &folder,
        vec![FileJob::Get { key }],
        app.clone(),
        store::TAG_IMPORT,
        on_import_read,
    );
}

/// The main window's write timer. It also keeps FILE > Print's preview in step with the page
/// (`print_ui::pump`: whichever way the page was opened, and whatever changed meanwhile).
pub(crate) extern "C" fn on_write_tick(
    mut data: RefAny,
    mut info: TimerCallbackInfo,
) -> TimerCallbackReturn {
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<CalState>() {
        let s = &mut *s;
        // A saved, moved or deleted event rings at its new time at once.
        if s.ringer.dirty {
            crate::ringing::hand_over(s, &mut info.callback_info);
        }
        s.data.tick(&mut s.data_writes, &mut info.callback_info, &app, on_folder_done);
        s.todo.tick(&mut s.task_writes, &mut info.callback_info, &app, on_folder_done);
        pump(s, &mut info.callback_info, &app);
        crate::print_ui::pump(s, &mut info.callback_info, &app);
    }
    TimerCallbackReturn::continue_unchanged()
}

/// The import file was read: it goes to `chrome::import`.
extern "C" fn on_import_read(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(path) = s.import_pending.take() else {
        return Update::DoNothing;
    };
    let read = reply.outcomes.into_iter().find_map(|o| match o {
        FileOutcome::Got { result, .. } => Some(result),
        _ => None,
    });
    match read {
        Some(Ok(Some(bytes))) => {
            crate::chrome::import(s, &path, &String::from_utf8_lossy(&bytes));
        }
        Some(Ok(None)) => crate::chrome::report(
            s,
            true,
            t_args(
                "azcalendar-read-no-file",
                &[("path", Arg::from(path.display().to_string()))],
            ),
        ),
        Some(Err(e)) => crate::chrome::report(
            s,
            true,
            t_args(
                "azcalendar-read-failed-why",
                &[
                    ("path", Arg::from(path.display().to_string())),
                    ("why", Arg::from(e.to_string())),
                ],
            ),
        ),
        None => crate::chrome::report(
            s,
            true,
            t_args(
                "azcalendar-read-failed",
                &[("path", Arg::from(path.display().to_string()))],
            ),
        ),
    }
    // a file the system asked the app to open has no Open page to say what became of it: the
    // window's notice does (an import that worked has set it), and the next queued file goes on
    if std::mem::take(&mut s.import_notify) && s.io_failed {
        s.notice = azul_appkit::l10n::Text::plain(s.io_message.clone());
    }
    crate::share::next_open(s, &mut info, &handle);
    pump(s, &mut info, &handle);
    Update::RefreshDom
}

/// A file thread's answer: a batch is finished (what did not land waits for a retry) and what landed
/// is announced; what another device changed is taken in; the next batch starts, and a main window asked
/// to close closes once nothing waits.
extern "C" fn on_folder_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(answer) = shared_folder::take_answer(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let mut refresh = false;
    let of_data = answer.tag == store::TAG_DATA;
    let taken = if of_data {
        s.data.take(&mut s.data_writes, answer, crate::outside::is_readable)
    } else {
        s.todo.take(&mut s.task_writes, answer, |file| task_sync::is_readable(&file.key, &file.bytes))
    };
    for (key, why) in &taken.errors {
        eprintln!("[azcalendar] {key}: {why}");
    }
    refresh |= if of_data {
        crate::outside::take_data(s, &taken.changes)
    } else {
        crate::outside::take_tasks(s, taken.changes.clone())
    };
    if taken.copies {
        s.notice = crate::l10n::say("azcalendar-both-kept-some", &[]);
        refresh = true;
    }
    if taken.of_batch {
        let (flight, root) = if of_data {
            (std::mem::take(&mut s.data_flight), s.data_dir.clone())
        } else {
            (std::mem::take(&mut s.task_flight), s.tasks_root.clone())
        };
        let landed = |key: &str| taken.landed.iter().any(|k| k == key);
        for write in flight.batch.iter().filter(|w| landed(w.key())) {
            eprintln!("[azcalendar] wrote {}", root.join(write.key()).display());
        }
        for (key, line) in flight.lines {
            if landed(&key) {
                println!("{line}");
            } else {
                // Said when the retry lands.
                s.on_landing.push((key, line));
            }
        }
        // a file to hand to the share sheet goes now that it is whole on disk
        for write in flight.batch.iter().filter(|w| landed(w.key())) {
            if let Some(title) = s.take_share(write.key()) {
                refresh |= crate::share::share_out(s, &mut info, &root.join(write.key()), &title);
            }
        }
        for (write, why) in &taken.failed {
            println!("AZCAL_SAVE_FAILED {} {why}", write.key());
            eprintln!("[azcalendar] could not write {}: {why}", root.join(write.key()).display());
        }
        if let Some((write, why)) = taken.failed.first() {
            s.notice = crate::l10n::say(
                "azcalendar-write-failed",
                &[
                    ("path", Arg::from(root.join(write.key()).display().to_string())),
                    ("why", Arg::from(why)),
                ],
            );
            refresh = true;
        }
    }
    pump(s, &mut info, &handle);
    let (waiting, failures) = (!s.writes_idle(), s.write_failures());
    match s.close_hold.landed(waiting, failures) {
        // What goes into a server's calendar with them is on its way too: that closes the window.
        Some(MainClose::Close) if s.from_server.page.holds_close() => {}
        Some(MainClose::Close) => {
            eprintln!("[azcalendar] every write landed: the window closes");
            info.close_window();
        }
        Some(_) => {
            // Not lost without a word: the window stays, says so, and closes on the next try.
            s.notice = crate::l10n::say("azcalendar-changes-not-written", &[("count", Arg::from(failures))]);
            refresh = true;
        }
        None => {}
    }
    if refresh {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}
