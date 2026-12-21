//! What does not run in a callback, and what answers later:
//!
//! - the vault thread: every [`Work`] (list, create, unlock - Argon2id takes about a second -,
//!   save, change the master password, write an export) runs on an azul `Thread` against the data
//!   root's drive (`store::run`), its [`Done`] comes back to [`on_done`] on the UI thread. One save
//!   at a time: a change during a save saves again after it;
//! - the one-second timer: the clipboard countdown (clears it), the idle lock, the one-time
//!   codes' seconds;
//! - the OS keyring (one request at a time) and azul's biometric prompt: device unlock;
//! - the window's close (held while a save is on the way) and the input that restarts the idle
//!   lock.
//!
//! On stdout, for `scripts/azpasswordmanager_e2e.py` (never a secret): `AZPASSWORDMANAGER_DATA <dir>`,
//! `AZPASSWORDMANAGER_LISTED <n>`, `AZPASSWORDMANAGER_CREATED <vault-id>`, `AZPASSWORDMANAGER_UNLOCKED <vault-id> <items>`,
//! `AZPASSWORDMANAGER_WRONG_PASSWORD <wait-seconds>`, `AZPASSWORDMANAGER_SAVED <key>`, `AZPASSWORDMANAGER_LOCKED`,
//! `AZPASSWORDMANAGER_COPIED <label>`, `AZPASSWORDMANAGER_CLIPBOARD_CLEARED`, `AZPASSWORDMANAGER_PASSWORD_CHANGED`, `AZPASSWORDMANAGER_RENEWED <vault-id>`,
//! `AZPASSWORDMANAGER_NOT_RENEWED <vault-id>`,
//! `AZPASSWORDMANAGER_WRITTEN <key>`, `AZPASSWORDMANAGER_DEVICE_UNLOCK <vault-id> <mode|off>`, `AZPASSWORDMANAGER_FAILED <what>`.

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use azul::{
    biometric::{BiometricKind, BiometricPrompt, BiometricResult},
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    dom::ClipboardContent,
    error::KeyringResult,
    misc::{Keyring, KeyringProtection, KeyringPrompt, KeyringSupport},
    option::OptionString,
    str::String as AzString,
    task::{
        Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg,
        Timer, TimerId,
    },
    time::{Duration, SystemTimeDiff},
    vec::StyledTextRunVec,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    ui as kit,
};
use azul_storage::LocalDrive;

use azpasswordcore::file::FileState;

use crate::app::{
    cost_mib, device_slot_key, device_unlock_key, now, DeviceUnlock, KeyringOp, KeysApp,
    PendingDevice, Screen, COST_KEY,
};
use crate::lock::AutoLock;
use crate::sample::{sample_vault, SAMPLE_PASSWORD};
use crate::session::{OpenVault, Reading, Session};
use crate::store::{self, Budget, Done, Opened, Skipped, VaultFile, Work};

// ==== The vault thread ====

/// What the vault thread hands back.
struct Reply {
    done: Option<Done>,
}

struct ThreadInit {
    root: PathBuf,
    work: Option<Work>,
    /// The memory of a new master-password slot, in MiB, as the person chose it.
    cost_mib: u32,
}

/// Runs on the worker thread: the work on the data root's drive, then the answer to the UI
/// thread.
extern "C" fn vault_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((root, work, cost_mib)) = init.downcast_mut::<ThreadInit>().and_then(|mut i| {
        let work = i.work.take()?;
        Some((i.root.clone(), work, i.cost_mib))
    }) else {
        return;
    };
    let done = store::run_with(&LocalDrive::new(root), work, &Budget::here(cost_mib));
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(Reply { done: Some(done) }),
    )));
}

/// Runs `work` on a new azul `Thread`; [`on_done`] gets its answer. A new master-password slot gets
/// the default cost.
pub fn spawn(info: &mut CallbackInfo, app: &RefAny, root: &Path, work: Work) {
    spawn_with_cost(info, app, root, work, Budget::DEFAULT_COST_MIB);
}

/// As [`spawn`], for work that may make a master-password slot: `cost_mib` is the memory the person
/// chose for it (the setting [`chosen_cost_mib`]).
pub fn spawn_with_cost(info: &mut CallbackInfo, app: &RefAny, root: &Path, work: Work, cost_mib: u32) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(ThreadInit {
                root: root.to_path_buf(),
                work: Some(work),
                cost_mib,
            }),
            app.clone(),
            vault_thread,
        ),
    );
}

/// The vault thread answered.
extern "C" fn on_done(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(done) = msg.downcast_mut::<Reply>().and_then(|mut r| r.done.take()) else {
        return Update::DoNothing;
    };
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<KeysApp>() else {
        return Update::DoNothing;
    };
    handle(&mut guard, &mut info, &app, done);
    Update::RefreshDom
}

