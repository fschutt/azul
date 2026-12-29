//! This device's identity (azlin-room-core's `identity`, AzMeet's CRYPTO.md section 3): its key from the keyring, made on the first
//! start. With it the store opens and the conversations are read. The key is the device's own: AzChat does not share one with AzMeet.
//! A test build (cargo feature `test-hooks`) can keep the key in a file instead ([`identity_file`]).

use azul::{error::KeyringResult, option::OptionKeyringResult, prelude::*};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_chat_core::{
    backup::HistoryKey,
    log::Log,
    seal::{derive_bytes, SealKey},
    space::SpaceState,
    store::{Store, StoreError},
};
use azul_room_core::{crypto::Identity, identity::{load_or_create, Source}};

use crate::ui::{ChatApp, Reading};

/// The entry name in the keyring.
pub(crate) const KEYRING_KEY: &str = "AzChat/identity";

/// Where the keyring dialogue stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyringStep {
    Get,
    Store,
    /// The history key of the backup is asked for.
    HistoryGet,
    /// A new history key (or the one of another device) is kept.
    HistoryStore,
}

/// The entry name of the history key in the keyring.
pub(crate) const HISTORY_ENTRY: &str = "AzChat/history";

/// The purpose label of the history key of a device that has an identity file and no keyring (the test runs).
const HISTORY_PURPOSE: &str = "azchat/history-file/v1";

/// The purpose label of the key the store is sealed under.
pub(crate) const STORE_PURPOSE: &str = "azchat/store/v1";

/// The file that keeps this device's key in a test, e.g. `AZCHAT_IDENTITY_FILE=/tmp/ada.identity`: the keyring of a headless run
/// lives in memory, so only with a file is a second start the same device. The variable counts in a test build only (cargo feature
/// `test-hooks`). In the app that people install the key comes from the keyring, after Unlock, whatever stands in a shell profile.
fn identity_file() -> Option<String> {
    identity_file_in(cfg!(feature = "test-hooks"), &|name| std::env::var(name).ok())
}

/// [`identity_file`] for a build that has the test hooks (`hooks`) or not, in the environment that `var` reads.
fn identity_file_in(hooks: bool, var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if !hooks {
        return None;
    }
    var("AZCHAT_IDENTITY_FILE").filter(|path| !path.is_empty())
}

/// This device's identity at the start: from the identity file of a test build at once. The keyring is NOT asked here (the start does no keyring
/// operation): the key waits for the person's Unlock ([`unlock`]).
pub(crate) fn load_identity(data: &mut RefAny, info: &mut CallbackInfo) {
    let Some(mut guard) = data.downcast_mut::<ChatApp>() else { return };
    load_identity_in(&mut *guard, info, false);
}

/// The person pressed Unlock: the gate in front of the keyring opens and the keyring is asked (its answer is the window's
/// `KeyringResult` event: [`on_keyring_result`]).
pub(crate) fn unlock(s: &mut ChatApp, info: &mut CallbackInfo) {
    load_identity_in(s, info, true);
}

fn load_identity_in(s: &mut ChatApp, info: &mut CallbackInfo, asked: bool) {
    if s.identity.is_some() || s.keyring_step.is_some() {
        return;
    }
    match identity_file() {
        Some(path) => match load_or_create(std::path::Path::new(&path)) {
            Ok((me, _created)) => {
                ready(s, me, Source::File(path));
                start_backup(s, info);
            }
            Err(why) => {
                eprintln!("[azchat] {why}");
                session(s, t_args("azchat-identity-file-unused", &[("why", Arg::from(why))]));
            }
        },
        None if asked => {
            s.gate.open("unlock the messages");
            if s.gate.admit("get").is_ok() {
                info.keyring_get(KEYRING_KEY);
                s.keyring_step = Some(KeyringStep::Get);
            }
        }
        None => eprintln!("[azchat] the keyring is asked when the person unlocks the messages"),
    }
}

