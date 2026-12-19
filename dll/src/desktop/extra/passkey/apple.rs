//! macOS passkeys through AuthenticationServices: `ASAuthorizationPlatformPublicKeyCredentialProvider`
//! makes the registration and assertion requests, `ASAuthorizationController` shows the system's
//! sheet over the key window and answers its delegate. PRF from macOS 15
//! (`ASAuthorizationPublicKeyCredentialPRF*`), excluded credentials where the request takes them.
//!
//! The framework is opened on the first passkey call, as `auth_session` does. A running request
//! lives in a main-thread registry until its poll ends it (an answer, `Passkey::cancel`, or the
//! timeout). The app must be signed with the relying party's `webcredentials:` associated domain;
//! without it the system answers `ASAuthorizationErrorFailed` ("not associated with domain"),
//! which becomes `Security`.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{c_char, c_void, CStr, CString},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock, PoisonError,
    },
    time::{Duration, Instant},
};

use azul_core::{refany::RefAny, task::RequestId};
use azul_layout::request::PollFn;
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, AnyProtocol, Bool},
    sel, AllocAnyThread, ClassType, DefinedClass,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

use super::answer::{self, apple_status, RawAssertion, RawRegistration};
use crate::unified::passkey::{
    parse_byte_list, parse_prf_by_credential, PasskeyAssertion, PasskeyAttachment, PasskeyCapabilities,
    PasskeyCreateOptions, PasskeyGetOptions, PasskeyRegistration, PasskeyStatus, PasskeyUserVerification,
};

const FRAMEWORK_PATH: &str = "/System/Library/Frameworks/AuthenticationServices.framework/AuthenticationServices";
/// How long a request waits when the options name no timeout (WebAuthn's clients use minutes).
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
/// The longest a request waits, whatever the options say.
const MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// `AuthenticationServices.framework`, loaded once, at the first passkey call of the process.
fn framework() -> Option<&'static libloading::Library> {
    static LIB: OnceLock<Option<libloading::Library>> = OnceLock::new();
    LIB.get_or_init(|| match unsafe { libloading::Library::new(FRAMEWORK_PATH) } {
        Ok(lib) => Some(lib),
        Err(e) => {
            crate::plog_warn!("[passkey] AuthenticationServices.framework could not be loaded: {e}");
            None
        }
    })
    .as_ref()
}

fn class(name: &str) -> Option<&'static AnyClass> {
    let name = CString::new(name).ok()?;
    AnyClass::get(&name)
}

/// One of the framework's `NSString *const` constants, else `fallback` (the same text).
fn constant(name: &str, fallback: &str) -> Retained<NSString> {
    let found = framework().and_then(|lib| unsafe {
        let symbol = lib.get::<*const *mut NSString>(name.as_bytes()).ok()?;
        let ptr = **symbol;
        Retained::retain(ptr)
    });
    found.unwrap_or_else(|| NSString::from_str(fallback))
}

/// An `NSString *` as a Rust string; empty for nil.
unsafe fn ns_string(ns: *mut AnyObject) -> String {
    if ns.is_null() {
        return String::new();
    }
    let utf8: *const c_char = unsafe { msg_send![ns, UTF8String] };
    if utf8.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(utf8) }.to_string_lossy().into_owned()
}

/// A new autoreleased `NSData` with `bytes`.
unsafe fn ns_data(bytes: &[u8]) -> *mut AnyObject {
    let Some(cls) = class("NSData") else {
        return core::ptr::null_mut();
    };
    unsafe { msg_send![cls, dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()] }
}

/// The bytes of an `NSData *`; `None` for nil.
unsafe fn data_bytes(data: *mut AnyObject) -> Option<Vec<u8>> {
    if data.is_null() {
        return None;
    }
    let len: usize = unsafe { msg_send![data, length] };
    if len == 0 {
        return Some(Vec::new());
    }
    let ptr: *const c_void = unsafe { msg_send![data, bytes] };
    if ptr.is_null() {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts(ptr.cast::<u8>(), len) }.to_vec())
}

/// An autoreleased `NSArray` of `objects`.
unsafe fn ns_array(objects: &[*mut AnyObject]) -> *mut AnyObject {
    let Some(cls) = class("NSArray") else {
        return core::ptr::null_mut();
    };
    unsafe { msg_send![cls, arrayWithObjects: objects.as_ptr(), count: objects.len()] }
}

