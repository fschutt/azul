//! Windows passkeys through webauthn.dll (Windows 10 1903 and later):
//! `WebAuthNAuthenticatorMakeCredential` and `WebAuthNAuthenticatorGetAssertion` show the system's
//! dialog (Windows Hello, a security key, a phone) over the foreground window. PRF through
//! hmac-secret: a `get` evaluates it from API version 4, a `create` enables it from version 4
//! (the `hmac-secret` extension) or 6 (`bEnablePrf`); below 4 PRF gives no output.
//!
//! webauthn.dll is opened from System32 at each call, never linked, so a Windows without it still
//! starts the app and answers `NotAvailable`. The calls block: each request runs on a thread of
//! its own, and its poll in the request queue owns it (no registry of its own). An answer or the
//! timeout ends it there; `Passkey::cancel` drops the poll, which cancels the dialog by the
//! request's cancellation id. Windows takes the client data JSON instead of the challenge: it is
//! written here as a browser writes it for `https://<rp_id>`, and handed back in the result.

use std::{
    ffi::c_void,
    sync::Arc,
    time::{Duration, Instant},
};

use azul_layout::request::PollFn;
use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::{
    core::{BOOL, GUID, PCWSTR},
    Win32::{
        Foundation::HWND,
        Networking::WindowsWebServices as wa,
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
    },
};

use super::{
    answer::{windows_status, RawAssertion, RawRegistration},
    pending::{self, fill, Kind, Outcome, Slot, Started},
    windows_logic::{
        assertion_has_hmac_secret, attachment_of_transport, attestation_has_extensions, attestation_has_prf_enabled,
        attestation_has_transport, capabilities_of, client_data_json, create_prf, get_assertion_options_version,
        make_credential_options_version, prf_salt, CreatePrf, API_PRF,
    },
};
use crate::unified::passkey::{
    parse_byte_list, parse_prf_by_credential, PasskeyAttachment, PasskeyCapabilities, PasskeyCreateOptions,
    PasskeyGetOptions, PasskeyResidentKey, PasskeyStatus, PasskeyUserVerification, COSE_EDDSA, COSE_ES256,
};

/// How long the poll waits past the timeout webauthn.dll was given before it cancels the dialog
/// itself (the dll ends a request at its timeout).
const GRACE: Duration = Duration::from_secs(10);
/// The most extensions read out of an answer.
const MAX_EXTENSIONS: usize = 64;

type GetApiVersionNumber = unsafe extern "system" fn() -> u32;
type IsUserVerifyingPlatformAuthenticatorAvailable = unsafe extern "system" fn(*mut BOOL) -> i32;
type MakeCredential = unsafe extern "system" fn(
    HWND,
    *const wa::WEBAUTHN_RP_ENTITY_INFORMATION,
    *const wa::WEBAUTHN_USER_ENTITY_INFORMATION,
    *const wa::WEBAUTHN_COSE_CREDENTIAL_PARAMETERS,
    *const wa::WEBAUTHN_CLIENT_DATA,
    *const wa::WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    *mut *mut wa::WEBAUTHN_CREDENTIAL_ATTESTATION,
) -> i32;
type GetAssertion = unsafe extern "system" fn(
    HWND,
    PCWSTR,
    *const wa::WEBAUTHN_CLIENT_DATA,
    *const wa::WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
    *mut *mut wa::WEBAUTHN_ASSERTION,
) -> i32;
type FreeCredentialAttestation = unsafe extern "system" fn(*const wa::WEBAUTHN_CREDENTIAL_ATTESTATION);
type FreeAssertion = unsafe extern "system" fn(*const wa::WEBAUTHN_ASSERTION);
type GetCancellationId = unsafe extern "system" fn(*mut GUID) -> i32;
type CancelCurrentOperation = unsafe extern "system" fn(*const GUID) -> i32;
type GetErrorName = unsafe extern "system" fn(i32) -> PCWSTR;

/// webauthn.dll, opened for one call or one request (Windows counts the opens).
struct Api {
    version: u32,
    is_uvpa_available: IsUserVerifyingPlatformAuthenticatorAvailable,
    make_credential: MakeCredential,
    get_assertion: GetAssertion,
    free_attestation: FreeCredentialAttestation,
    free_assertion: FreeAssertion,
    get_cancellation_id: GetCancellationId,
    cancel_current_operation: CancelCurrentOperation,
    get_error_name: GetErrorName,
    /// The functions above point into it: it is dropped last.
    _lib: Library,
}

