//! Platform dispatcher for system-keyring operations (`azul_layout::managers::keyring`).
//!
//! Async UI ops arrive from the capability pump via [`request`] and deliver `KeyringResult`
//! through `KeyringChannels::results` across native backends: Apple Keychain (`LAContext`),
//! Android `KeyStore` + `BiometricPrompt`, Linux `libsecret` (`fprintd`/`polkit` gate), and
//! Windows Credential Manager + DPAPI/Hello. Worker threads use [`request_blocking`] and
//! [`request_quietly_blocking`] (unprotected items only; protected ops return `WouldPrompt`).
//!
//! Entries are isolated by [`KeyringNamespace`] (defaulting to the app id, or shared namespaces
//! such as `io.azlin.shared`); legacy `com.azul.keyring` entries migrate on first access.
//! Debug builds and `test-hooks` headless/E2E runs route to the in-memory or `AZ_KEYRING_FILE`
//! stand-in (`AZ_KEYRING` overrides); release builds without `test-hooks` ignore env switches.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use azul_core::keyring::{
    KeyringNamespace, KeyringNeed, KeyringProtection, KeyringPrompt, KeyringRequest, KeyringResult,
    KeyringSupport,
};
use azul_css::AzString;
use azul_layout::managers::{shared_queue::SharedQueue, stand_in_user::StandInUser};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub mod apple;
#[cfg(target_os = "linux")]
pub mod linux;
/// What the Apple keyring decides without an Apple (OSStatus / LAError tables, the meta record, the access-control
/// flags): compiled and tested on every host; `apple.rs` (iOS + macOS) makes the calls.
pub(crate) mod apple_logic;
mod memory;
pub(crate) mod record;
#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(test)]
mod apple_invariants;
#[cfg(test)]
mod tests;

/// The variable naming the file that keeps a run's keyring instead of the
/// system's (a test stack's runs, windowed or headless). Read by builds with the cargo feature
/// `test-hooks` only.
pub const KEYRING_FILE_VAR: &str = azul_core::run_mode::KEYRING_FILE_VAR;

/// The variable that picks a run's keyring: `system`, `file` (the one
/// [`KEYRING_FILE_VAR`] names) or `memory`. Read by builds with the cargo feature `test-hooks`
/// only.
pub const KEYRING_CHOICE_VAR: &str = azul_core::run_mode::KEYRING_CHOICE_VAR;

/// Marker symbol embedded only with feature `test-hooks` so test runners can verify (`grep -a`)
/// that keyring test switches are enabled before running against a `libazul` binary.
#[cfg(feature = "test-hooks")]
#[no_mangle]
#[used]
pub static AZUL_KEYRING_TEST_HOOKS: [u8; 32] = *b"azul-keyring-test-hooks-enabled\0";

/// What a keyring op may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interaction {
    /// The op of a user's action, through the request channel: the user-check sheet (biometric /
    /// passcode / Hello / polkit) and the system's own dialogs (a keychain unlock, an "allow
    /// this app" dialog) may show.
    UserCheck,
    /// A worker thread's blocking call: the system's own dialogs may show, the user-check sheet
    /// never (an op that needs it answers `WouldPrompt`).
    Dialogs,
    /// Background work: suppresses all prompts and returns `WouldPrompt` if interaction is needed.
    Quiet,
}

impl Interaction {
    /// Whether the user-check sheet may show.
    pub(crate) const fn user_check(self) -> bool {
        matches!(self, Self::UserCheck)
    }

    /// Whether all prompts and dialogs are suppressed.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos", target_os = "ios")),
        allow(dead_code) // only the Apple keychain and libsecret have a dialog to leave out
    )]
    pub(crate) const fn quiet(self) -> bool {
        matches!(self, Self::Quiet)
    }
}

