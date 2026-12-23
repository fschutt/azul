//! Apple (iOS + macOS) keyring backend using Keychain generic passwords (`security-framework`).
//!
//! Protected items (`UserPresence`, `Biometric`) carry `SecAccessControl` (`.userPresence` /
//! `.biometryCurrentSet`) alongside an unprotected metadata item (`<service>.azul-meta`) so
//! enrolled-biometry deletions report `Invalidated` instead of `NotFound`.
//!
//! - Only [`KeyringRequest::Unlock`] may show an `LAContext` prompt; `Get` and quiet operations pass
//!   `kSecUseAuthenticationUISkip` and return `WouldPrompt` for protected items.
//! - Protected `Store` fails with `NotEnrolled`/`Unavailable` rather than weakening protection.
//! - Operations run on the dispatcher's worker thread so authentication sheets never block the UI.
//! - macOS has two keychains. A program signed with the entitlement `keychain-access-groups` keeps the items of a
//!   service in the data protection keychain when the entitlement names a group for that service, `<team>.<service>`
//!   ([`team_group`]): every program of the team with that group shares them and the system asks nothing, but for an
//!   item with a protection level, which it asks Touch ID or the password for. What such a program finds only in the
//!   login keychain moves over. A service without a group stays in the login keychain, where the team's command line
//!   tools find it: they cannot have the entitlement. So does everything of a program without it (a try-out build):
//!   macOS asks about each item another program made, by the label the item was made with, and protected levels
//!   return `Unavailable`.
//! - A query that names no keychain reaches BOTH on macOS (`SecItemCategorizeQuery` in Apple's SecItem.cpp). One that
//!   is meant for the login keychain names it ([`in_login_keychain`]).

use std::sync::{Mutex, PoisonError};

use azul_core::keyring::{KeyringNeed, KeyringProtection, KeyringPrompt, KeyringRequest, KeyringResult, KeyringSupport};
use objc2::rc::Retained;
use objc2_foundation::NSString;
use objc2_local_authentication::{LAContext, LAPolicy};
#[cfg(target_os = "macos")]
use security_framework::os::macos::keychain::SecKeychain;
use security_framework::{
    access_control::{ProtectionMode, SecAccessControl},
    item::{update_item, ItemClass, ItemSearchOptions, ItemUpdateOptions, Limit, SearchResult},
    passwords::{delete_generic_password_options, generic_password, set_generic_password_options, PasswordOptions},
};

use super::{
    apple_logic::{
        self as logic, access_flags, decode_meta, encode_meta, meta_service, DeviceState, ItemState, Level, Need,
        Outcome, ERR_SEC_DUPLICATE_ITEM, ERR_SEC_ITEM_NOT_FOUND, ERR_SEC_PARAM,
    },
    Interaction,
};

// LAPolicy values (`<LocalAuthentication/LAPublicDefines.h>`): 1 = biometrics only, 2 = biometrics or the passcode.
const POLICY_BIOMETRICS: isize = 1;
const POLICY_WITH_PASSCODE: isize = 2;

/// Serializes keychain operations because toggling `SecKeychainSetUserInteractionAllowed` is process-wide.
static TURN: Mutex<()> = Mutex::new(());

/// Runs `op` in this process's turn at the keychain; `quiet`: with the keychain's prompts off
/// (macOS), on again before the turn passes.
pub(super) fn in_turn<T>(quiet: bool, op: impl FnOnce() -> T) -> T {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    // Dropped before the turn: the prompts are on again when the next op runs.
    #[cfg(target_os = "macos")]
    let _prompts_off = if quiet {
        SecKeychain::disable_user_interaction().ok()
    } else {
        None
    };
    #[cfg(not(target_os = "macos"))]
    let _ = quiet;
    op()
}

/// Dispatches a keyring operation on the calling thread (`Unlock` may block on an authentication sheet).
///
/// The caller holds the process's turn at the keychain (`platform_turn` in `mod.rs`, which also runs the legacy move). The turn is a
/// std mutex and it is not re-entrant: this function takes none.
pub(super) fn handle(service: &str, req: &KeyringRequest, interaction: Interaction) -> KeyringResult {
    match req {
        KeyringRequest::Store {
            key,
            secret,
            protection,
            prompt,
        } => store(service, key.as_str(), secret.as_str().as_bytes(), prompt.item_label.as_str(), *protection, interaction),
        KeyringRequest::Get { key } => get(service, key.as_str(), interaction),
        KeyringRequest::Unlock { key, prompt } => unlock(service, key.as_str(), prompt, interaction),
        KeyringRequest::Delete { key } => delete(service, key.as_str(), interaction),
    }
}

