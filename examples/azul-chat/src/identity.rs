//! This device's identity (azul-room-core's `identity`, AzMeet's CRYPTO.md section 3): its key from the keyring or the identity
//! file (`AZCHAT_IDENTITY_FILE`), made on the first start. With it the store opens and the conversations are read. The key is the
//! device's own: AzChat does not share one with AzMeet.

use azul::{error::KeyringResult, option::OptionKeyringResult, prelude::*};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_chat_core::{
    log::Log,
    seal::SealKey,
    store::Store,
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
}

/// The purpose label of the key the store is sealed under.
const STORE_PURPOSE: &str = "azchat/store/v1";

/// This device's identity: from the identity file at once, else the keyring is asked (its answer is the window's `KeyringResult`
/// event: [`on_keyring_result`]).
pub(crate) fn load_identity(data: &mut RefAny, info: &mut CallbackInfo) {
    let Some(mut guard) = data.downcast_mut::<ChatApp>() else { return };
    let s = &mut *guard;
    if s.identity.is_some() || s.keyring_step.is_some() {
        return;
    }
    match std::env::var("AZCHAT_IDENTITY_FILE").ok().filter(|p| !p.is_empty()) {
        Some(path) => match load_or_create(std::path::Path::new(&path)) {
            Ok((me, _created)) => ready(s, me, Source::File(path)),
            Err(why) => {
                eprintln!("[azchat] {why}");
                session(s, t_args("azchat-identity-file-unused", &[("why", Arg::from(why))]));
            }
        },
        None => {
            info.keyring_get(KEYRING_KEY);
            s.keyring_step = Some(KeyringStep::Get);
        }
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
    s.identity_source = Some(source);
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
            return;
        }
    }
    let mut skipped = 0;
    let rooms: Vec<String> = s.index.spaces.iter().map(|sp| sp.id.clone()).collect();
    for room in rooms {
        let Ok(loaded) = store.load(&room) else { continue };
        skipped += loaded.skipped;
        let mut log = Log::new();
        for r in &loaded.records {
            log.apply(r);
        }
        s.logs.insert(room, log);
    }
    if skipped > 0 {
        s.notice = t_args("azchat-segments-skipped", &[("count", azul_appkit::l10n::Arg::from(skipped))]);
    }
    if s.current.is_none() {
        s.current = s.index.spaces.first().map(|sp| sp.id.clone());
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
    let Some(mut guard) = data.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match (s.keyring_step.take(), result) {
        (Some(KeyringStep::Get), KeyringResult::Retrieved(secret)) => match Identity::from_secret_json(secret.as_str()) {
            Ok(me) => ready(s, me, Source::Keyring),
            Err(e) => session(s, t_args("azchat-keyring-unreadable", &[("why", Arg::from(e.to_string()))])),
        },
        (Some(KeyringStep::Get), KeyringResult::NotFound) => match Identity::generate() {
            Ok(me) => {
                let json = me.to_secret_json();
                info.keyring_store(KEYRING_KEY, json.as_str());
                s.keyring_step = Some(KeyringStep::Store);
                ready(s, me, Source::Keyring);
            }
            Err(e) => s.notice = t_args("azchat-no-device-key", &[("why", Arg::from(e.to_string()))]),
        },
        (Some(KeyringStep::Get), _) => session(s, t("azchat-keyring-unavailable")),
        (Some(KeyringStep::Store), KeyringResult::Stored) => {}
        (Some(KeyringStep::Store), _) => s.notice = t("azchat-keyring-not-kept"),
        (None, _) => {}
    }
    Update::RefreshDom
}