fn handle(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny, done: Done) {
    match done {
        Done::Listed { vaults, problems } => {
            s.listed = true;
            s.busy = None;
            for problem in &problems {
                eprintln!("[azpasswordmanager] {problem}");
            }
            if !problems.is_empty() {
                s.notice = t_args("azpasswordmanager-not-vaults", &[("count", Arg::from(problems.len()))]);
            }
            s.vaults = vaults;
            println!("AZPASSWORDMANAGER_LISTED {}", s.vaults.len());
            let last = setting(s, "last_vault");
            s.unlock.chosen = s
                .vaults
                .iter()
                .position(|v| Some(v.id()) == last.as_deref())
                .unwrap_or(0);
            if s.vaults.is_empty() && s.sample {
                s.busy = Some(t("azpasswordmanager-making-sample"));
                let work = Work::Create {
                    vault: sample_vault(now()),
                    password: Zeroizing::new(SAMPLE_PASSWORD.to_string()),
                    kdf: None,
                };
                let cost = chosen_cost_mib(s);
                spawn_with_cost(info, app, &s.data_root, work, cost);
            } else if s.vaults.is_empty() || s.start_screen == "create" {
                s.screen = Screen::Create;
            }
        }
        Done::Created(opened) => {
            s.busy = None;
            let id = opened.vault.id.clone();
            let lowered = opened.lowered_to_mib;
            println!("AZPASSWORDMANAGER_CREATED {id}");
            if opened.vault.name == crate::sample::SAMPLE_NAME && s.sample {
                kit::set_value(&s.kit, info, "sample_vault", &id);
            }
            s.vaults.push(VaultFile {
                key: opened.key.clone(),
                id: opened.vault.id.clone(),
                name: opened.vault.name.clone(),
                legacy: false,
            });
            s.vaults
                .sort_by_cached_key(|v| azul_pim::search::fold(v.name()));
            s.unlock.chosen = s.vaults.iter().position(|v| v.id() == id).unwrap_or(0);
            s.create = Default::default();
            open_session(s, info, app, opened);
            if let Some(mib) = lowered {
                s.notice = t_args("azpasswordmanager-cost-lowered", &[("mib", Arg::from(mib))]);
            }
        }
        Done::Unlocked(opened) => {
            s.busy = None;
            s.attempts.succeeded();
            println!(
                "AZPASSWORDMANAGER_UNLOCKED {} {}",
                opened.vault.id,
                opened.vault.items.len()
            );
            if let Some(listed) = s.vaults.iter_mut().find(|v| v.id == opened.vault.id) {
                // An upgraded vault is the new file now.
                listed.key = opened.key.clone();
                listed.legacy = false;
            }
            let (upgraded, reenroll, merged_copies, renewed) =
                (opened.upgraded, opened.reenroll, opened.merged_copies, opened.renewed);
            let (skipped, lowered) = (opened.skipped, opened.lowered_to_mib);
            let id = opened.vault.id.clone();
            open_session(s, info, app, opened);
            if upgraded {
                println!("AZPASSWORDMANAGER_UPGRADED {id}");
                s.notice = t("azpasswordmanager-vault-upgraded");
            } else if renewed {
                println!("AZPASSWORDMANAGER_RENEWED {id}");
                s.notice = t("azpasswordmanager-vault-renewed");
                if let Some(mib) = lowered {
                    let lowered = t_args("azpasswordmanager-cost-lowered", &[("mib", Arg::from(mib))]);
                    s.notice = format!("{} {lowered}", s.notice);
                }
            } else if let Some(skipped) = skipped {
                println!("AZPASSWORDMANAGER_NOT_RENEWED {id}");
                s.notice = match skipped {
                    Skipped::Memory { need_mib, free_mib } => t_args(
                        "azpasswordmanager-vault-not-renewed-memory",
                        &[("need", Arg::from(need_mib)), ("free", Arg::from(free_mib))],
                    ),
                    Skipped::Write => t("azpasswordmanager-vault-not-renewed-write"),
                };
            } else if merged_copies > 0 {
                s.notice = t("azpasswordmanager-merged-copy");
            }
            // The earlier build kept the vault key itself in the keychain: it gets a device key now.
            if reenroll {
                if let Some(mode) = s.device_unlock(&id) {
                    begin_device_unlock(s, info, app, mode);
                }
            }
        }
        Done::Saved { key, state, merged } => {
            s.saving = false;
            s.close_refused = false;
            println!("AZPASSWORDMANAGER_SAVED {key}");
            replace_state(s, &key, state);
            if let Some(vault) = merged {
                adopt_merged(s, vault);
                s.notice = t("azpasswordmanager-merged-copy");
                println!("AZPASSWORDMANAGER_MERGED");
            }
            if s.save_again {
                s.save_again = false;
                if let Some(session) = s.session.as_mut() {
                    session.dirty = true;
                }
                save(s, info, app);
            }
            after_save(s, info);
        }
        Done::PasswordChanged {
            key,
            state,
            lowered_to_mib,
        } => {
            s.busy = None;
            s.saving = false;
            replace_state(s, &key, state);
            s.change = Default::default();
            s.change.message = t("azpasswordmanager-password-changed");
            if let Some(mib) = lowered_to_mib {
                let lowered = t_args("azpasswordmanager-cost-lowered", &[("mib", Arg::from(mib))]);
                s.change.message = format!("{} {lowered}", s.change.message);
            }
            println!("AZPASSWORDMANAGER_PASSWORD_CHANGED");
            // A change made while the file was rewritten is saved now.
            if s.save_again {
                s.save_again = false;
                if let Some(session) = s.session.as_mut() {
                    session.dirty = true;
                }
                save(s, info, app);
            }
            after_save(s, info);
        }
        Done::DeviceEnabled {
            key,
            state,
            slot_id,
            secret,
        } => {
            replace_state(s, &key, state);
            finish_file_write(s, info, app);
            let vault_id = s
                .pending_device
                .as_ref()
                .map(|p| p.vault_id.clone())
                .or_else(|| s.session.as_ref().map(|x| x.open.vault.id.clone()))
                .unwrap_or_default();
            kit::set_value(&s.kit, info, &device_slot_key(&vault_id), &slot_id);
            if let Some(p) = s.pending_device.as_mut() {
                p.slot_id = slot_id;
                p.secret = secret;
            }
            store_pending_device(s, info);
        }
        Done::DeviceDisabled { key, state } => {
            replace_state(s, &key, state);
            finish_file_write(s, info, app);
        }
        Done::Put { key } => {
            let path = azul_appkit::data::local_path(&s.data_root, &key);
            s.notice = t_args(
                "azpasswordmanager-written-to",
                &[("path", Arg::from(path.display().to_string()))],
            );
            println!("AZPASSWORDMANAGER_WRITTEN {key}");
        }
        Done::Failed(f) => {
            s.busy = None;
            println!("AZPASSWORDMANAGER_FAILED {}", f.what);
            let at = now();
            // The failure's message is the vault's or the drive's own detail (English). A device that is
            // short of memory is told the need in the person's language.
            let why_text = match f.memory {
                Some((need, free)) => t_args(
                    "azpasswordmanager-needs-memory",
                    &[("need", Arg::from(need)), ("free", Arg::from(free))],
                ),
                None => f.message.clone(),
            };
            let why = [("why", Arg::from(&why_text))];
            if f.wrong_password {
                // The field starts empty for the next try.
                zeroize::Zeroize::zeroize(&mut *s.unlock.password);
                s.attempts.failed(at);
                // The line that stays once a wait is over (during it the screen counts down).
                s.unlock.message = s.attempts.message(at + s.attempts.wait(at));
                println!("AZPASSWORDMANAGER_WRONG_PASSWORD {}", s.attempts.wait(at));
            } else if f.wrong_key {
                if let Some(v) = s.chosen_vault() {
                    let id = v.id().to_string();
                    kit::set_value(&s.kit, info, &device_unlock_key(&id), "");
                }
                s.unlock.message = t("azpasswordmanager-key-stale");
            } else if f.what == "device" {
                s.pending_device = None;
                s.notice = t_args("azpasswordmanager-device-unlock-not-on", &why);
                finish_file_write(s, info, app);
            } else if f.what == "change the password" {
                s.notice = t_args("azpasswordmanager-not-saved", &why);
                s.change.message = t_args("azpasswordmanager-password-not-changed", &why);
                finish_file_write(s, info, app);
            } else if f.what == "save" {
                s.saving = false;
                s.save_again = false;
                // The change is in the window only: it is still due, and the vault stays open.
                if let Some(session) = s.session.as_mut() {
                    session.dirty = true;
                }
                save_failed(s, info, &why_text);
            } else if s.screen == Screen::Create {
                s.create.message = t_args("azpasswordmanager-create-failed", &why);
            } else if s.screen == Screen::Unlock {
                s.unlock.message = t_args("azpasswordmanager-open-failed", &why);
            } else {
                s.notice = t_args("azpasswordmanager-failed", &why);
            }
        }
    }
}