fn level_of(protection: KeyringProtection) -> Option<Level> {
    match protection {
        KeyringProtection::DeviceUnlocked => None,
        KeyringProtection::UserPresence => Some(Level::UserPresence),
        KeyringProtection::Biometric => Some(Level::Biometric),
    }
}

// Device

/// What `LAContext.canEvaluatePolicy` says about the device for `level` (never a sheet).
fn device_state_for(level: Level) -> DeviceState {
    let policy = match level {
        Level::UserPresence => LAPolicy(POLICY_WITH_PASSCODE),
        Level::Biometric => LAPolicy(POLICY_BIOMETRICS),
    };
    // SAFETY: a fresh LAContext asked a question on the calling thread.
    let context: Retained<LAContext> = unsafe { LAContext::new() };
    match unsafe { context.canEvaluatePolicy_error(policy) } {
        Ok(()) => DeviceState::Ready,
        Err(error) => logic::device_state(Some(error.code() as i64)),
    }
}

/// Whether this build can bind items to a user check: iOS always (the data protection keychain is the only one);
/// macOS only with the `keychain-access-groups` entitlement, which a signed app has and an unsigned build lacks.
fn can_bind_items() -> bool {
    cfg!(target_os = "ios") || !team_groups().is_empty()
}

/// The keychain access groups in the entitlement `keychain-access-groups` of this program's signature. None without the
/// entitlement, and none on iOS, where the system fills the group in.
#[cfg(target_os = "macos")]
fn team_groups() -> &'static [String] {
    static GROUPS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    GROUPS.get_or_init(macos::access_groups)
}

#[cfg(not(target_os = "macos"))]
const fn team_groups() -> &'static [String] {
    &[]
}

/// The group of `service` (or of the records beside it), when this program has one: `<team>.<service>`.
fn team_group(service: &str) -> Option<&'static str> {
    logic::group_of(team_groups(), service)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;

    use objc2::rc::Retained;
    use objc2_foundation::{NSArray, NSString};

    // `<Security/SecTask.h>`; the CoreFoundation types are toll-free bridged to the Foundation ones used here.
    #[link(name = "Security", kind = "framework")]
    extern "C" {
        fn SecTaskCreateFromSelf(allocator: *const c_void) -> *mut c_void;
        fn SecTaskCopyValueForEntitlement(task: *mut c_void, entitlement: *const NSString, error: *mut *mut c_void) -> *mut c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(object: *const c_void);
        fn CFGetTypeID(object: *const c_void) -> usize;
        fn CFArrayGetTypeID() -> usize;
    }

    /// What the signature of this process says; an ad hoc signature has no entitlement.
    pub(super) fn access_groups() -> Vec<String> {
        groups().unwrap_or_default()
    }

    fn groups() -> Option<Vec<String>> {
        let name = NSString::from_str("keychain-access-groups");
        // SAFETY: a task made for this process and released here. The value is released by its `Retained`, or here when it is no array.
        let groups = unsafe {
            let task = SecTaskCreateFromSelf(std::ptr::null());
            if task.is_null() {
                return None;
            }
            let value = SecTaskCopyValueForEntitlement(task, Retained::as_ptr(&name), std::ptr::null_mut());
            CFRelease(task);
            if value.is_null() {
                return None;
            }
            if CFGetTypeID(value) != CFArrayGetTypeID() {
                CFRelease(value);
                return None;
            }
            Retained::from_raw(value.cast::<NSArray<NSString>>())?
        };
        Some(groups.iter().map(|group| group.to_string()).collect())
    }
}

/// What this device does for `level`: never a sheet.
pub(super) fn support(level: KeyringProtection) -> KeyringSupport {
    let Some(level) = level_of(level) else {
        // An unprotected item is the keychain's own: the OS protects it with the device's data protection.
        return KeyringSupport::Hardware;
    };
    if !can_bind_items() {
        return KeyringSupport::Unavailable;
    }
    match device_state_for(level) {
        DeviceState::Ready | DeviceState::LockedOut => KeyringSupport::Hardware,
        DeviceState::NotEnrolled => KeyringSupport::NotEnrolled,
        DeviceState::Unavailable => KeyringSupport::Unavailable,
    }
}