/// An identity for this run only (`why`: what the keyring said).
fn session(s: &mut ChatApp, why: String) {
    match Identity::generate() {
        Ok(me) => {
            s.notice = t_args("azchat-identity-session", &[("why", Arg::from(why.clone()))]);
            ready(s, me, Source::Session(azul_appkit::phrase::Text::plain(why)));
        }
        Err(e) => s.notice = t_args("azchat-no-device-key", &[("why", Arg::from(e.to_string()))]),
    }
}

/// The identity is here: stdout says it, the store opens and the conversations of the device are read.
fn ready(s: &mut ChatApp, me: Identity, source: Source) {
    println!("AZCHAT_IDENTITY {} {}", me.device(), source.word());
    s.me = me.device().to_string();
    let secret = me.to_secret_json();
    s.identity = Some(me);
    let for_this_run = matches!(source, Source::Session(_));
    s.identity_source = Some(source);
    if for_this_run {
        // the key is gone with this run: what it sealed could never be read, and would stand where the real key's files are
        s.reading = Reading::Conversation;
        crate::engine::start(s);
        crate::ui::apply_start_screen(s);
        return;
    }
    match SealKey::derive(secret.as_bytes(), STORE_PURPOSE) {
        Ok(key) => match Store::open(&s.data_root, key, &s.me) {
            Ok(store) => {
                s.store = Some(store);
                read_store(s);
                crate::engine::start(s);
            }
            Err(e) => s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]),
        },
        Err(e) => s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]),
    }
    crate::ui::apply_start_screen(s);
}

/// The index and the conversations the store holds, read into memory.
pub(crate) fn read_store(s: &mut ChatApp) {
    let Some(store) = s.store.as_ref() else { return };
    match store.read_index() {
        Ok(index) => s.index = index,
        Err(e) => {
            s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
            // never written over: put aside, or (when even that fails) nothing is kept in this run
            if matches!(e, StoreError::Io(_)) || store.set_index_aside().is_err() {
                s.store = None;
            }
            return;
        }
    }
    let waiting = store.read_unsent();
    crate::face::load(s);
    let Some(store) = s.store.as_ref() else { return };
    let mut skipped = 0;
    let rooms: Vec<String> = s.index.spaces.iter().map(|sp| sp.id.clone()).collect();
    for room in rooms {
        let loaded = match store.load(&room) {
            Ok(loaded) => loaded,
            Err(e) => {
                eprintln!("[azchat] {room}: {e}");
                skipped += 1;
                continue;
            }
        };
        if let Some(sp) = s.index.find_mut(&room) {
            sp.heard(&loaded.records);
        }
        skipped += loaded.skipped;
        let mut log = Log::new();
        for r in &loaded.records {
            log.apply(r);
        }
        if let Some(ids) = waiting.get(&room) {
            let records: Vec<_> = loaded.records.into_iter().filter(|r| ids.contains(&r.id)).collect();
            if !records.is_empty() {
                s.unsent.insert(room.clone(), records);
            }
        }
        s.logs.insert(room, log);
    }
    if skipped > 0 {
        s.notice = t_args("azchat-segments-skipped", &[("count", azul_appkit::l10n::Arg::from(skipped))]);
    }
    if s.current.is_none() {
        // the conversation with the newest message, at its end
        let newest = s.index.spaces.iter().filter(|sp| sp.state == SpaceState::Active).max_by_key(|sp| sp.active);
        if let Some(id) = newest.or_else(|| s.index.spaces.first()).map(|sp| sp.id.clone()) {
            s.open(&id);
        }
    }
    s.reading = Reading::Conversation;
    println!("AZCHAT_LOADED {}", s.index.spaces.len());
}