/// `name` of `lib` as a `T`.
///
/// # Safety
///
/// `T` must be the type of the symbol.
unsafe fn symbol<T: Copy>(lib: &Library, name: &str) -> Result<T, String> {
    // SAFETY: the caller names the symbol's type.
    unsafe { lib.get::<T>(name.as_bytes()) }
        .map(|found| *found)
        .map_err(|e| format!("webauthn.dll has no {name}: {e}"))
}

impl Api {
    fn load() -> Result<Arc<Self>, String> {
        // SAFETY: webauthn.dll from System32 only (never from the app's folder); opening it runs
        // no code of ours.
        let lib = unsafe { Library::load_with_flags("webauthn.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|e| format!("webauthn.dll could not be loaded: {e}"))?;
        // SAFETY: the types are the signatures of webauthn.h.
        unsafe {
            let version: GetApiVersionNumber = symbol(&lib, "WebAuthNGetApiVersionNumber")?;
            Ok(Arc::new(Self {
                version: version(),
                is_uvpa_available: symbol(&lib, "WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable")?,
                make_credential: symbol(&lib, "WebAuthNAuthenticatorMakeCredential")?,
                get_assertion: symbol(&lib, "WebAuthNAuthenticatorGetAssertion")?,
                free_attestation: symbol(&lib, "WebAuthNFreeCredentialAttestation")?,
                free_assertion: symbol(&lib, "WebAuthNFreeAssertion")?,
                get_cancellation_id: symbol(&lib, "WebAuthNGetCancellationId")?,
                cancel_current_operation: symbol(&lib, "WebAuthNCancelCurrentOperation")?,
                get_error_name: symbol(&lib, "WebAuthNGetErrorName")?,
                _lib: lib,
            }))
        }
    }

    /// How a call that answered `hresult` ended.
    fn ended(&self, hresult: i32) -> Outcome {
        // SAFETY: the name is a NUL-terminated wide string webauthn.dll owns.
        let name = unsafe { wide_to_string((self.get_error_name)(hresult)) };
        Outcome::Ended(windows_status(&name, hresult), format!("webauthn.dll: {name} ({hresult:#010x})"))
    }
}

/// A NUL-terminated wide string (at most 256 units read).
///
/// # Safety
///
/// `text` is null or points to a NUL-terminated wide string.
unsafe fn wide_to_string(text: PCWSTR) -> String {
    if text.0.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: read up to the NUL, which the caller promises.
    while len < 256 && unsafe { *text.0.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` units were read above.
    String::from_utf16_lossy(unsafe { core::slice::from_raw_parts(text.0, len) })
}

/// `text` as a NUL-terminated wide string.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// A length for a webauthn.dll field; the options are checked far below `u32::MAX`.
fn len32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(0)
}

/// The bytes at `data` (empty for null).
///
/// # Safety
///
/// `data` is null or points to `len` bytes.
unsafe fn bytes_of(data: *const u8, len: u32) -> Vec<u8> {
    if data.is_null() || len == 0 {
        return Vec::new();
    }
    // SAFETY: the caller promises `len` bytes.
    unsafe { core::slice::from_raw_parts(data, len as usize) }.to_vec()
}

/// A running request: what cancels it. The poll owns it; when the request queue drops the poll
/// before an answer came (`Passkey::cancel`), the dialog is cancelled.
struct Running {
    api: Arc<Api>,
    cancellation: Option<GUID>,
    /// The dialog is gone (answered, or cancelled here): nothing to cancel on drop.
    ended: bool,
}

impl Running {
    fn close(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        if let Some(id) = &self.cancellation {
            // SAFETY: a GUID webauthn.dll handed out; cancelling an ended request is an error it
            // answers, nothing more.
            let _ = unsafe { (self.api.cancel_current_operation)(id) };
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.close();
    }
}

/// What the platform offers: passkeys where Windows Hello is set up, PRF from API version 4.
pub(super) fn capabilities() -> PasskeyCapabilities {
    let Ok(api) = Api::load() else {
        return PasskeyCapabilities::none();
    };
    let mut available = BOOL::from(false);
    // SAFETY: an out BOOL.
    let hresult = unsafe { (api.is_uvpa_available)(&mut available) };
    capabilities_of(api.version, hresult >= 0 && available.as_bool())
}

/// The app's window when the person asked: the dialog's owner.
fn foreground_window() -> usize {
    crate::desktop::shell2::windows::dlopen::Win32Libraries::shared()
        // SAFETY: GetForegroundWindow takes nothing.
        .map_or(0, |win32| unsafe { (win32.user32.GetForegroundWindow)() } as usize)
}

/// Runs `call` on a thread of its own; the poll owns the request until an answer, the timeout or
/// a cancel.
fn start<F>(kind: Kind, timeout_ms: u32, call: F) -> Result<Started, (PasskeyStatus, String)>
where
    F: FnOnce(&Api, HWND, Option<GUID>) -> Outcome + Send + 'static,
{
    let api = Api::load().map_err(|why| (PasskeyStatus::NotAvailable, why))?;
    let mut id = GUID::zeroed();
    // SAFETY: an out GUID.
    let cancellation = (unsafe { (api.get_cancellation_id)(&mut id) } >= 0).then_some(id);
    let window = foreground_window();
    let slot: Slot = Arc::default();
    let (worker_slot, worker_api) = (Arc::clone(&slot), Arc::clone(&api));
    std::thread::Builder::new()
        .name(String::from("azul-passkey"))
        .spawn(move || {
            // webauthn.dll is called from a single-threaded apartment, as browsers do
            // SAFETY: initialised and uninitialised on this thread.
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let outcome = call(&*worker_api, HWND(window as *mut c_void), cancellation);
            if com.is_ok() {
                // SAFETY: pairs the CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            fill(&worker_slot, outcome);
        })
        .map_err(|e| (PasskeyStatus::Unknown, format!("the passkey thread could not start: {e}")))?;
    let mut running = Running { api, cancellation, ended: false };
    let deadline = Instant::now() + pending::wait_of(timeout_ms) + GRACE;
    let poll: PollFn = Box::new(move || {
        let outcome = match pending::take(&slot) {
            Some(outcome) => {
                // webauthn.dll answered: the dialog is gone
                running.ended = true;
                outcome
            }
            None if Instant::now() < deadline => return None,
            None => {
                running.close();
                Outcome::timed_out()
            }
        };
        Some(pending::result_of(kind, outcome))
    });
    Ok(Started { poll, on_cancel: pending::on_cancel(kind) })
}

/// The timeout webauthn.dll is given.
fn dll_timeout(timeout_ms: u32) -> u32 {
    u32::try_from(pending::wait_of(timeout_ms).as_millis()).unwrap_or(u32::MAX)
}

const fn user_verification(preference: PasskeyUserVerification) -> u32 {
    match preference {
        PasskeyUserVerification::Required => wa::WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
        PasskeyUserVerification::Preferred => wa::WEBAUTHN_USER_VERIFICATION_REQUIREMENT_PREFERRED,
        PasskeyUserVerification::Discouraged => wa::WEBAUTHN_USER_VERIFICATION_REQUIREMENT_DISCOURAGED,
    }
}

const fn attachment(attachment: PasskeyAttachment) -> u32 {
    match attachment {
        PasskeyAttachment::Any => wa::WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY,
        PasskeyAttachment::Platform => wa::WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM,
        PasskeyAttachment::CrossPlatform => wa::WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
    }
}

/// The credential ids of a byte list (the options were checked: a malformed one is empty).
fn ids(list: &[u8]) -> Vec<Vec<u8>> {
    parse_byte_list(list).unwrap_or_default().into_iter().map(<[u8]>::to_vec).collect()
}

/// `WEBAUTHN_CREDENTIAL`s of `ids`, pointing into them.
fn credentials(ids: &[Vec<u8>]) -> Vec<wa::WEBAUTHN_CREDENTIAL> {
    ids.iter()
        .map(|id| wa::WEBAUTHN_CREDENTIAL {
            dwVersion: wa::WEBAUTHN_CREDENTIAL_CURRENT_VERSION,
            cbId: len32(id.len()),
            pbId: id.as_ptr().cast_mut(),
            pwszCredentialType: wa::WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
        })
        .collect()
}

/// A `WEBAUTHN_CREDENTIALS` over `list` (null when empty).
fn credential_list(list: &mut [wa::WEBAUTHN_CREDENTIAL]) -> wa::WEBAUTHN_CREDENTIALS {
    wa::WEBAUTHN_CREDENTIALS {
        cCredentials: len32(list.len()),
        pCredentials: if list.is_empty() { core::ptr::null_mut() } else { list.as_mut_ptr() },
    }
}

/// A `create`, owned by its thread.
struct CreateCall {
    rp_id: Vec<u16>,
    rp_name: Vec<u16>,
    user_id: Vec<u8>,
    user_name: Vec<u16>,
    user_display_name: Vec<u16>,
    client_data: Vec<u8>,
    excluded: Vec<Vec<u8>>,
    attachment: u32,
    resident_key: PasskeyResidentKey,
    user_verification: u32,
    timeout_ms: u32,
}

/// `Passkey::create` on Windows.
pub(super) fn create(options: &PasskeyCreateOptions) -> Result<Started, (PasskeyStatus, String)> {
    let rp_id = options.rp_id.as_str();
    let rp_name = if options.rp_name.as_str().is_empty() { rp_id } else { options.rp_name.as_str() };
    let user_name = options.user_name.as_str();
    let display = options.user_display_name.as_str();
    let call = CreateCall {
        rp_id: wide(rp_id),
        rp_name: wide(rp_name),
        user_id: options.user_id.as_slice().to_vec(),
        user_name: wide(user_name),
        user_display_name: wide(if display.is_empty() { user_name } else { display }),
        client_data: client_data_json(Kind::Create, options.challenge.as_slice(), rp_id),
        excluded: ids(options.exclude_credentials.as_slice()),
        attachment: attachment(options.attachment),
        resident_key: options.resident_key,
        user_verification: user_verification(options.user_verification),
        timeout_ms: dll_timeout(options.timeout_ms),
    };
    start(Kind::Create, options.timeout_ms, move |api, window, cancellation| {
        // SAFETY: every pointer handed over points into `call`, which outlives the call.
        unsafe { make_credential(api, window, call, cancellation) }
    })
}

/// # Safety
///
/// `api` is webauthn.dll; it is called on the request's own thread.
unsafe fn make_credential(api: &Api, window: HWND, call: CreateCall, cancellation: Option<GUID>) -> Outcome {
    let rp = wa::WEBAUTHN_RP_ENTITY_INFORMATION {
        dwVersion: wa::WEBAUTHN_RP_ENTITY_INFORMATION_CURRENT_VERSION,
        pwszId: PCWSTR(call.rp_id.as_ptr()),
        pwszName: PCWSTR(call.rp_name.as_ptr()),
        pwszIcon: PCWSTR::null(),
    };
    let user = wa::WEBAUTHN_USER_ENTITY_INFORMATION {
        dwVersion: wa::WEBAUTHN_USER_ENTITY_INFORMATION_CURRENT_VERSION,
        cbId: len32(call.user_id.len()),
        pbId: call.user_id.as_ptr().cast_mut(),
        pwszName: PCWSTR(call.user_name.as_ptr()),
        pwszIcon: PCWSTR::null(),
        pwszDisplayName: PCWSTR(call.user_display_name.as_ptr()),
    };
    // the keys `answer` reads: ES256 (Windows Hello's) and EdDSA
    let mut algorithms = [COSE_ES256, COSE_EDDSA].map(|alg| wa::WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
        dwVersion: wa::WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION,
        pwszCredentialType: wa::WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
        lAlg: i32::try_from(alg).unwrap_or(wa::WEBAUTHN_COSE_ALGORITHM_ECDSA_P256_WITH_SHA256),
    });
    let parameters = wa::WEBAUTHN_COSE_CREDENTIAL_PARAMETERS {
        cCredentialParameters: len32(algorithms.len()),
        pCredentialParameters: algorithms.as_mut_ptr(),
    };
    let client_data = wa::WEBAUTHN_CLIENT_DATA {
        dwVersion: wa::WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
        cbClientDataJSON: len32(call.client_data.len()),
        pbClientDataJSON: call.client_data.as_ptr().cast_mut(),
        pwszHashAlgId: wa::WEBAUTHN_HASH_ALGORITHM_SHA_256,
    };
    let mut excluded = credentials(&call.excluded);
    let prf = create_prf(api.version);
    let mut hmac_secret = BOOL::from(true);
    let mut extension = wa::WEBAUTHN_EXTENSION {
        pwszExtensionIdentifier: wa::WEBAUTHN_EXTENSIONS_IDENTIFIER_HMAC_SECRET,
        cbExtension: len32(core::mem::size_of::<BOOL>()),
        pvExtension: (&raw mut hmac_secret).cast(),
    };
    let extensions = if prf == CreatePrf::HmacSecretExtension {
        wa::WEBAUTHN_EXTENSIONS { cExtensions: 1, pExtensions: &raw mut extension }
    } else {
        wa::WEBAUTHN_EXTENSIONS::default()
    };
    let mut cancel_id = cancellation.unwrap_or_else(GUID::zeroed);
    let options = wa::WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
        dwVersion: make_credential_options_version(api.version),
        dwTimeoutMilliseconds: call.timeout_ms,
        CredentialList: credential_list(&mut excluded),
        Extensions: extensions,
        dwAuthenticatorAttachment: call.attachment,
        bRequireResidentKey: BOOL::from(call.resident_key == PasskeyResidentKey::Required),
        dwUserVerificationRequirement: call.user_verification,
        dwAttestationConveyancePreference: wa::WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
        pCancellationId: if cancellation.is_some() { &raw mut cancel_id } else { core::ptr::null_mut() },
        bPreferResidentKey: BOOL::from(call.resident_key == PasskeyResidentKey::Preferred),
        bEnablePrf: BOOL::from(prf == CreatePrf::EnablePrf),
        ..Default::default()
    };
    let mut attestation: *mut wa::WEBAUTHN_CREDENTIAL_ATTESTATION = core::ptr::null_mut();
    // SAFETY: every structure points into `call` or into this frame, alive until it returns.
    let hresult = unsafe {
        (api.make_credential)(window, &rp, &user, &parameters, &client_data, &options, &mut attestation)
    };
    if hresult < 0 || attestation.is_null() {
        return api.ended(hresult);
    }
    // SAFETY: webauthn.dll answered with an attestation, freed right after it is read.
    let outcome = unsafe { read_attestation(&*attestation, call.client_data, prf) };
    // SAFETY: the attestation webauthn.dll allocated, read above.
    unsafe { (api.free_attestation)(attestation) };
    outcome
}

/// The registration an attestation gives; only the fields its version has are read.
///
/// # Safety
///
/// `attestation` is one webauthn.dll answered with.
unsafe fn read_attestation(
    attestation: &wa::WEBAUTHN_CREDENTIAL_ATTESTATION,
    client_data: Vec<u8>,
    prf: CreatePrf,
) -> Outcome {
    let version = attestation.dwVersion;
    let attachment = if attestation_has_transport(version) {
        attachment_of_transport(attestation.dwUsedTransport)
    } else {
        PasskeyAttachment::Any
    };
    let prf_enabled = match prf {
        CreatePrf::EnablePrf => attestation_has_prf_enabled(version) && attestation.bPrfEnabled.as_bool(),
        CreatePrf::HmacSecretExtension => {
            // SAFETY: the extensions of the attestation, where its version has them.
            attestation_has_extensions(version) && unsafe { hmac_secret_made(&attestation.Extensions) }
        }
        CreatePrf::No => false,
    };
    // SAFETY: webauthn.dll's lengths of its own buffers.
    let (credential_id, attestation_object) = unsafe {
        (
            bytes_of(attestation.pbCredentialId, attestation.cbCredentialId),
            bytes_of(attestation.pbAttestationObject, attestation.cbAttestationObject),
        )
    };
    Outcome::Registration(RawRegistration {
        credential_id,
        client_data_json: client_data,
        attestation_object,
        attachment,
        prf_enabled,
        prf_first: None,
        prf_second: None,
    })
}

/// Whether the `hmac-secret` output of a registration says the passkey has it.
///
/// # Safety
///
/// `extensions` is the output list of an attestation.
unsafe fn hmac_secret_made(extensions: &wa::WEBAUTHN_EXTENSIONS) -> bool {
    if extensions.pExtensions.is_null() {
        return false;
    }
    let count = (extensions.cExtensions as usize).min(MAX_EXTENSIONS);
    // SAFETY: `cExtensions` entries (or fewer) at `pExtensions`.
    let list = unsafe { core::slice::from_raw_parts(extensions.pExtensions, count) };
    list.iter().any(|extension| {
        // SAFETY: the identifier is a NUL-terminated wide string; the value a BOOL when it is
        // as long as one.
        unsafe {
            wide_to_string(extension.pwszExtensionIdentifier) == "hmac-secret"
                && !extension.pvExtension.is_null()
                && extension.cbExtension as usize >= core::mem::size_of::<BOOL>()
                && extension.pvExtension.cast::<BOOL>().read_unaligned().as_bool()
        }
    })
}

/// A `get`, owned by its thread.
struct GetCall {
    rp_id: Vec<u16>,
    client_data: Vec<u8>,
    allowed: Vec<Vec<u8>>,
    user_verification: u32,
    timeout_ms: u32,
    /// The salts of `prf_first` and `prf_second`.
    prf: Option<([u8; 32], Option<[u8; 32]>)>,
    /// A credential id and the salt of its own first input.
    prf_by_credential: Vec<(Vec<u8>, [u8; 32])>,
}

/// `Passkey::get` on Windows.
pub(super) fn get(options: &PasskeyGetOptions) -> Result<Started, (PasskeyStatus, String)> {
    let rp_id = options.rp_id.as_str();
    let pairs = parse_prf_by_credential(options.prf_by_credential.as_slice()).unwrap_or_default();
    let call = GetCall {
        rp_id: wide(rp_id),
        client_data: client_data_json(Kind::Get, options.challenge.as_slice(), rp_id),
        allowed: ids(options.allow_credentials.as_slice()),
        user_verification: user_verification(options.user_verification),
        timeout_ms: dll_timeout(options.timeout_ms),
        prf: options.prf_first.as_ref().map(|first| {
            (prf_salt(first.as_slice()), options.prf_second.as_ref().map(|second| prf_salt(second.as_slice())))
        }),
        prf_by_credential: pairs.iter().map(|(id, input)| (id.to_vec(), prf_salt(input))).collect(),
    };
    start(Kind::Get, options.timeout_ms, move |api, window, cancellation| {
        // SAFETY: every pointer handed over points into `call`, which outlives the call.
        unsafe { get_assertion(api, window, call, cancellation) }
    })
}

/// A `WEBAUTHN_HMAC_SECRET_SALT` over `first` and `second`.
fn salt(first: &[u8; 32], second: Option<&[u8; 32]>) -> wa::WEBAUTHN_HMAC_SECRET_SALT {
    wa::WEBAUTHN_HMAC_SECRET_SALT {
        cbFirst: 32,
        pbFirst: first.as_ptr().cast_mut(),
        cbSecond: if second.is_some() { 32 } else { 0 },
        pbSecond: second.map_or(core::ptr::null_mut(), |second| second.as_ptr().cast_mut()),
    }
}

/// # Safety
///
/// `api` is webauthn.dll; it is called on the request's own thread.
unsafe fn get_assertion(api: &Api, window: HWND, call: GetCall, cancellation: Option<GUID>) -> Outcome {
    let client_data = wa::WEBAUTHN_CLIENT_DATA {
        dwVersion: wa::WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
        cbClientDataJSON: len32(call.client_data.len()),
        pbClientDataJSON: call.client_data.as_ptr().cast_mut(),
        pwszHashAlgId: wa::WEBAUTHN_HASH_ALGORITHM_SHA_256,
    };
    let mut allowed = credentials(&call.allowed);
    let mut global = call.prf.as_ref().map(|(first, second)| salt(first, second.as_ref()));
    let mut per_salt: Vec<wa::WEBAUTHN_HMAC_SECRET_SALT> =
        call.prf_by_credential.iter().map(|(_, first)| salt(first, None)).collect();
    let mut per_credential: Vec<wa::WEBAUTHN_CRED_WITH_HMAC_SECRET_SALT> = call
        .prf_by_credential
        .iter()
        .zip(per_salt.iter_mut())
        .map(|((id, _), salt)| wa::WEBAUTHN_CRED_WITH_HMAC_SECRET_SALT {
            cbCredID: len32(id.len()),
            pbCredID: id.as_ptr().cast_mut(),
            pHmacSecretSalt: salt,
        })
        .collect();
    let asked_prf = api.version >= API_PRF && (global.is_some() || !per_credential.is_empty());
    let mut salts = wa::WEBAUTHN_HMAC_SECRET_SALT_VALUES {
        pGlobalHmacSalt: global.as_mut().map_or(core::ptr::null_mut(), core::ptr::from_mut),
        cCredWithHmacSecretSaltList: len32(per_credential.len()),
        pCredWithHmacSecretSaltList: if per_credential.is_empty() {
            core::ptr::null_mut()
        } else {
            per_credential.as_mut_ptr()
        },
    };
    let mut cancel_id = cancellation.unwrap_or_else(GUID::zeroed);
    let options = wa::WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: get_assertion_options_version(api.version),
        dwTimeoutMilliseconds: call.timeout_ms,
        CredentialList: credential_list(&mut allowed),
        dwAuthenticatorAttachment: wa::WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY,
        dwUserVerificationRequirement: call.user_verification,
        // the salts are hashed here already (`prf_salt`): webauthn.dll takes them as they are
        dwFlags: if asked_prf { wa::WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG } else { 0 },
        pCancellationId: if cancellation.is_some() { &raw mut cancel_id } else { core::ptr::null_mut() },
        pHmacSecretSaltValues: if asked_prf { &raw mut salts } else { core::ptr::null_mut() },
        ..Default::default()
    };
    let mut assertion: *mut wa::WEBAUTHN_ASSERTION = core::ptr::null_mut();
    // SAFETY: every structure points into `call` or into this frame, alive until it returns.
    let hresult = unsafe {
        (api.get_assertion)(window, PCWSTR(call.rp_id.as_ptr()), &client_data, &options, &mut assertion)
    };
    if hresult < 0 || assertion.is_null() {
        return api.ended(hresult);
    }
    // SAFETY: webauthn.dll answered with an assertion, freed right after it is read.
    let outcome = unsafe { read_assertion(&*assertion, call.client_data, asked_prf) };
    // SAFETY: the assertion webauthn.dll allocated, read above.
    unsafe { (api.free_assertion)(assertion) };
    outcome
}

/// The assertion webauthn.dll answered with; the PRF outputs only where its version has them.
///
/// # Safety
///
/// `assertion` is one webauthn.dll answered with.
unsafe fn read_assertion(assertion: &wa::WEBAUTHN_ASSERTION, client_data: Vec<u8>, asked_prf: bool) -> Outcome {
    let non_empty = |bytes: Vec<u8>| (!bytes.is_empty()).then_some(bytes);
    let (prf_first, prf_second) =
        if asked_prf && assertion_has_hmac_secret(assertion.dwVersion) && !assertion.pHmacSecret.is_null() {
            // SAFETY: the outputs of the assertion, where its version has them.
            unsafe {
                let outputs = &*assertion.pHmacSecret;
                (
                    non_empty(bytes_of(outputs.pbFirst, outputs.cbFirst)),
                    non_empty(bytes_of(outputs.pbSecond, outputs.cbSecond)),
                )
            }
        } else {
            (None, None)
        };
    // SAFETY: webauthn.dll's lengths of its own buffers.
    unsafe {
        Outcome::Assertion(RawAssertion {
            credential_id: bytes_of(assertion.Credential.pbId, assertion.Credential.cbId),
            user_handle: bytes_of(assertion.pbUserId, assertion.cbUserId),
            client_data_json: client_data,
            authenticator_data: bytes_of(assertion.pbAuthenticatorData, assertion.cbAuthenticatorData),
            signature: bytes_of(assertion.pbSignature, assertion.cbSignature),
            prf_first,
            prf_second,
        })
    }
}