// Items

/// The item `key` of `service` in the keychain of this build.
fn item(service: &str, key: &str) -> PasswordOptions {
    let mut item = PasswordOptions::new_generic_password(service, key);
    if let Some(group) = team_group(service) {
        item.use_protected_keychain();
        item.set_access_group(group);
    }
    item
}

/// A search for the item `key` of `service` in the keychain of this build.
fn search_for(service: &str, key: &str) -> ItemSearchOptions {
    let mut search = ItemSearchOptions::new();
    search.class(ItemClass::generic_password()).service(service).account(key);
    if let Some(group) = team_group(service) {
        // iOS has no other keychain than the team's.
        #[cfg(target_os = "macos")]
        search.ignore_legacy_keychains();
        search.access_group(group);
    }
    search
}

/// A search for the item `key` of `service` in the login keychain and nowhere else: a query that names no keychain reaches the
/// team's as well, and a delete would take the item out of both. `None`: this session has no login keychain.
#[cfg(target_os = "macos")]
fn in_login_keychain(service: &str, key: &str) -> Option<ItemSearchOptions> {
    let login = SecKeychain::default().ok()?;
    let mut search = ItemSearchOptions::new();
    search.keychains(&[login]).class(ItemClass::generic_password()).service(service).account(key);
    Some(search)
}

/// iOS has one keychain.
#[cfg(not(target_os = "macos"))]
const fn in_login_keychain(_service: &str, _key: &str) -> Option<ItemSearchOptions> {
    None
}

/// Writes an unprotected item. `label`: its name in the system's list and in its question. The question shows the
/// label an item was MADE with, so a new item gets it from the start.
fn write_plain(service: &str, key: &str, secret: &[u8], label: &str) -> Result<(), i32> {
    let is_new = !label.is_empty() && matches!(item_state(service, key), Ok(ItemState::Absent));
    let mut options = item(service, key);
    if is_new {
        options.set_label(label);
    }
    set_generic_password_options(secret, options).map_err(|error| error.code())?;
    if !is_new && !label.is_empty() {
        let mut update = ItemUpdateOptions::new();
        update.set_label(label);
        // The secret is written: a label that stays the older one is no failure.
        let _older_label = update_item(&search_for(service, key), &update);
    }
    Ok(())
}

/// The meta record of `key`'s protected item, when there is one (an unprotected item has none).
fn read_meta(service: &str, key: &str) -> Option<Level> {
    let bytes = generic_password(item(&meta_service(service), key)).ok()?;
    decode_meta(&bytes).map(|(level, _)| level)
}

fn write_meta(service: &str, key: &str, level: Level) -> Result<(), i32> {
    write_plain(&meta_service(service), key, &encode_meta(level, None), "")
}

fn delete_item(service: &str, key: &str) -> Result<(), i32> {
    match delete_generic_password_options(item(service, key)) {
        Ok(()) => Ok(()),
        // Already absent: a delete is idempotent.
        Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
        Err(error) => Err(error.code()),
    }
}

/// Checks item presence by querying attributes only (never triggers an authentication prompt).
fn item_state(service: &str, key: &str) -> Result<ItemState, i32> {
    let mut search = search_for(service, key);
    search.load_attributes(true).limit(Limit::Max(1));
    match search.search() {
        Ok(found) if !found.is_empty() => Ok(ItemState::Present),
        Ok(_) => Ok(ItemState::Absent),
        Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(ItemState::Absent),
        Err(error) => Err(error.code()),
    }
}

/// A secret as text; a non-UTF-8 blob was stored out-of-band, which the `AzString` surface cannot carry.
fn text_of(bytes: Vec<u8>) -> KeyringResult {
    match String::from_utf8(bytes) {
        Ok(s) => KeyringResult::Retrieved(s.into()),
        Err(_) => KeyringResult::Error,
    }
}