/// The memory the person chose for a new master-password slot, in MiB.
pub fn chosen_cost_mib(s: &KeysApp) -> u32 {
    cost_mib(setting(s, COST_KEY).as_deref())
}

/// The value of one of AzPasswordManager's settings (the kit's settings file).
pub fn setting(s: &KeysApp, key: &str) -> Option<String> {
    let mut kit_ref = s.kit.clone();
    let value = kit_ref
        .downcast_ref::<kit::Kit>()
        .and_then(|k| k.settings.get(key).map(str::to_string));
    value.filter(|v| !v.is_empty())
}

/// A write of the vault file that is not a save (a device slot) is over: the save that waited for it
/// runs now. Only one write of the file is on the way at a time, so none overwrites another.
fn finish_file_write(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny) {
    s.saving = false;
    if s.save_again {
        s.save_again = false;
        if let Some(session) = s.session.as_mut() {
            session.dirty = true;
        }
        save(s, info, app);
    }
    after_save(s, info);
}

/// What this device knows of the vault file after a save, a new master password or a device change.
fn replace_state(s: &mut KeysApp, key: &str, state: FileState) {
    if let Some(session) = s.session.as_mut().filter(|session| session.open.key == key) {
        session.open.file = state;
    }
}

/// The vault a save merged with a file that changed on disk replaces the window's vault. An edit
/// made while the save ran is kept: the two are merged once more, the newer edit of an item wins.
fn adopt_merged(s: &mut KeysApp, merged: crate::vault::Vault) {
    let Some(session) = s.session.as_mut() else {
        return;
    };
    let kept = if session.dirty || s.save_again {
        let local = std::mem::take(&mut session.open.vault);
        crate::session::merge_after_save(local, &session.sent, merged, now())
    } else {
        session.open.vault.wipe();
        merged
    };
    session.open.vault = kept;
    session.keep_selection_in_view();
}