/// Where a run's keyring ops go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Backend {
    /// The platform's keyring.
    Platform,
    /// The headless stand-in in this process's memory.
    Memory,
    /// The headless stand-in in a file ([`KEYRING_FILE_VAR`]).
    File(PathBuf),
}

/// What decides which keyring a run uses.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunFacts {
    /// `AZ_KEYRING`: `system`, `file`, or `memory` (case-insensitive); other values are ignored.
    pub choice: Option<std::ffi::OsString>,
    /// `AZ_KEYRING_FILE`: the stand-in's file; a blank name is none.
    pub file: Option<std::ffi::OsString>,
    /// A headless or E2E run: it never reaches the system keyring.
    pub headless: bool,
    /// libazul is a debug build, whose secrets stay in memory unless the run
    /// asks for the system keyring.
    pub debug_build: bool,
}

impl RunFacts {
    /// The facts of this process: the hooks of its build (`azul_core::run_mode::test_hooks()`:
    /// the environment's test switches, read only by a build with the cargo feature
    /// `test-hooks`) and how libazul was built.
    fn of_this_run() -> Self {
        Self::from_hooks(azul_core::run_mode::test_hooks(), cfg!(debug_assertions))
    }

    /// Builds `RunFacts` from `hooks` (`test-hooks` env switches are empty in release builds).
    pub(crate) fn from_hooks(hooks: &azul_core::run_mode::TestHooks, debug_build: bool) -> Self {
        Self {
            choice: hooks.keyring_choice.clone(),
            file: hooks.keyring_file.clone(),
            headless: hooks.keyring_headless,
            debug_build,
        }
    }

    /// Builds `RunFacts` from `var` when `hooks` is true; ignores `var` otherwise.
    pub(crate) fn from_env(
        hooks: bool,
        var: impl Fn(&str) -> Option<std::ffi::OsString>,
        debug_build: bool,
    ) -> Self {
        let asked = if hooks {
            azul_core::run_mode::TestHooks::from_env(&var)
        } else {
            azul_core::run_mode::TestHooks::NONE
        };
        Self::from_hooks(&asked, debug_build)
    }
}

/// The keyring of this run ([`backend_for`] of its facts). A debug build that
/// keeps its secrets in memory says so once on stderr, so a developer knows
/// why a drive added in another build is not there.
fn backend_of_run() -> Backend {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let run = RunFacts::of_this_run();
    let backend = backend_for(&run);
    if backend == Backend::Memory
        && run.debug_build
        && !run.headless
        && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        eprintln!(
            "[azul] keyring: this debug build keeps its secrets in memory, not in the system \
             keyring (a build with the cargo feature test-hooks reads {KEYRING_CHOICE_VAR}=system \
             and {KEYRING_FILE_VAR}=<file> to choose another)"
        );
    }
    backend
}

/// Selects the keyring backend from `run`.
///
/// Explicit `AZ_KEYRING` values (`memory`, `file`, or `system` when not headless) take precedence;
/// otherwise a configured `AZ_KEYRING_FILE` selects `Backend::File`, headless/debug runs default
/// to `Backend::Memory`, and release windowed runs use `Backend::Platform`.
pub(crate) fn backend_for(run: &RunFacts) -> Backend {
    let file = run
        .file
        .clone()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let choice = run
        .choice
        .as_ref()
        .and_then(|choice| choice.to_str())
        .map(|choice| choice.trim().to_ascii_lowercase());
    match choice.as_deref() {
        Some("memory") => return Backend::Memory,
        Some("file") => return file.map_or(Backend::Memory, Backend::File),
        Some("system") if !run.headless => return Backend::Platform,
        _ => {}
    }
    match file {
        Some(path) => Backend::File(path),
        None if run.headless || run.debug_build => Backend::Memory,
        None => Backend::Platform,
    }
}