fn responds(object: *mut AnyObject, selector: objc2::runtime::Sel) -> bool {
    if object.is_null() {
        return false;
    }
    let yes: Bool = unsafe { msg_send![object, respondsToSelector: selector] };
    yes.as_bool()
}

/// `ASAuthorizationPlatformPublicKeyCredentialDescriptor`s of the ids in a byte list.
unsafe fn descriptors(list: &[u8]) -> Vec<Retained<AnyObject>> {
    let Some(cls) = class("ASAuthorizationPlatformPublicKeyCredentialDescriptor") else {
        return Vec::new();
    };
    parse_byte_list(list)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| unsafe {
            let alloc: *mut AnyObject = msg_send![cls, alloc];
            let made: *mut AnyObject = msg_send![alloc, initWithCredentialID: ns_data(id)];
            Retained::from_raw(made)
        })
        .collect()
}

/// `ASAuthorizationPublicKeyCredentialPRFAssertionInputValues` of one or two salts.
unsafe fn prf_values(first: &[u8], second: Option<&[u8]>) -> Option<Retained<AnyObject>> {
    let cls = class("ASAuthorizationPublicKeyCredentialPRFAssertionInputValues")?;
    unsafe {
        let second = second.map_or(core::ptr::null_mut(), |s| ns_data(s));
        let alloc: *mut AnyObject = msg_send![cls, alloc];
        let made: *mut AnyObject = msg_send![alloc, initWithSaltInput1: ns_data(first), saltInput2: second];
        Retained::from_raw(made)
    }
}

fn user_verification(preference: PasskeyUserVerification) -> Retained<NSString> {
    match preference {
        PasskeyUserVerification::Required => {
            constant("ASAuthorizationPublicKeyCredentialUserVerificationPreferenceRequired", "required")
        }
        PasskeyUserVerification::Preferred => {
            constant("ASAuthorizationPublicKeyCredentialUserVerificationPreferencePreferred", "preferred")
        }
        PasskeyUserVerification::Discouraged => {
            constant("ASAuthorizationPublicKeyCredentialUserVerificationPreferenceDiscouraged", "discouraged")
        }
    }
}

/// What the delegate hands the poll.
enum Outcome {
    Registration(RawRegistration),
    Assertion(RawAssertion),
    Ended(PasskeyStatus, String),
}

type Slot = Arc<Mutex<Option<Outcome>>>;

fn fill(slot: &Slot, outcome: Outcome) -> bool {
    let filled = {
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(outcome);
            true
        } else {
            false
        }
    };
    crate::desktop::loop_waker::wake();
    filled
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Create,
    Get,
}

/// Ivars of [`Delegate`].
struct DelegateIvars {
    window: Option<Retained<AnyObject>>,
    slot: Slot,
    kind: Kind,
}

define_class!(
    // No `thread_kind`: created like the other runtime delegates (`AllocAnyThread`); the
    // controller calls it on the main thread.
    #[unsafe(super(NSObject))]
    #[name = "AzulPasskeyDelegate"]
    #[ivars = DelegateIvars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    impl Delegate {
        /// `-[ASAuthorizationControllerPresentationContextProviding presentationAnchorForAuthorizationController:]`.
        #[unsafe(method(presentationAnchorForAuthorizationController:))]
        fn presentation_anchor(&self, _controller: *mut AnyObject) -> *mut AnyObject {
            self.ivars().window.as_ref().map_or(core::ptr::null_mut(), |w| Retained::as_ptr(w).cast_mut())
        }

        /// `-[ASAuthorizationControllerDelegate authorizationController:didCompleteWithAuthorization:]`.
        #[unsafe(method(authorizationController:didCompleteWithAuthorization:))]
        fn did_complete(&self, _controller: *mut AnyObject, authorization: *mut AnyObject) {
            let outcome = unsafe { read_authorization(authorization, self.ivars().kind) };
            fill(&self.ivars().slot, outcome);
        }

        /// `-[ASAuthorizationControllerDelegate authorizationController:didCompleteWithError:]`.
        #[unsafe(method(authorizationController:didCompleteWithError:))]
        fn did_fail(&self, _controller: *mut AnyObject, error: *mut AnyObject) {
            let (code, description) = if error.is_null() {
                (answer::apple_code::UNKNOWN, String::from("the request ended without an answer"))
            } else {
                unsafe {
                    let code: isize = msg_send![error, code];
                    let text: *mut AnyObject = msg_send![error, localizedDescription];
                    (code, ns_string(text))
                }
            };
            fill(&self.ivars().slot, Outcome::Ended(apple_status(code, &description), description));
        }
    }
);