/// The vault is open: the session, the vault screen, the idle lock; the `--screen` and the
/// files to import from the command line.
fn open_session(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny, opened: Opened) {
    let id = opened.vault.id.clone();
    let mut session = Session::new(OpenVault {
        key: opened.key,
        file: opened.file,
        vault: opened.vault,
    });
    zeroize::Zeroize::zeroize(&mut *s.unlock.password);
    s.unlock.message.clear();
    s.screen = Screen::Vault;
    s.auto_lock = AutoLock::new(s.settings.idle_minutes, now());
    kit::set_value(&s.kit, info, "last_vault", &id);
    match std::mem::take(&mut s.start_screen).as_str() {
        "edit" => {
            session.reading = Reading::Edit(Box::new(crate::session::Form::new_item(
                crate::vault::Kind::Login,
                now(),
            )))
        }
        "generator" => {
            session.reading = Reading::Generator;
            crate::ui_item::regenerate(&mut session);
        }
        "audit" => session.reading = Reading::Audit(crate::audit::Filter::All),
        "import" => session.reading = Reading::Import(Default::default()),
        _ => {}
    }
    s.session = Some(session);
    if let Some(path) = s.import_files.first().cloned() {
        s.import_files.clear();
        crate::ui::read_import_file(s, info, app, &path);
    }
}

/// Saves the vault when it changed (one save at a time: a change during a save saves again
/// after it).
pub fn save(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny) {
    let Some(session) = s.session.as_mut() else {
        return;
    };
    if !session.dirty {
        return;
    }
    if s.saving {
        s.save_again = true;
        return;
    }
    session.dirty = false;
    session.sent = session.open.vault.items.iter().map(|i| i.id.clone()).collect();
    s.saving = true;
    let work = Work::Save {
        key: session.open.key.clone(),
        state: session.open.file.clone(),
        vault: session.open.vault.clone(),
    };
    spawn(info, app, &s.data_root, work);
}

/// After a save landed (or failed): a lock or a close that waited for it.
fn after_save(s: &mut KeysApp, info: &mut CallbackInfo) {
    if s.saving {
        return;
    }
    if s.lock_pending {
        finish_lock(s, info);
    }
    if s.close_after_save {
        s.close_after_save = false;
        info.close_window();
    }
}

/// A save did not land. A lock or a close that waited for it would lose the change: the vault
/// stays open and says why. The next idle lock tries again; a second close quits without the save.
fn save_failed(s: &mut KeysApp, info: &mut CallbackInfo, why: &str) {
    let why = [("why", Arg::from(why))];
    if s.close_after_save && s.close_refused {
        if let Some(session) = s.session.as_mut() {
            session.dirty = false;
        }
        after_save(s, info);
        return;
    }
    s.notice = if s.close_after_save {
        t_args("azpasswordmanager-close-not-saved", &why)
    } else if s.lock_pending {
        t_args("azpasswordmanager-lock-not-saved", &why)
    } else {
        t_args("azpasswordmanager-not-saved", &why)
    };
    if s.close_after_save || s.lock_pending {
        s.close_refused = s.close_after_save;
        s.close_after_save = false;
        s.lock_pending = false;
        s.busy = None;
        s.screen = Screen::Vault;
        s.auto_lock.touch(now());
    }
}

/// Locks the vault: a change is saved first (the lock waits for the save), then every string
/// of the vault is overwritten and the unlock screen shows. What was typed into an edit form is a
/// change too.
pub fn lock(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny) {
    let Some(session) = s.session.as_mut() else {
        return;
    };
    if session.keep_draft(now()) {
        println!("AZPASSWORDMANAGER_DRAFT_KEPT");
    }
    save(s, info, app);
    if s.saving {
        s.lock_pending = true;
        s.screen = Screen::Unlock;
        s.busy = Some(t("azpasswordmanager-saving-then-locking"));
        return;
    }
    finish_lock(s, info);
}