/// The service `namespace` names: its own, or the app's id for the app's own
/// namespace (`AppConfig::app_id`, or what the bundle / package declares).
#[must_use]
pub fn service_of(namespace: &KeyringNamespace) -> String {
    if namespace.is_app() {
        crate::desktop::app_identity::current().id.clone()
    } else {
        namespace.service.as_str().trim().to_string()
    }
}

/// Dispatches one async keyring request in `namespace` and pushes its `KeyringResult` to `results`.
///
/// Desktop backends (Apple Keychain, Windows Credential Manager, Linux libsecret) run on a spawned
/// thread; Android delegates to JNI; unsupported targets return `Unavailable`. Stand-in backends
/// evaluate interactive prompts against `user`.
pub fn request(
    namespace: &KeyringNamespace,
    req: &KeyringRequest,
    results: &SharedQueue<KeyringResult>,
    user: &StandInUser,
) {
    let service = service_of(namespace);
    let backend = backend_of_run();
    crate::plog_info!("[keyring] a {} goes to the {} keyring", op_name(req), backend_name(&backend));
    match backend {
        Backend::Platform => platform_request(service, req, results),
        stand_in => results.push(answer_with(
            &service,
            req,
            &stand_in,
            Interaction::UserCheck,
            user,
        )),
    }
}

/// The op of `req`, for the log: never its key or its secret.
const fn op_name(req: &KeyringRequest) -> &'static str {
    match req {
        KeyringRequest::Store { .. } => "store",
        KeyringRequest::Get { .. } => "get",
        KeyringRequest::Unlock { .. } => "unlock",
        KeyringRequest::Delete { .. } => "delete",
    }
}

/// The backend's name, for the log.
const fn backend_name(backend: &Backend) -> &'static str {
    match backend {
        Backend::Platform => "platform",
        Backend::Memory => "memory",
        Backend::File(_) => "file",
    }
}

/// [`request`] on the platform's keyring: answered through the result queue.
fn platform_request(service: String, req: &KeyringRequest, results: &SharedQueue<KeyringResult>) {
    #[cfg(target_os = "android")]
    {
        // Android storage is already scoped to the app; namespace is unused.
        let _ = service;
        android::request(req, results);
    }
    #[cfg(any(
        target_os = "ios",
        target_os = "macos",
        target_os = "windows",
        target_os = "linux"
    ))]
    {
        let req = req.clone();
        let results = results.clone();
        std::thread::spawn(move || {
            results.push(answer_with(
                &service,
                &req,
                &Backend::Platform,
                Interaction::UserCheck,
                &StandInUser::new(),
            ));
        });
    }
    #[cfg(not(any(
        target_os = "ios",
        target_os = "macos",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    )))]
    {
        let _ = (service, req);
        results.push(KeyringResult::Unavailable);
    }
}

/// Runs a synchronous keyring operation on the calling thread (for worker threads).
///
/// System keychain unlock dialogs may appear, but user-check sheets are never shown (ops
/// requiring user verification or protected items return `WouldPrompt`).
#[must_use]
pub fn request_blocking(namespace: &KeyringNamespace, req: &KeyringRequest) -> KeyringResult {
    answer_with(
        &service_of(namespace),
        req,
        &backend_of_run(),
        Interaction::Dialogs,
        &process_user(),
    )
}

/// [`request_blocking`] that never shows anything: an op the system would have
/// to ask the user for answers `WouldPrompt` (see the module). For background work,
/// which must not raise a dialog the user did not ask for.
#[must_use]
pub fn request_quietly_blocking(namespace: &KeyringNamespace, req: &KeyringRequest) -> KeyringResult {
    answer_with(
        &service_of(namespace),
        req,
        &backend_of_run(),
        Interaction::Quiet,
        &process_user(),
    )
}

/// Whether this run's keyring is a stand-in (the memory or the file of a debug build or a test
/// run) and not the system's: what a scenario that drives the keyring asks first.
#[must_use]
pub fn is_stand_in_run() -> bool {
    backend_for(&RunFacts::of_this_run()) != Backend::Platform
}