impl Delegate {
    fn create(window: Option<Retained<AnyObject>>, slot: Slot, kind: Kind) -> Retained<Self> {
        let this = Self::alloc().set_ivars(DelegateIvars { window, slot, kind });
        unsafe { msg_send![super(this), init] }
    }

    /// Attaches the controller's two protocols to the class once (registered by name when no
    /// loaded image has their metadata); `false` when neither works.
    fn attach_protocols() -> bool {
        static ATTACHED: OnceLock<bool> = OnceLock::new();
        *ATTACHED.get_or_init(|| unsafe {
            let mut all = true;
            for name in [c"ASAuthorizationControllerDelegate", c"ASAuthorizationControllerPresentationContextProviding"] {
                let protocol = AnyProtocol::get(name).or_else(|| {
                    let mut builder = objc2::runtime::ProtocolBuilder::new(name)?;
                    if let Some(root) = AnyProtocol::get(c"NSObject") {
                        builder.add_protocol(root);
                    }
                    Some(builder.register())
                });
                match protocol {
                    Some(protocol) => {
                        let cls = Self::class();
                        objc2::ffi::class_addProtocol(cls as *const AnyClass as *mut AnyClass, protocol);
                    }
                    None => all = false,
                }
            }
            all
        })
    }
}

/// The credential of a finished authorization as an outcome.
unsafe fn read_authorization(authorization: *mut AnyObject, kind: Kind) -> Outcome {
    if authorization.is_null() {
        return Outcome::Ended(PasskeyStatus::Unknown, String::from("the authorization had no credential"));
    }
    let credential: *mut AnyObject = unsafe { msg_send![authorization, credential] };
    if credential.is_null() {
        return Outcome::Ended(PasskeyStatus::Unknown, String::from("the authorization had no credential"));
    }
    let field = |name: objc2::runtime::Sel| -> Option<Vec<u8>> {
        if !responds(credential, name) {
            return None;
        }
        unsafe {
            let data: *mut AnyObject = msg_send![credential, performSelector: name];
            data_bytes(data)
        }
    };
    let prf: *mut AnyObject =
        if responds(credential, sel!(prf)) { unsafe { msg_send![credential, prf] } } else { core::ptr::null_mut() };
    let prf_field = |name: objc2::runtime::Sel| -> Option<Vec<u8>> {
        if !responds(prf, name) {
            return None;
        }
        unsafe {
            let data: *mut AnyObject = msg_send![prf, performSelector: name];
            data_bytes(data)
        }
    };
    match kind {
        Kind::Create => {
            let attachment = if responds(credential, sel!(attachment)) {
                let value: isize = unsafe { msg_send![credential, attachment] };
                if value == 0 { PasskeyAttachment::Platform } else { PasskeyAttachment::CrossPlatform }
            } else {
                PasskeyAttachment::Any
            };
            let prf_enabled = responds(prf, sel!(isSupported)) && {
                let yes: Bool = unsafe { msg_send![prf, isSupported] };
                yes.as_bool()
            };
            Outcome::Registration(RawRegistration {
                credential_id: field(sel!(credentialID)).unwrap_or_default(),
                client_data_json: field(sel!(rawClientDataJSON)).unwrap_or_default(),
                attestation_object: field(sel!(rawAttestationObject)).unwrap_or_default(),
                attachment,
                prf_enabled,
                prf_first: prf_field(sel!(first)),
                prf_second: prf_field(sel!(second)),
            })
        }
        Kind::Get => Outcome::Assertion(RawAssertion {
            credential_id: field(sel!(credentialID)).unwrap_or_default(),
            user_handle: field(sel!(userID)).unwrap_or_default(),
            client_data_json: field(sel!(rawClientDataJSON)).unwrap_or_default(),
            authenticator_data: field(sel!(rawAuthenticatorData)).unwrap_or_default(),
            signature: field(sel!(signature)).unwrap_or_default(),
            prf_first: prf_field(sel!(first)),
            prf_second: prf_field(sel!(second)),
        }),
    }
}