fn finish_lock(s: &mut KeysApp, info: &mut CallbackInfo) {
    if let Some(mut session) = s.session.take() {
        session.wipe();
    }
    take_secret_off_clipboard(s, info);
    // A new master password that was typed and not set, and the line about the last copy.
    zeroize::Zeroize::zeroize(&mut *s.change.password);
    zeroize::Zeroize::zeroize(&mut *s.change.confirm);
    s.notice.clear();
    s.lock_pending = false;
    s.busy = None;
    s.screen = Screen::Unlock;
    println!("AZPASSWORDMANAGER_LOCKED");
}

// ==== The clipboard ====

/// Puts `text` on the clipboard ("" clears it). A secret goes on concealed: the platform's
/// clipboard managers and history leave it alone.
pub fn set_clipboard(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: !text.is_empty(),
    });
}

/// Whether the clipboard still holds what the guard copied, so clearing it wipes our secret and
/// not something the user copied since. A clipboard that cannot be read is cleared, as before.
fn clipboard_still_ours(s: &KeysApp, info: &CallbackInfo) -> bool {
    info.get_system_clipboard()
        .into_option()
        .is_none_or(|content| s.clipboard.holds(content.plain_text.as_str()))
}

/// The vault locks or the window closes: a copied secret whose countdown still runs leaves the
/// clipboard now (no timer is left to do it after a close).
fn take_secret_off_clipboard(s: &mut KeysApp, info: &mut CallbackInfo) {
    if s.clipboard.remaining(now()).is_some() {
        if clipboard_still_ours(s, info) {
            set_clipboard(info, "");
        }
        s.clipboard.cleared();
    }
}

/// Copies a secret of the selected item (`field` as [`Session::copy_text`] names it) and starts
/// the clipboard countdown.
pub fn copy_secret(s: &mut KeysApp, info: &mut CallbackInfo, field: &str) {
    let t = now();
    let Some((text, label)) = s
        .session
        .as_ref()
        .and_then(|session| session.copy_text(field, t))
    else {
        return;
    };
    let text = Zeroizing::new(text);
    set_clipboard(info, &text);
    s.clipboard.clear_after = s.settings.clear_seconds;
    s.clipboard.copied(&text, &label, t);
    s.notice = match s.clipboard.remaining(t) {
        Some(secs) => t_args(
            "azpasswordmanager-copied-clears",
            &[("label", Arg::from(&label)), ("seconds", Arg::from(secs))],
        ),
        None => t_args("azpasswordmanager-copied", &[("label", Arg::from(&label))]),
    };
    println!("AZPASSWORDMANAGER_COPIED {label}");
}

// ==== The timer ====

/// Starts the one-second timer (once).
pub fn start_timer(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny) {
    if s.timer_started {
        return;
    }
    s.timer_started = true;
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_tick, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(1000))),
    );
}

/// Whether the window shows something that changes every second right now: a one-time code's
/// seconds, the clipboard countdown, the last minute before the idle lock, the wait after wrong
/// passwords. An item being edited is not rebuilt under the user's typing.
fn ticking(s: &KeysApp, t: u64) -> bool {
    if s.screen == Screen::Unlock || s.screen == Screen::Create {
        return s.attempts.wait(t) > 0 || s.attempts.wait(t.saturating_sub(1)) > 0;
    }
    let Some(session) = s.session.as_ref() else {
        return false;
    };
    if matches!(session.reading, Reading::Edit(_) | Reading::Generator) {
        return false;
    }
    let code_shown = session.selected_item().is_some_and(|i| !i.totp.is_empty())
        || session.scope == crate::vault::Scope::OneTimeCodes;
    code_shown
        || s.clipboard.remaining(t).is_some()
        || s.auto_lock.remaining(t).is_some_and(|r| r <= 60)
}