/// Returns the app's stand-in user for worker calls without context, or an unenrolled default.
fn process_user() -> StandInUser {
    crate::desktop::process_app::services()
        .map_or_else(StandInUser::new, |services| services.biometric.user)
}

/// What a read of `key` in `namespace` needs, asked quietly: the item's record only, never a
/// sheet. See `azul_core::keyring::KeyringNeed`.
#[must_use]
pub fn need_for(namespace: &KeyringNamespace, key: &AzString) -> KeyringNeed {
    need_in(&service_of(namespace), key.as_str(), &backend_of_run(), &process_user())
}

/// What this device does for `protection`, asked quietly. See
/// `azul_core::keyring::KeyringSupport`.
#[must_use]
pub fn support_for(protection: KeyringProtection) -> KeyringSupport {
    support_in(protection, &backend_of_run(), &process_user())
}

/// Runs a single operation in `service` on `backend` with system dialogs allowed (`Dialogs`),
/// migrating any matching legacy shared-service entry into `service` first.
#[cfg(test)]
pub(crate) fn answer_in(service: &str, req: &KeyringRequest, backend: &Backend) -> KeyringResult {
    answer_with(service, req, backend, Interaction::Dialogs, &StandInUser::new())
}

/// [`answer_in`] with what the op may show (`interaction`) and, for the stand-ins, the scripted
/// user that answers a sheet. On the platform's keyring the move and the op run as one turn
/// ([`platform_turn`]).
pub(crate) fn answer_with(
    service: &str,
    req: &KeyringRequest,
    backend: &Backend,
    interaction: Interaction,
    user: &StandInUser,
) -> KeyringResult {
    // The same on every system: libsecret kept a secret with a NUL as "" (a C string ends there).
    if has_nul(service, req) {
        return KeyringResult::Error;
    }
    // The same on every system: the user-check sheet shows only where the user asked for it. An
    // op that needs it anywhere else answers WouldPrompt before any keyring is touched.
    if req.may_show_sheet() && !interaction.user_check() {
        return KeyringResult::WouldPrompt;
    }
    let run = || {
        if service != KeyringNamespace::LEGACY_SERVICE && namespaces_apply(backend) {
            fold_legacy(service, req.key(), backend, interaction);
        }
        op_in(service, req, backend, interaction, user)
    };
    match backend {
        Backend::Platform => platform_turn(interaction, run),
        _ => run(),
    }
}

/// Returns `true` if `backend` isolates namespaces (Android platform storage is already app-scoped).
fn namespaces_apply(backend: &Backend) -> bool {
    !(cfg!(target_os = "android") && *backend == Backend::Platform)
}

/// Rejects embedded NUL bytes in `service`, key, or secret so C-string backends (such as libsecret)
/// cannot silently truncate values.
pub(crate) fn has_nul(service: &str, req: &KeyringRequest) -> bool {
    service.contains('\0')
        || req.key().as_str().contains('\0')
        || matches!(req, KeyringRequest::Store { secret, .. } if secret.as_str().contains('\0'))
}

/// The most one Windows Credential Manager entry holds: `CRED_MAX_CREDENTIAL_BLOB_SIZE`, 5 * 512 bytes.
pub(crate) const CREDENTIAL_BLOB_MAX: usize = 2560;

/// Returns an explanatory error if `len` exceeds Windows Credential Manager's 2560-byte limit.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn blob_refusal(len: usize) -> Option<String> {
    (len > CREDENTIAL_BLOB_MAX).then(|| {
        format!(
            "a Credential Manager entry holds at most {CREDENTIAL_BLOB_MAX} bytes; this secret has {len}"
        )
    })
}