fn result_of(outcome: Outcome, stored: KeyringResult) -> KeyringResult {
    match outcome {
        Outcome::Ok => stored,
        Outcome::Cancelled => KeyringResult::Cancelled,
        Outcome::Failed => KeyringResult::Failed,
        Outcome::LockedOut => KeyringResult::LockedOut,
        Outcome::NotEnrolled => KeyringResult::NotEnrolled,
        Outcome::Invalidated => KeyringResult::Invalidated,
        Outcome::Denied => KeyringResult::Denied,
        Outcome::Unavailable => KeyringResult::Unavailable,
        Outcome::WouldPrompt => KeyringResult::WouldPrompt,
        Outcome::NotFound => KeyringResult::NotFound,
        Outcome::Error => KeyringResult::Error,
    }
}

// Operations

fn store(service: &str, key: &str, secret: &[u8], label: &str, protection: KeyringProtection, interaction: Interaction) -> KeyringResult {
    let Some(level) = level_of(protection) else {
        // Replace previously protected items rather than updating in place (updating can prompt);
        // delete the meta record afterwards so it cannot misclassify the plain item.
        if read_meta(service, key).is_some() {
            let _ = delete_item(service, key);
        }
        return match write_plain(service, key, secret, label) {
            Ok(()) => {
                let _ = delete_item(&meta_service(service), key);
                forget_in_login_keychain(service, key);
                KeyringResult::Stored
            }
            Err(status) => result_of(logic::after_store(status, false, DeviceState::Ready), KeyringResult::Stored),
        };
    };
    // A protected item is made from a user's action only (the dispatcher's `UserCheck`).
    if !interaction.user_check() {
        return KeyringResult::WouldPrompt;
    }
    if !can_bind_items() {
        return KeyringResult::Unavailable;
    }
    // Never a weaker store: where the device cannot do the check, the level is refused (no passcode / biometric).
    match device_state_for(level) {
        DeviceState::NotEnrolled => return KeyringResult::NotEnrolled,
        DeviceState::Unavailable => return KeyringResult::Unavailable,
        DeviceState::Ready | DeviceState::LockedOut => {}
    }
    // An access control cannot be changed in place: the old item (and its meta) go first.
    if let Err(status) = delete_item(service, key) {
        return result_of(logic::after_store(status, true, DeviceState::Ready), KeyringResult::Stored);
    }
    let access = match SecAccessControl::create_with_protection(
        Some(ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly),
        access_flags(level),
    ) {
        Ok(access) => access,
        Err(error) => {
            return result_of(logic::after_store(error.code(), true, device_state_for(level)), KeyringResult::Stored);
        }
    };
    // The data protection keychain: the only one on iOS; on macOS `item` names it (`can_bind_items` asked for the entitlement).
    let mut options = item(service, key);
    options.set_access_control(access);
    if !label.is_empty() {
        options.set_label(label);
    }
    #[cfg(target_os = "ios")]
    options.use_protected_keychain();
    match set_generic_password_options(secret, options) {
        Ok(()) => match write_meta(service, key, level) {
            Ok(()) => {
                forget_in_login_keychain(service, key);
                KeyringResult::Stored
            }
            Err(status) => {
                // No meta record = an item an app could not tell from a plain one: not kept.
                let _ = delete_item(service, key);
                result_of(logic::after_store(status, false, DeviceState::Ready), KeyringResult::Stored)
            }
        },
        Err(error) => result_of(logic::after_store(error.code(), true, device_state_for(level)), KeyringResult::Stored),
    }
}

/// Reads an unprotected item, returning `WouldPrompt` without UI if metadata indicates protection.
fn get(service: &str, key: &str, interaction: Interaction) -> KeyringResult {
    let meta = read_meta(service, key);
    if meta.is_some() {
        return match item_state(service, key) {
            Ok(state) => result_of(
                match logic::need_of(meta, state) {
                    Need::Invalidated => Outcome::Invalidated,
                    _ => Outcome::WouldPrompt,
                },
                KeyringResult::Stored,
            ),
            Err(status) => result_of(logic::after_plain_read(status, true, interaction), KeyringResult::Stored),
        };
    }
    match read_unprotected(service, key, interaction) {
        KeyringResult::NotFound => from_login_keychain(service, key, interaction),
        answer => answer,
    }
}