/// The app's key window, the sheet's anchor (`Passkey` calls carry no window).
fn key_window() -> Option<Retained<AnyObject>> {
    let app_class = class("NSApplication")?;
    unsafe {
        let app: *mut AnyObject = msg_send![app_class, sharedApplication];
        if app.is_null() {
            return None;
        }
        let window: *mut AnyObject = msg_send![app, keyWindow];
        Retained::retain(window)
    }
}

/// A running request and what has to live as long as it (the controller holds its delegate
/// weakly).
struct Running {
    controller: Retained<AnyObject>,
    _delegate: Retained<Delegate>,
    slot: Slot,
    request: Option<RequestId>,
}

std::thread_local! {
    /// The requests of the main thread, by key, until their poll ends them.
    static RUNNING: RefCell<BTreeMap<u64, Running>> = const { RefCell::new(BTreeMap::new()) };
}

static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// A request the controller is showing: the poll for the queue and the key to bind its id to.
pub(super) struct Started {
    pub poll: PollFn,
    pub key: u64,
}

/// What the platform offers: passkeys where the provider class exists (macOS 12), PRF where its
/// classes exist (macOS 15), the nearby phone where the controller can cancel (macOS 13).
pub(super) fn capabilities() -> PasskeyCapabilities {
    if framework().is_none() || class("ASAuthorizationPlatformPublicKeyCredentialProvider").is_none() {
        return PasskeyCapabilities::none();
    }
    let hybrid = class("ASAuthorizationController").is_some_and(|cls| {
        let yes: Bool = unsafe { msg_send![cls, instancesRespondToSelector: sel!(cancel)] };
        yes.as_bool()
    });
    PasskeyCapabilities {
        platform_authenticator: true,
        // the login password or Touch ID verifies the person on every Mac
        user_verifying_platform_authenticator: true,
        prf: class("ASAuthorizationPublicKeyCredentialPRFAssertionInput").is_some(),
        conditional_get: false,
        hybrid_transport: hybrid,
    }
}

/// The provider of `rp_id`, or why there is none.
unsafe fn provider(rp_id: &str) -> Result<Retained<AnyObject>, (PasskeyStatus, String)> {
    let unavailable = |why: &str| (PasskeyStatus::NotAvailable, why.to_string());
    if framework().is_none() {
        return Err(unavailable("AuthenticationServices.framework could not be loaded"));
    }
    let Some(cls) = class("ASAuthorizationPlatformPublicKeyCredentialProvider") else {
        return Err(unavailable("this system has no platform passkeys (they need macOS 12)"));
    };
    if !Delegate::attach_protocols() {
        return Err(unavailable("the runtime has no protocol for the authorization controller"));
    }
    let rp = NSString::from_str(rp_id);
    unsafe {
        let alloc: *mut AnyObject = msg_send![cls, alloc];
        let made: *mut AnyObject = msg_send![alloc, initWithRelyingPartyIdentifier: &*rp];
        Retained::from_raw(made).ok_or_else(|| unavailable("the passkey provider could not be made"))
    }
}

/// Shows the controller for `request` and registers it; the poll ends it.
unsafe fn perform(request: *mut AnyObject, kind: Kind, timeout_ms: u32) -> Result<Started, (PasskeyStatus, String)> {
    let Some(controller_cls) = class("ASAuthorizationController") else {
        return Err((PasskeyStatus::NotAvailable, String::from("this system has no ASAuthorizationController")));
    };
    let slot: Slot = Arc::default();
    let delegate = Delegate::create(key_window(), Arc::clone(&slot), kind);
    let controller = unsafe {
        let requests = ns_array(&[request]);
        let alloc: *mut AnyObject = msg_send![controller_cls, alloc];
        let made: *mut AnyObject = msg_send![alloc, initWithAuthorizationRequests: requests];
        let Some(controller) = Retained::from_raw(made) else {
            return Err((PasskeyStatus::Unknown, String::from("the authorization controller could not be made")));
        };
        let _: () = msg_send![&*controller, setDelegate: &*delegate];
        let _: () = msg_send![&*controller, setPresentationContextProvider: &*delegate];
        let _: () = msg_send![&*controller, performRequests];
        controller
    };
    let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
    RUNNING.with(|running| {
        running.borrow_mut().insert(key, Running { controller, _delegate: delegate, slot: Arc::clone(&slot), request: None });
    });
    let wait = if timeout_ms == 0 { DEFAULT_TIMEOUT } else { Duration::from_millis(u64::from(timeout_ms)).min(MAX_TIMEOUT) };
    let deadline = Instant::now() + wait;
    let poll: PollFn = Box::new(move || {
        let taken = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        let outcome = match taken {
            Some(outcome) => {
                end(key, false);
                outcome
            }
            None if Instant::now() < deadline => return None,
            None => {
                end(key, true);
                Outcome::Ended(PasskeyStatus::NotAllowed, String::from("the passkey request timed out"))
            }
        };
        Some(match (kind, outcome) {
            (_, Outcome::Registration(raw)) => RefAny::new(answer::registration(raw)),
            (_, Outcome::Assertion(raw)) => RefAny::new(answer::assertion(raw)),
            (Kind::Create, Outcome::Ended(status, why)) => RefAny::new(PasskeyRegistration::ended(status, &why)),
            (Kind::Get, Outcome::Ended(status, why)) => RefAny::new(PasskeyAssertion::ended(status, &why)),
        })
    });
    Ok(Started { poll, key })
}