/// What a quiet op finds out about the system's default collection (libsecret) before it touches
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) enum Collection {
    /// It is there and open.
    Unlocked,
    /// It is there and locked: touching it asks the user for the keyring's password.
    Locked,
    /// No default collection exists yet (a store would prompt to create one; reads return `NotFound`).
    Missing,
    /// Collection lock state unavailable (older libsecret or failed query); proceed normally.
    Unknown,
}

/// Resolves a quiet operation from `state` without triggering libsecret prompts (`None` to continue).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn quiet_verdict(state: Collection, req: &KeyringRequest) -> Option<KeyringResult> {
    match (state, req) {
        (Collection::Locked, _) | (Collection::Missing, KeyringRequest::Store { .. }) => {
            Some(KeyringResult::WouldPrompt)
        }
        (Collection::Missing, KeyringRequest::Get { .. } | KeyringRequest::Unlock { .. }) => {
            Some(KeyringResult::NotFound)
        }
        (Collection::Missing, KeyringRequest::Delete { .. }) => Some(KeyringResult::Deleted),
        (Collection::Unlocked | Collection::Unknown, _) => None,
    }
}

/// Executes one operation in `service` on `backend` without legacy migration.
fn op_in(
    service: &str,
    req: &KeyringRequest,
    backend: &Backend,
    interaction: Interaction,
    user: &StandInUser,
) -> KeyringResult {
    match backend {
        Backend::Platform => platform_blocking(service, req, interaction),
        Backend::Memory => memory::answer(service, req, interaction, user),
        Backend::File(path) => memory::answer_in_file(service, req, path, interaction, user),
    }
}

/// What a read of `key` in `service` needs on `backend` (see [`need_for`]).
pub(crate) fn need_in(
    service: &str,
    key: &str,
    backend: &Backend,
    user: &StandInUser,
) -> KeyringNeed {
    if service.contains('\0') || key.contains('\0') {
        return KeyringNeed::Error;
    }
    match backend {
        Backend::Platform => platform_need(service, key),
        Backend::Memory => memory::need(service, key, user),
        Backend::File(path) => memory::need_in_file(service, key, path, user),
    }
}

/// What `backend` does for `protection` (see [`support_for`]).
pub(crate) fn support_in(
    protection: KeyringProtection,
    backend: &Backend,
    user: &StandInUser,
) -> KeyringSupport {
    match backend {
        Backend::Platform => platform_support(protection),
        Backend::Memory | Backend::File(_) => memory::support(protection, user),
    }
}

/// Platform `(service, key)` pairs already checked for legacy migration this process (stand-ins
/// re-check on every access since test files may be seeded externally). Held across each move.
static FOLDED: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

/// Migrates `key` from `KeyringNamespace::LEGACY_SERVICE` into `service` (or deletes the stale
/// legacy copy if `service` already has one). Retries on transient failures like a locked keyring.
fn fold_legacy(service: &str, key: &AzString, backend: &Backend, interaction: Interaction) {
    let marker = (service.to_string(), key.as_str().to_string());
    let mut folded = FOLDED.lock().unwrap_or_else(PoisonError::into_inner);
    let platform = *backend == Backend::Platform;
    if platform && folded.contains(&marker) {
        return;
    }
    let moved = match backend {
        Backend::Platform => platform_move(key, service, interaction),
        stand_in => move_by_copy(key, service, stand_in, interaction),
    };
    if moved && platform {
        folded.insert(marker);
    }
}