/// For a program that keeps its items in the keychain of its team: the item `key` that is still in the login keychain,
/// where a build without the entitlement had put it. It is written to the team's keychain, read back, and only then
/// taken out of the login keychain. macOS may ask about it once.
fn from_login_keychain(service: &str, key: &str, interaction: Interaction) -> KeyringResult {
    let Some(mut search) = team_group(service).and_then(|_| in_login_keychain(service, key)) else {
        return KeyringResult::NotFound;
    };
    let found = search.load_data(true).limit(Limit::Max(1)).search();
    let bytes = match found.map(|items| items.into_iter().find_map(|item| if let SearchResult::Data(bytes) = item { Some(bytes) } else { None })) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return KeyringResult::NotFound,
        Err(error) => return result_of(logic::after_plain_read(error.code(), false, interaction), KeyringResult::Stored),
    };
    let is_moved = write_plain(service, key, &bytes, "").is_ok() && matches!(generic_password(item(service, key)), Ok(back) if back == bytes);
    if is_moved {
        forget_in_login_keychain(service, key);
    }
    text_of(bytes)
}

/// Takes the item `key` out of the login keychain, for a program whose items are in the keychain of its team: it is
/// there, so one that stays behind does no harm (the team's keychain is read first).
fn forget_in_login_keychain(service: &str, key: &str) {
    if let Some(search) = team_group(service).and_then(|_| in_login_keychain(service, key)) {
        let _ = search.delete();
    }
}

/// Reads an item without showing UI via `kSecUseAuthenticationUISkip`, returning `WouldPrompt` if
/// authentication is required (falls back to `get_generic_password` on `errSecParam`).
fn read_unprotected(service: &str, key: &str, interaction: Interaction) -> KeyringResult {
    let mut search = search_for(service, key);
    search.load_data(true).limit(Limit::Max(1)).skip_authenticated_items(true);
    let status = match search.search() {
        Ok(found) => {
            let data = found.into_iter().find_map(|item| match item {
                SearchResult::Data(bytes) => Some(bytes),
                _ => None,
            });
            match data {
                Some(bytes) => return text_of(bytes),
                // Skipped (it wants a user check) or not there: the attributes tell which.
                None => ERR_SEC_ITEM_NOT_FOUND,
            }
        }
        Err(error) if error.code() == ERR_SEC_PARAM => {
            return match generic_password(item(service, key)) {
                Ok(bytes) => text_of(bytes),
                Err(error) => result_of(logic::after_plain_read(error.code(), false, interaction), KeyringResult::Stored),
            };
        }
        Err(error) => error.code(),
    };
    if status == ERR_SEC_ITEM_NOT_FOUND {
        return match item_state(service, key) {
            // There, and not handed over: a user check (or the keychain's own dialog) was needed.
            Ok(ItemState::Present) => KeyringResult::WouldPrompt,
            Ok(ItemState::Absent) => KeyringResult::NotFound,
            Err(status) => result_of(logic::after_plain_read(status, false, interaction), KeyringResult::Stored),
        };
    }
    result_of(logic::after_plain_read(status, false, interaction), KeyringResult::Stored)
}