/// A request's end: out of the registry, its controller cancelled when it still shows.
fn end(key: u64, cancel: bool) {
    let running = RUNNING.with(|running| running.borrow_mut().remove(&key));
    if let (Some(running), true) = (running, cancel) {
        cancel_controller(&running.controller);
    }
}

fn cancel_controller(controller: &Retained<AnyObject>) {
    let ptr = Retained::as_ptr(controller).cast_mut();
    if responds(ptr, sel!(cancel)) {
        let _: () = unsafe { msg_send![ptr, cancel] };
    }
}

/// Names the queue's id of the request started under `key`, for `cancel`.
pub(super) fn bind(key: u64, request: RequestId) {
    RUNNING.with(|running| {
        if let Some(entry) = running.borrow_mut().get_mut(&key) {
            entry.request = Some(request);
        }
    });
}

/// `Passkey::cancel`: the request resumes with `Abort` on the next pump.
pub(super) fn cancel(request: RequestId) -> bool {
    let found = RUNNING.with(|running| {
        running
            .borrow()
            .values()
            .find(|entry| entry.request == Some(request))
            .map(|entry| (Arc::clone(&entry.slot), entry.controller.clone()))
    });
    let Some((slot, controller)) = found else {
        return false;
    };
    let aborted = fill(&slot, Outcome::Ended(PasskeyStatus::Abort, String::from("cancelled by the app")));
    cancel_controller(&controller);
    aborted
}

/// `Passkey::create` on macOS.
pub(super) fn create(options: &PasskeyCreateOptions) -> Result<Started, (PasskeyStatus, String)> {
    unsafe {
        let provider = provider(options.rp_id.as_str())?;
        let name = NSString::from_str(options.user_name.as_str());
        let made: *mut AnyObject = msg_send![
            &*provider,
            createCredentialRegistrationRequestWithChallenge: ns_data(options.challenge.as_slice()),
            name: &*name,
            userID: ns_data(options.user_id.as_slice())
        ];
        let Some(request) = Retained::retain(made) else {
            return Err((PasskeyStatus::Unknown, String::from("the registration request could not be made")));
        };
        let ptr = Retained::as_ptr(&request).cast_mut();
        if !options.user_display_name.as_str().is_empty() && responds(ptr, sel!(setDisplayName:)) {
            let display = NSString::from_str(options.user_display_name.as_str());
            let _: () = msg_send![ptr, setDisplayName: &*display];
        }
        let preference = user_verification(options.user_verification);
        let _: () = msg_send![ptr, setUserVerificationPreference: &*preference];
        if responds(ptr, sel!(setAttestationPreference:)) {
            let none = constant("ASAuthorizationPublicKeyCredentialAttestationKindNone", "none");
            let _: () = msg_send![ptr, setAttestationPreference: &*none];
        }
        let excluded = descriptors(options.exclude_credentials.as_slice());
        if !excluded.is_empty() && responds(ptr, sel!(setExcludedCredentials:)) {
            let list: Vec<*mut AnyObject> = excluded.iter().map(|d| Retained::as_ptr(d).cast_mut()).collect();
            let _: () = msg_send![ptr, setExcludedCredentials: ns_array(&list)];
        }
        if responds(ptr, sel!(setPrf:)) {
            if let Some(cls) = class("ASAuthorizationPublicKeyCredentialPRFRegistrationInput") {
                // with inputs: evaluate them at once; without: only ask whether the passkey has PRF
                let input: Option<Retained<AnyObject>> = match options.prf_first.as_ref() {
                    Some(first) => {
                        let second = options.prf_second.as_ref().map(|s| s.as_slice());
                        prf_values(first.as_slice(), second).and_then(|values| {
                            let alloc: *mut AnyObject = msg_send![cls, alloc];
                            let made: *mut AnyObject = msg_send![alloc, initWithInputValues: &*values];
                            Retained::from_raw(made)
                        })
                    }
                    None => {
                        let made: *mut AnyObject = msg_send![cls, checkForSupport];
                        Retained::retain(made)
                    }
                };
                if let Some(input) = input {
                    let _: () = msg_send![ptr, setPrf: &*input];
                }
            }
        }
        perform(ptr, Kind::Create, options.timeout_ms)
    }
}