extern "C" fn on_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<KeysApp>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let s = &mut *guard;
    let at = now();
    let mut refresh = false;
    if s.clipboard.due(at) {
        if clipboard_still_ours(s, &info.callback_info) {
            set_clipboard(&mut info.callback_info, "");
        }
        s.clipboard.cleared();
        s.notice = t("azpasswordmanager-clipboard-cleared");
        println!("AZPASSWORDMANAGER_CLIPBOARD_CLEARED");
        refresh = true;
    }
    if s.session.is_some() && !s.lock_pending && s.auto_lock.due(at) {
        println!("AZPASSWORDMANAGER_AUTO_LOCK");
        lock(s, &mut info.callback_info, &app);
        refresh = true;
    }
    if s.session.as_mut().is_some_and(|session| session.hide_if_due(at)) {
        refresh = true;
    }
    if refresh || ticking(s, at) {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

// ==== The keyring and the biometric prompt ====

/// Sends a keyring request when none is on the way; `false` (and a notice) when one is.
fn keyring(s: &mut KeysApp, info: &mut CallbackInfo, op: KeyringOp, call: KeyringCall) -> bool {
    if s.keyring_waiting.is_some() {
        s.notice = t("azpasswordmanager-keyring-busy");
        return false;
    }
    match &call {
        KeyringCall::Get(name) => info.keyring_get(name.as_str()),
        // The user's action: the OS shows its sheet (the app's reason, "Use password" as its cancel).
        KeyringCall::Unlock(name, reason) => info.keyring_unlock(
            name.as_str(),
            KeyringPrompt::create(AzString::from(reason.as_str()))
                .with_cancel_label(AzString::from(t("azpasswordmanager-use-password"))),
        ),
        KeyringCall::Store(name, secret, KeyringProtection::DeviceUnlocked) => {
            info.keyring_store(name.as_str(), secret.as_str());
        }
        KeyringCall::Store(name, secret, protection) => info.keyring_store_protected(
            name.as_str(),
            secret.as_str(),
            *protection,
            KeyringPrompt::create(AzString::from(t("azpasswordmanager-biometric-store-reason")))
                .with_cancel_label(AzString::from(t("azpasswordmanager-use-password"))),
        ),
        KeyringCall::Delete(name) => info.keyring_delete(name.as_str()),
    }
    s.keyring_waiting = Some(op);
    true
}

/// A keyring request. Holds a secret while it is made; never printed.
enum KeyringCall {
    Get(String),
    /// Reads the item behind the OS check (the sheet's reason is the second field).
    Unlock(String, String),
    Store(String, Zeroizing<String>, KeyringProtection),
    Delete(String),
}

/// Lets this device unlock the open vault without its password: a slot for this device goes into
/// the vault file and its device key into the OS keyring, behind the OS biometric prompt where
/// there is one. The data key never leaves the file.
pub fn enable_device_unlock(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny) {
    let mode = if device_check().is_some() {
        // The OS (or the secure hardware) releases the key only after the user's check.
        DeviceUnlock::Biometric
    } else if !matches!(info.get_biometric_kind(), BiometricKind::NotAvailable) {
        // A sensor the keychain cannot bind an item to (an unsigned build): the key stays
        // unbound and azul's biometric prompt is asked before it is read - a gate of the app,
        // which the setting says (`prompt`), not the OS's.
        DeviceUnlock::Prompt
    } else {
        DeviceUnlock::Keyring
    };
    begin_device_unlock(s, info, app, mode);
}

/// The first step of a device unlock: the slot goes into the file (on the vault thread); its
/// answer, [`Done::DeviceEnabled`], hands the device key to the keyring.
fn begin_device_unlock(s: &mut KeysApp, info: &mut CallbackInfo, app: &RefAny, mode: DeviceUnlock) {
    // One write of the vault file at a time: a save that is on the way finishes first.
    if s.saving {
        s.notice = t("azpasswordmanager-keyring-busy");
        return;
    }
    let Some(session) = s.session.as_ref() else {
        return;
    };
    let vault_id = session.open.vault.id.clone();
    let work = Work::EnableDevice {
        key: session.open.key.clone(),
        state: session.open.file.clone(),
        label: device_label(),
    };
    s.pending_device = Some(PendingDevice {
        vault_id,
        slot_id: String::new(),
        secret: Zeroizing::new(String::new()),
        mode,
    });
    s.saving = true;
    spawn(info, app, &s.data_root, work);
}

/// What the slot of this device is called in the file: the system's name, nothing personal.
fn device_label() -> String {
    std::env::consts::OS.to_string()
}

/// The protection the device key goes under on this device, when the platform can hold it behind
/// the user's check (`Keyring::support`): the biometric where there is one, else the biometric
/// or passcode (Windows Hello takes either); `None` where it cannot.
fn device_check() -> Option<KeyringProtection> {
    [KeyringProtection::Biometric, KeyringProtection::UserPresence]
        .into_iter()
        .find(|level| {
            matches!(
                Keyring::support(*level),
                KeyringSupport::Hardware | KeyringSupport::Library
            )
        })
}

/// The second step: the device key (held in `pending_device`) goes into the keyring.
fn store_pending_device(s: &mut KeysApp, info: &mut CallbackInfo) {
    let Some(pending) = s.pending_device.as_ref() else {
        return;
    };
    let (vault_id, mode, secret) = (
        pending.vault_id.clone(),
        pending.mode,
        pending.secret.clone(),
    );
    let protection = if mode == DeviceUnlock::Biometric {
        device_check().unwrap_or(KeyringProtection::UserPresence)
    } else {
        KeyringProtection::DeviceUnlocked
    };
    let call = KeyringCall::Store(store::keyring_name(&vault_id), secret, protection);
    if !keyring(s, info, KeyringOp::Store { vault_id, mode }, call) {
        s.pending_device = None;
    }
}

/// This device stops unlocking the open vault: its key leaves the keyring.
pub fn disable_device_unlock(s: &mut KeysApp, info: &mut CallbackInfo) {
    let Some(vault_id) = s
        .session
        .as_ref()
        .map(|session| session.open.vault.id.clone())
    else {
        return;
    };
    let call = KeyringCall::Delete(store::keyring_name(&vault_id));
    keyring(s, info, KeyringOp::Delete { vault_id }, call);
}

/// "Unlock with Touch ID" (or the keyring): reads the picked vault's key from the keyring - the
/// OS shows its biometric prompt for a key bound to biometry - or asks azul's prompt first.
pub fn unlock_with_device(s: &mut KeysApp, info: &mut CallbackInfo) {
    let Some(v) = s.chosen_vault() else {
        return;
    };
    let (vault_id, key, name) = (v.id().to_string(), v.key.clone(), v.name().to_string());
    match s.device_unlock(&vault_id) {
        Some(DeviceUnlock::Prompt) => {
            s.biometric_for = Some((vault_id, key));
            let reason = t_args("azpasswordmanager-biometric-reason", &[("name", Arg::from(name))]);
            info.request_biometric_auth(BiometricPrompt {
                reason: AzString::from(reason),
                cancel_label: AzString::from(t("azpasswordmanager-use-password")),
                allow_device_credential: true,
            });
        }
        Some(DeviceUnlock::Biometric) => {
            // The OS shows its sheet: the one call that may.
            let reason =
                t_args("azpasswordmanager-biometric-reason", &[("name", Arg::from(name))]);
            let call = KeyringCall::Unlock(store::keyring_name(&vault_id), reason);
            if keyring(s, info, KeyringOp::Get { vault_id, key }, call) {
                s.busy = Some(t("azpasswordmanager-waiting-keyring"));
            }
        }
        Some(DeviceUnlock::Keyring) => {
            let call = KeyringCall::Get(store::keyring_name(&vault_id));
            if keyring(s, info, KeyringOp::Get { vault_id, key }, call) {
                s.busy = Some(t("azpasswordmanager-waiting-keyring"));
            }
        }
        None => s.unlock.message = t("azpasswordmanager-no-device-key"),
    }
}

/// Why the keyring did not do it, in the language of the last layout.
fn keyring_problem(result: &KeyringResult) -> String {
    t(match result {
        KeyringResult::NotFound => "azpasswordmanager-keyring-not-found",
        // The system refused, or the user did not pass the check (cancelled, no match, locked out).
        KeyringResult::Denied
        | KeyringResult::Cancelled
        | KeyringResult::Failed
        | KeyringResult::LockedOut
        | KeyringResult::WouldPrompt => "azpasswordmanager-keyring-denied",
        KeyringResult::Unavailable | KeyringResult::NotEnrolled => {
            "azpasswordmanager-keyring-unavailable"
        }
        _ => "azpasswordmanager-keyring-error",
    })
}

/// The keyring answered the request on the way.
pub extern "C" fn on_keyring_result(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(result) = info.get_keyring_result().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<KeysApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(op) = s.keyring_waiting.take() else {
        return Update::DoNothing;
    };
    match op {
        KeyringOp::Store { vault_id, mode } => match &result {
            KeyringResult::Stored => {
                s.pending_device = None;
                kit::set_value(
                    &s.kit,
                    &mut info,
                    &device_unlock_key(&vault_id),
                    mode.name(),
                );
                s.notice = t(match mode {
                    DeviceUnlock::Keyring => "azpasswordmanager-device-unlock-keyring-on",
                    _ => "azpasswordmanager-device-unlock-biometric-on",
                });
                println!("AZPASSWORDMANAGER_DEVICE_UNLOCK {vault_id} {}", mode.name());
            }
            // A keychain that cannot bind the item to biometry (an unsigned build): keep the key
            // without the binding and ask azul's biometric prompt before reading it.
            KeyringResult::Error | KeyringResult::Unavailable | KeyringResult::NotEnrolled
                if mode == DeviceUnlock::Biometric =>
            {
                if let Some(p) = s.pending_device.as_mut() {
                    p.mode = DeviceUnlock::Prompt;
                }
                store_pending_device(s, &mut info);
            }
            other => {
                s.notice = t_args(
                    "azpasswordmanager-device-unlock-not-on",
                    &[("why", Arg::from(keyring_problem(other)))],
                );
                // The key is not in the keyring: the slot that was made for it leaves the file.
                if let (Some(p), Some(session)) = (s.pending_device.take(), s.session.as_ref()) {
                    if !p.slot_id.is_empty() && !s.saving {
                        let work = Work::DisableDevice {
                            key: session.open.key.clone(),
                            state: session.open.file.clone(),
                            slot_id: p.slot_id,
                        };
                        s.saving = true;
                        spawn(&mut info, &app, &s.data_root, work);
                    }
                }
            }
        },
        KeyringOp::Get { vault_id, key } => {
            s.busy = None;
            match &result {
                KeyringResult::Retrieved(secret) => {
                    s.busy = Some(t("azpasswordmanager-unlocking"));
                    // A device key, or the vault key the earlier build kept: the vault thread
                    // tells them apart.
                    let secret = Zeroizing::new(secret.as_str().to_string());
                    spawn(
                        &mut info,
                        &app,
                        &s.data_root,
                        Work::UnlockWithDevice { key, secret },
                    );
                }
                // Gone, or invalidated (the enrolled biometrics changed since it was stored): this
                // device unlocks no more; the password does, and the user can turn it on again.
                KeyringResult::NotFound | KeyringResult::Invalidated => {
                    kit::set_value(&s.kit, &mut info, &device_unlock_key(&vault_id), "");
                    s.unlock.message = t("azpasswordmanager-device-key-gone");
                }
                other => {
                    s.unlock.message = t_args(
                        "azpasswordmanager-device-unlock-failed",
                        &[("why", Arg::from(keyring_problem(other)))],
                    );
                }
            }
        }
        KeyringOp::Delete { vault_id } => {
            kit::set_value(&s.kit, &mut info, &device_unlock_key(&vault_id), "");
            // This device's slot leaves the file as well (the setting remembers which it is).
            // A save on the way leaves the slot where it is: a slot nobody holds a key for opens
            // nothing, and the next switch off removes it.
            if let (Some(slot_id), Some(session)) = (
                setting(s, &device_slot_key(&vault_id)).filter(|_| !s.saving),
                s.session.as_ref(),
            ) {
                let work = Work::DisableDevice {
                    key: session.open.key.clone(),
                    state: session.open.file.clone(),
                    slot_id,
                };
                s.saving = true;
                spawn(&mut info, &app, &s.data_root, work);
                kit::set_value(&s.kit, &mut info, &device_slot_key(&vault_id), "");
            }
            s.notice = t("azpasswordmanager-device-unlock-off");
            println!("AZPASSWORDMANAGER_DEVICE_UNLOCK {vault_id} off");
        }
    }
    Update::RefreshDom
}

/// azul's biometric prompt answered (device unlock in `prompt` mode).
pub extern "C" fn on_biometric_result(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(result) = info.get_biometric_result().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<KeysApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some((vault_id, key)) = s.biometric_for.take() else {
        return Update::DoNothing;
    };
    match result {
        BiometricResult::Authenticated | BiometricResult::FellBackToPasscode => {
            let call = KeyringCall::Get(store::keyring_name(&vault_id));
            if keyring(s, &mut info, KeyringOp::Get { vault_id, key }, call) {
                s.busy = Some(t("azpasswordmanager-waiting-keyring"));
            }
        }
        BiometricResult::Cancelled => s.unlock.message = t("azpasswordmanager-biometric-cancelled"),
        _ => s.unlock.message = t("azpasswordmanager-biometric-failed"),
    }
    Update::RefreshDom
}

// ==== The window ====

/// The window exists: the kit's `--shot`, the vault listing, the timer.
pub extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<KeysApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    kit::on_window_created(&s.kit, &mut info);
    spawn(&mut info, &app, &s.data_root, Work::List);
    start_timer(s, &mut info, &app);
    Update::DoNothing
}