/// `keyring_unlock`: the ONLY read that may show the sheet. An unprotected item is read plainly.
fn unlock(service: &str, key: &str, prompt: &KeyringPrompt, interaction: Interaction) -> KeyringResult {
    let meta = read_meta(service, key);
    if meta.is_none() {
        // No meta record: a plain item, read as it is - unless the keychain says it is bound to a check anyway (an item an
        // older azul made with an access control, before the records existed): the sheet below reads that one.
        match read_unprotected(service, key, interaction) {
            KeyringResult::WouldPrompt => {}
            KeyringResult::NotFound => return from_login_keychain(service, key, interaction),
            plain => return plain,
        }
    }
    let level = meta.unwrap_or(Level::UserPresence);
    if !interaction.user_check() {
        return KeyringResult::WouldPrompt;
    }
    let context: Retained<LAContext> = unsafe { LAContext::new() };
    let reason = crate::desktop::extra::info_plist::prompt_reason_or_default(prompt.reason.as_str());
    // SAFETY: plain property setters on the context this function owns.
    unsafe {
        context.setLocalizedReason(&NSString::from_str(&reason));
        if !prompt.cancel_label.as_str().is_empty() {
            context.setLocalizedCancelTitle(Some(&NSString::from_str(prompt.cancel_label.as_str())));
        }
    }
    let mut search = search_for(service, key);
    search.load_data(true).limit(Limit::Max(1));
    // The context carries the reason and the cancel title of the sheet. The typed setter wants a `core-foundation`
    // object, a crate this one does not depend on; the raw one takes the retained context as it is.
    #[allow(deprecated)]
    // SAFETY: `into_raw` hands over the +1 the search options release when they are dropped.
    unsafe {
        search.authentication_context(Retained::into_raw(context).cast());
    }
    let (status, data) = match search.search() {
        Ok(found) => {
            let data = found.into_iter().find_map(|item| match item {
                SearchResult::Data(bytes) => Some(bytes),
                _ => None,
            });
            match data {
                Some(bytes) => (0, Some(bytes)),
                None => (ERR_SEC_ITEM_NOT_FOUND, None),
            }
        }
        Err(error) => (error.code(), None),
    };
    if let Some(bytes) = data {
        return text_of(bytes);
    }
    let device = if matches!(status, logic::ERR_SEC_AUTH_FAILED | ERR_SEC_PARAM) {
        device_state_for(level)
    } else {
        DeviceState::Ready
    };
    if status != 0 && status != ERR_SEC_ITEM_NOT_FOUND {
        crate::log_warn!(
            crate::desktop::shell2::common::debug_server::LogCategory::Platform,
            "[keyring] unlock of {:?}: the keychain answered OSStatus {}",
            key,
            status
        );
    }
    result_of(logic::after_unlock(status, device, true), KeyringResult::Stored)
}

/// `keyring_delete`: the item and its meta record; deleting what is not there is a success.
fn delete(service: &str, key: &str, interaction: Interaction) -> KeyringResult {
    // the login keychain first: one that could not be removed there would come back at the next read
    if let Some(search) = team_group(service).and_then(|_| in_login_keychain(service, key)) {
        if let Err(error) = search.delete() {
            if error.code() != ERR_SEC_ITEM_NOT_FOUND {
                return result_of(logic::after_plain_read(error.code(), false, interaction), KeyringResult::Deleted);
            }
        }
    }
    let item = delete_item(service, key);
    let meta = delete_item(&meta_service(service), key);
    match (item, meta) {
        (Ok(()), Ok(())) => KeyringResult::Deleted,
        (Err(status), _) | (_, Err(status)) => result_of(logic::after_plain_read(status, false, interaction), KeyringResult::Deleted),
    }
}

/// `Keyring::needs_prompt`: what a `keyring_unlock` of `key` would do, from the meta record and the item's attributes
/// (never its secret): never a sheet.
pub(super) fn needs_prompt(service: &str, key: &str) -> KeyringNeed {
    let meta = read_meta(service, key);
    match item_state(service, key) {
        Ok(state) => match logic::need_of(meta, state) {
            Need::NotFound => KeyringNeed::NotFound,
            Need::Nothing => KeyringNeed::Nothing,
            Need::UserPresence => KeyringNeed::UserPresence,
            Need::Biometric => KeyringNeed::Biometric,
            Need::Invalidated => KeyringNeed::Invalidated,
        },
        Err(status) => match logic::after_plain_read(status, meta.is_some(), Interaction::Quiet) {
            Outcome::Unavailable => KeyringNeed::Unavailable,
            _ => KeyringNeed::Error,
        },
    }
}

/// Moves `key` and its metadata from service `from` to `to` without reading the secret
/// (preserving access control); removes the `from` entry if `to` already holds one.
pub(super) fn move_entry(key: &str, from: &str, to: &str) -> bool {
    let moved = move_one(key, from, to);
    let meta_moved = move_one(key, &meta_service(from), &meta_service(to));
    moved && meta_moved
}

fn move_one(key: &str, from: &str, to: &str) -> bool {
    let mut update = ItemUpdateOptions::new();
    update.set_service(to);
    match update_item(&search_for(from, key), &update) {
        Ok(()) => true,
        Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => true,
        Err(e) if e.code() == ERR_SEC_DUPLICATE_ITEM => match delete_generic_password_options(item(from, key)) {
            Ok(()) => true,
            Err(e) => e.code() == ERR_SEC_ITEM_NOT_FOUND,
        },
        Err(_) => false,
    }
}