/// The keyring answered (a window event): the seed read, or a new one made and stored, or - when the keyring cannot keep one - a seed
/// for this run only.
pub(crate) extern "C" fn on_keyring_result(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let OptionKeyringResult::Some(result) = info.get_keyring_result() else {
        return Update::DoNothing;
    };
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match (s.keyring_step.take(), result) {
        (Some(KeyringStep::Get), KeyringResult::Retrieved(secret)) => match Identity::from_secret_json(secret.as_str()) {
            Ok(me) => {
                ready(s, me, Source::Keyring);
                start_backup(s, &mut info);
            }
            Err(e) => session(s, t_args("azchat-keyring-unreadable", &[("why", Arg::from(e.to_string()))])),
        },
        (Some(KeyringStep::Get), KeyringResult::NotFound) => match Identity::generate() {
            Ok(me) => {
                let json = me.to_secret_json();
                if s.gate.admit("store").is_ok() {
                    info.keyring_store(KEYRING_KEY, json.as_str());
                    s.keyring_step = Some(KeyringStep::Store);
                }
                ready(s, me, Source::Keyring);
            }
            Err(e) => s.notice = t_args("azchat-no-device-key", &[("why", Arg::from(e.to_string()))]),
        },
        (Some(KeyringStep::Get), _) => session(s, t("azchat-keyring-unavailable")),
        (Some(KeyringStep::Store), KeyringResult::Stored) => start_backup(s, &mut info),
        (Some(KeyringStep::Store), _) => {
            // the next start cannot read what this key seals: nothing more is written with it
            let why = t("azchat-keyring-not-kept");
            s.notice.clone_from(&why);
            s.identity_source = Some(Source::Session(azul_appkit::phrase::Text::plain(why)));
            s.store = None;
        }
        (Some(KeyringStep::HistoryGet), KeyringResult::Retrieved(text)) => match HistoryKey::parse(text.as_str()) {
            Some(key) => {
                s.history = Some(key);
                s.backup.has_key = true;
            }
            None => s.notice = t("azchat-history-unreadable"),
        },
        // no key yet: the storage screen asks the person whether to start a backup or to use the key of another device
        (Some(KeyringStep::HistoryGet), KeyringResult::NotFound) => {}
        (Some(KeyringStep::HistoryGet), _) => s.notice = t("azchat-keyring-unavailable"),
        (Some(KeyringStep::HistoryStore), KeyringResult::Stored) => {}
        (Some(KeyringStep::HistoryStore), _) => s.notice = t("azchat-keyring-not-kept"),
        (None, _) => {}
    }
    crate::actions::go_on(s, &mut info, &app);
    let scrolls = s.wants_scroll();
    drop(guard);
    if scrolls {
        crate::ui::scroll_later(&mut info, &data);
    }
    Update::RefreshDom
}

/// The team drive and the history key, once the device's identity is here: a drive is signed in when its folder is. The key of a run
/// with an identity file is made from the identity; the key of a device with a keyring is read from it (none yet: the person chooses
/// on the storage screen); a run with a session identity keeps nothing and so has no backup.
pub(crate) fn start_backup(s: &mut ChatApp, info: &mut CallbackInfo) {
    s.backup.signed_in = s.drive_dir.as_ref().is_some_and(|dir| dir.is_dir());
    if !s.backup.signed_in || s.history.is_some() {
        return;
    }
    match (&s.identity_source, &s.identity) {
        (Some(Source::File(_)), Some(me)) => match derive_bytes(me.to_secret_json().as_bytes(), HISTORY_PURPOSE) {
            Ok(bytes) => {
                s.history = Some(HistoryKey::from_bytes(bytes));
                s.backup.has_key = true;
            }
            Err(e) => s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]),
        },
        (Some(Source::Keyring), _) if s.keyring_step.is_none() && s.gate.admit("get").is_ok() => {
            info.keyring_get(HISTORY_ENTRY);
            s.keyring_step = Some(KeyringStep::HistoryGet);
        }
        (Some(Source::Session(_)), _) => s.backup.signed_in = false,
        _ => {}
    }
}

#[cfg(test)]
#[path = "identity_test.rs"]
mod identity_test;