/// Migrates a legacy entry by reading, writing to `service`, and deleting the legacy entry.
/// Returns `true` once no entry remains in the legacy service.
fn move_by_copy(
    key: &AzString,
    service: &str,
    backend: &Backend,
    interaction: Interaction,
) -> bool {
    let legacy = KeyringNamespace::LEGACY_SERVICE;
    // Legacy shared entries are always unprotected, so migration never prompts.
    let user = StandInUser::new();
    let op = |service: &str, req: &KeyringRequest| op_in(service, req, backend, interaction, &user);
    let secret = match op(legacy, &KeyringRequest::Get { key: key.clone() }) {
        KeyringResult::Retrieved(secret) => secret,
        KeyringResult::NotFound => return true,
        _ => return false,
    };
    match op(service, &KeyringRequest::Get { key: key.clone() }) {
        KeyringResult::Retrieved(_) => {}
        KeyringResult::NotFound => {
            let store = KeyringRequest::Store {
                key: key.clone(),
                secret,
                protection: KeyringProtection::DeviceUnlocked,
                prompt: KeyringPrompt::default(),
            };
            if op(service, &store) != KeyringResult::Stored {
                return false;
            }
        }
        _ => return false,
    }
    op(legacy, &KeyringRequest::Delete { key: key.clone() }) == KeyringResult::Deleted
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
fn platform_blocking(service: &str, req: &KeyringRequest, interaction: Interaction) -> KeyringResult {
    apple::handle(service, req, interaction)
}

/// The Windows keyring: the Credential Manager never asks; a protected item behind the Hello
/// gesture shows the Hello sheet for an `Unlock` ([`Interaction::UserCheck`]) only.
#[cfg(target_os = "windows")]
fn platform_blocking(service: &str, req: &KeyringRequest, interaction: Interaction) -> KeyringResult {
    windows::handle(service, req, interaction)
}

/// libsecret asks only to unlock a locked collection: a quiet op looks first (see the module); a
/// protected item runs the fprintd / polkit check first for an `Unlock` only.
#[cfg(target_os = "linux")]
fn platform_blocking(service: &str, req: &KeyringRequest, interaction: Interaction) -> KeyringResult {
    linux::handle(service, req, interaction)
}

/// Android's KeyStore: a worker thread's call reaches the helper's synchronous entry (an
/// unprotected item needs no sheet, so no callback); the user-check sheet comes through
/// [`android::request`] only.
#[cfg(target_os = "android")]
fn platform_blocking(
    _service: &str,
    req: &KeyringRequest,
    interaction: Interaction,
) -> KeyringResult {
    android::blocking(req, interaction)
}

/// Other targets have no keyring.
#[cfg(not(any(
    target_os = "ios",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "android"
)))]
fn platform_blocking(
    _service: &str,
    _req: &KeyringRequest,
    _interaction: Interaction,
) -> KeyringResult {
    KeyringResult::Unavailable
}

/// What a read needs on the platform's keyring (the item's record, never a sheet).
#[cfg(any(target_os = "ios", target_os = "macos"))]
fn platform_need(service: &str, key: &str) -> KeyringNeed {
    apple::needs_prompt(service, key)
}

#[cfg(target_os = "windows")]
fn platform_need(service: &str, key: &str) -> KeyringNeed {
    windows::needs_prompt(service, key)
}

#[cfg(target_os = "linux")]
fn platform_need(service: &str, key: &str) -> KeyringNeed {
    linux::needs_prompt(service, key)
}

#[cfg(target_os = "android")]
fn platform_need(_service: &str, key: &str) -> KeyringNeed {
    android::needs_prompt(key)
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "android"
)))]
fn platform_need(_service: &str, _key: &str) -> KeyringNeed {
    KeyringNeed::Unavailable
}

/// What the platform's keyring does for `protection`.
#[cfg(any(target_os = "ios", target_os = "macos"))]
fn platform_support(protection: KeyringProtection) -> KeyringSupport {
    apple::support(protection)
}

#[cfg(target_os = "windows")]
fn platform_support(protection: KeyringProtection) -> KeyringSupport {
    windows::support(protection)
}

#[cfg(target_os = "linux")]
fn platform_support(protection: KeyringProtection) -> KeyringSupport {
    linux::support(protection)
}

#[cfg(target_os = "android")]
fn platform_support(protection: KeyringProtection) -> KeyringSupport {
    android::support(protection)
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "android"
)))]
fn platform_support(_protection: KeyringProtection) -> KeyringSupport {
    KeyringSupport::Unavailable
}