/// A close: held while a save is on the way or due (the window closes when it lands). An
/// edited item is the close guard's question (`ui.rs`).
pub extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<KeysApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    if s.has_unsaved_form() {
        return Update::DoNothing;
    }
    save(s, &mut info, &app);
    if s.saving {
        info.prevent_window_close();
        s.close_after_save = true;
        s.busy = Some(t("azpasswordmanager-saving-before-closing"));
        return Update::RefreshDom;
    }
    take_secret_off_clipboard(s, &mut info);
    // Closing: the vault's strings are overwritten before the process ends.
    if let Some(mut session) = s.session.take() {
        session.wipe();
    }
    Update::DoNothing
}

/// Input in the window: the idle lock starts over.
/// The screen locked or the machine is about to sleep: the vault locks with it, as a
/// password manager's does. An unlock or a wake leaves it locked.
pub extern "C" fn on_session_change(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use azul::dom::SessionChange;
    let locking = matches!(
        info.get_session_change().into_option(),
        Some(SessionChange::Locked | SessionChange::WillSleep)
    );
    if !locking {
        return Update::DoNothing;
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<KeysApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    if s.session.is_none() {
        return Update::DoNothing;
    }
    println!("AZKEYS_SESSION_LOCK");
    lock(s, &mut info, &app);
    Update::RefreshDom
}

pub extern "C" fn on_activity(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<KeysApp>() {
        s.touch(now());
    }
    Update::DoNothing
}