/// `Passkey::get` on macOS.
pub(super) fn get(options: &PasskeyGetOptions) -> Result<Started, (PasskeyStatus, String)> {
    unsafe {
        let provider = provider(options.rp_id.as_str())?;
        let made: *mut AnyObject =
            msg_send![&*provider, createCredentialAssertionRequestWithChallenge: ns_data(options.challenge.as_slice())];
        let Some(request) = Retained::retain(made) else {
            return Err((PasskeyStatus::Unknown, String::from("the assertion request could not be made")));
        };
        let ptr = Retained::as_ptr(&request).cast_mut();
        let allowed = descriptors(options.allow_credentials.as_slice());
        if !allowed.is_empty() {
            let list: Vec<*mut AnyObject> = allowed.iter().map(|d| Retained::as_ptr(d).cast_mut()).collect();
            let _: () = msg_send![ptr, setAllowedCredentials: ns_array(&list)];
        }
        let preference = user_verification(options.user_verification);
        let _: () = msg_send![ptr, setUserVerificationPreference: &*preference];
        let pairs = parse_prf_by_credential(options.prf_by_credential.as_slice()).unwrap_or_default();
        let wants_prf = options.prf_first.is_some() || !pairs.is_empty();
        if wants_prf && responds(ptr, sel!(setPrf:)) {
            if let Some(cls) = class("ASAuthorizationPublicKeyCredentialPRFAssertionInput") {
                let values = options.prf_first.as_ref().and_then(|first| {
                    prf_values(first.as_slice(), options.prf_second.as_ref().map(|s| s.as_slice()))
                });
                let values_ptr = values.as_ref().map_or(core::ptr::null_mut(), |v| Retained::as_ptr(v).cast_mut());
                let per_credential = per_credential_values(&pairs);
                let alloc: *mut AnyObject = msg_send![cls, alloc];
                let made: *mut AnyObject =
                    msg_send![alloc, initWithInputValues: values_ptr, perCredentialInputValues: per_credential];
                if let Some(input) = Retained::from_raw(made) {
                    let _: () = msg_send![ptr, setPrf: &*input];
                }
            }
        }
        perform(ptr, Kind::Get, options.timeout_ms)
    }
}

/// An autoreleased `NSDictionary<NSData *, InputValues *>` of `evalByCredential`; nil when empty.
unsafe fn per_credential_values(pairs: &[(&[u8], &[u8])]) -> *mut AnyObject {
    let Some(cls) = class("NSDictionary") else {
        return core::ptr::null_mut();
    };
    if pairs.is_empty() {
        return core::ptr::null_mut();
    }
    let mut keep = Vec::with_capacity(pairs.len());
    let mut keys = Vec::with_capacity(pairs.len());
    let mut values = Vec::with_capacity(pairs.len());
    for (id, salt) in pairs {
        let Some(value) = (unsafe { prf_values(salt, None) }) else {
            continue;
        };
        keys.push(unsafe { ns_data(id) });
        values.push(Retained::as_ptr(&value).cast_mut());
        keep.push(value);
    }
    let made: *mut AnyObject =
        unsafe { msg_send![cls, dictionaryWithObjects: values.as_ptr(), forKeys: keys.as_ptr(), count: keys.len()] };
    drop(keep);
    made
}