/// One turn at the Apple keychain: the ops of this process take turns there, as
/// a quiet op turns the keychain's prompts off for the whole process while it
/// runs ([`apple::in_turn`]).
#[cfg(any(target_os = "ios", target_os = "macos"))]
fn platform_turn<T>(interaction: Interaction, op: impl FnOnce() -> T) -> T {
    apple::in_turn(interaction.quiet(), op)
}

/// The other keyrings need no turns.
#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn platform_turn<T>(_interaction: Interaction, op: impl FnOnce() -> T) -> T {
    op()
}

/// The Keychain moves an item by changing its service: the secret is not read
/// and a biometry-bound item stays bound. A quiet move runs with the prompts
/// off already ([`platform_turn`]).
#[cfg(any(target_os = "ios", target_os = "macos"))]
fn platform_move(key: &AzString, service: &str, _interaction: Interaction) -> bool {
    apple::move_entry(key.as_str(), KeyringNamespace::LEGACY_SERVICE, service)
}

/// Non-Apple backends have no protected legacy entries to preserve, so copy-and-delete suffices.
#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn platform_move(key: &AzString, service: &str, interaction: Interaction) -> bool {
    move_by_copy(key, service, &Backend::Platform, interaction)
}

/// Synchronous system keyring interface for worker threads (unlike `CallbackInfo::keyring_*`, which delivers results asynchronously as `KeyringResult` events).
///
/// - Accesses the same underlying keyring (or headless/E2E stand-in) as the async UI API.
/// - Operates on unprotected items only without displaying biometric/passcode/Hello sheets; protected items return `WouldPrompt` (unlock via `CallbackInfo::keyring_unlock`).
/// - Blocking calls may still trigger system keychain unlock or ACL dialogs; `*_quietly*` variants suppress all prompts.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[allow(clippy::pub_underscore_fields)] // _reserved: FFI/api.json static-namespace placeholder
                                        // field
pub struct Keyring {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

impl Default for Keyring {
    fn default() -> Self {
        Self::new()
    }
}

fn plain_store(key: AzString, secret: AzString) -> KeyringRequest {
    let mut secret = secret;
    secret.set_secret(true);
    KeyringRequest::Store {
        key,
        secret,
        protection: KeyringProtection::DeviceUnlocked,
        prompt: KeyringPrompt::default(),
    }
}

impl Keyring {
    /// Returns a zero-initialised namespace handle. Static-only - the struct
    /// is just a hook for the FFI layer.
    #[must_use]
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }

    /// Synchronously reads the secret stored under `key` in the application's namespace without showing an auth sheet.
    ///
    /// - Returns `Retrieved`, `NotFound`, or an error/prompt status (`WouldPrompt` for protected items, `Invalidated`, `Denied`, `Unavailable`, `Error`).
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// The requested blocking as `KeyringResult` (passed as `KeyringResult`).
    #[must_use]
    pub fn get_blocking(key: AzString) -> KeyringResult {
        Self::get_blocking_in(KeyringNamespace::app(), key)
    }

    /// Synchronously stores an unprotected `secret` under `key` in the application's namespace, overwriting any existing entry without showing an auth sheet.
    ///
    /// - Use `CallbackInfo::keyring_store_protected` to store protected items.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `secret` - Secret string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringResult` value from `Keyring::store_blocking`.
    #[must_use]
    pub fn store_blocking(key: AzString, secret: AzString) -> KeyringResult {
        Self::store_blocking_in(KeyringNamespace::app(), key, secret)
    }

    /// Removes the item stored under `key` in the app's own namespace, on this
    /// thread: `Deleted` (also when there was none), or why not.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringResult` value from `Keyring::delete_blocking`.
    #[must_use]
    pub fn delete_blocking(key: AzString) -> KeyringResult {
        Self::delete_blocking_in(KeyringNamespace::app(), key)
    }

    /// Reads the secret stored under `key` in `namespace` (the entries apps
    /// share live in the namespace they all name), on this thread.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// The requested blocking in as `KeyringResult` (passed as `KeyringResult`).
    #[must_use]
    pub fn get_blocking_in(namespace: KeyringNamespace, key: AzString) -> KeyringResult {
        request_blocking(&namespace, &KeyringRequest::Get { key })
    }

    /// Stores `secret` under `key` in `namespace`, unprotected, on this thread.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `secret` - Secret string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringResult` value from `Keyring::store_blocking_in`.
    #[must_use]
    pub fn store_blocking_in(
        namespace: KeyringNamespace,
        key: AzString,
        secret: AzString,
    ) -> KeyringResult {
        request_blocking(&namespace, &plain_store(key, secret))
    }

    /// Removes the item stored under `key` in `namespace`, on this thread.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringResult` value from `Keyring::delete_blocking_in`.
    #[must_use]
    pub fn delete_blocking_in(namespace: KeyringNamespace, key: AzString) -> KeyringResult {
        request_blocking(&namespace, &KeyringRequest::Delete { key })
    }

    /// Reads a credential from `namespace` without triggering interactive OS unlock or biometric prompts (returns `Denied` if user interaction would be required).
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// The requested quietly in as `KeyringResult` (passed as `KeyringResult`).
    #[must_use]
    pub fn get_quietly_in(namespace: KeyringNamespace, key: AzString) -> KeyringResult {
        request_quietly_blocking(&namespace, &KeyringRequest::Get { key })
    }

    /// `store_blocking_in` without ever showing a prompt (`Denied` where
    /// the system would have to ask).
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `secret` - Secret string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringResult` value from `Keyring::store_quietly_in`.
    #[must_use]
    pub fn store_quietly_in(
        namespace: KeyringNamespace,
        key: AzString,
        secret: AzString,
    ) -> KeyringResult {
        request_quietly_blocking(&namespace, &plain_store(key, secret))
    }

    /// `delete_blocking_in` without ever showing a prompt (`Denied`
    /// where the system would have to ask).
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringResult` value from `Keyring::delete_quietly_in`.
    #[must_use]
    pub fn delete_quietly_in(namespace: KeyringNamespace, key: AzString) -> KeyringResult {
        request_quietly_blocking(&namespace, &KeyringRequest::Delete { key })
    }

    /// Quietly queries item metadata in the application's namespace without showing an auth sheet (see `needs_prompt_in`).
    ///
    /// - Reports whether reading `key` requires no prompt, biometric verification, biometric or passcode, or unlocking the keyring.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringNeed` value from `Keyring::needs_prompt`.
    #[must_use]
    pub fn needs_prompt(key: AzString) -> KeyringNeed {
        Self::needs_prompt_in(KeyringNamespace::app(), key)
    }

    /// `needs_prompt` in `namespace`.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringNeed` value from `Keyring::needs_prompt_in`.
    #[must_use]
    pub fn needs_prompt_in(namespace: KeyringNamespace, key: AzString) -> KeyringNeed {
        need_for(&namespace, &key)
    }

    /// Quietly queries device support for `protection` without prompting.
    ///
    /// - Returns `Hardware` (OS/secure hardware releases secret after user verification), `Library` (azul gates an unprotected item), `NotEnrolled` (no biometric or passcode configured), or `Unavailable`.
    /// - For `DeviceUnlocked`, reports whether the platform keyring is functional.
    ///
    /// # Arguments
    ///
    /// * `protection` - Protection parameter (`KeyringProtection`, passed as `KeyringProtection`).
    ///
    /// # Returns
    ///
    /// Resulting `KeyringSupport` value from `Keyring::support`.
    #[must_use]
    pub fn support(protection: KeyringProtection) -> KeyringSupport {
        support_for(protection)
    }
}
