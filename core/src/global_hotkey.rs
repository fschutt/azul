//! Platform-agnostic model and thread-local declaration recorder for global hotkeys.
//!
//! - Apps declare desired hotkeys per pass via `LayoutCallbackInfo::add_global_hotkey` or
//!   `GlobalHotkeysCallbackInfo::add_global_hotkey`; the manager reconciles OS grabs.
//! - [`GlobalHotkey`] normalizes left/right modifiers into four flags plus one key so struct
//!   equality identifies each grab (`LWin`/`CmdOrCtrl` maps to Cmd on macOS, Ctrl elsewhere).

use alloc::{string::String, vec::Vec};
use core::fmt;

use azul_css::AzString;

use crate::{
    callbacks::CoreCallback,
    refany::{OptionRefAny, RefAny},
    window::{VirtualKeyCode, VirtualKeyCode as K, VirtualKeyCodeCombo},
};

/// The modifiers a global hotkey requires, resolved to physical keys.
///
/// `meta` is Cmd on macOS, the Windows key on Windows and Super on Linux.
/// `alt` is Option on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub struct HotkeyModifiers {
    /// Whether the Control modifier key must be held.
    pub ctrl: bool,
    /// Whether the Alt (or Option on macOS) modifier key must be held.
    pub alt: bool,
    /// Whether the Shift modifier key must be held.
    pub shift: bool,
    /// Whether the Super / Command / Windows key must be held.
    pub meta: bool,
}

impl HotkeyModifiers {
    /// No modifier at all.
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    };

    /// No modifier is required.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !(self.ctrl || self.alt || self.shift || self.meta)
    }

    /// At least one modifier other than Shift is required. Shift alone does
    /// not make a character key safe to grab: Shift+K is how every other app
    /// receives a capital K.
    #[must_use]
    pub const fn has_non_shift(&self) -> bool {
        self.ctrl || self.alt || self.meta
    }

    /// Both sets together.
    ///
    /// # Arguments
    ///
    /// * `other` - Other parameter (`HotkeyModifiers`, passed as `HotkeyModifiers`).
    ///
    /// # Returns
    ///
    /// Resulting `HotkeyModifiers` value from `HotkeyModifiers::union`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self {
            ctrl: self.ctrl || other.ctrl,
            alt: self.alt || other.alt,
            shift: self.shift || other.shift,
            meta: self.meta || other.meta,
        }
    }

    /// Returns the platform's primary shortcut modifier: `meta` (Cmd) when `mac` is `true`,
    /// otherwise `ctrl` (matching `menu::accelerator_matches` for `LWin`).
    #[must_use]
    pub const fn primary_for(mac: bool) -> Self {
        if mac {
            Self {
                meta: true,
                ..Self::NONE
            }
        } else {
            Self {
                ctrl: true,
                ..Self::NONE
            }
        }
    }

    /// `primary_for` for the host this process runs on.
    ///
    /// # Returns
    ///
    /// A new `HotkeyModifiers` instance initialized via `primary` (for example `HotkeyModifiers::primary(...)`).
    #[must_use]
    pub fn primary() -> Self {
        Self::primary_for(crate::window::mac_shortcut_conventions())
    }
}

/// Internal OS handle for a registered global hotkey grab (Carbon `EventHotKeyID.id`, Win32
/// hotkey ID, or Wayland portal shortcut owner).
///
/// Applications identify hotkeys by accelerator rather than this handle; IDs are never reused
/// within a manager so stale presses cannot match newly registered grabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct GlobalHotkeyId {
    /// Numeric registration identifier assigned to an active global hotkey.
    pub id: u32,
}

/// One system-wide key combination: modifiers plus exactly one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct GlobalHotkey {
    /// Modifier keys required alongside `key` to trigger the shortcut.
    pub modifiers: HotkeyModifiers,
    /// Primary non-modifier key code for the global shortcut.
    pub key: VirtualKeyCode,
}

/// Why a global hotkey could not be registered (or stopped working).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum GlobalHotkeyError {
    /// The accelerator is not a usable global hotkey; the string says why
    /// (no key, two keys, a bare letter that would swallow typing, ...).
    InvalidAccelerator(AzString),
    /// This application already holds the requested key combination under the carried
    /// `GlobalHotkeyId` (not returned by the declarative manager; kept for ABI error stability).
    AlreadyRegistered(GlobalHotkeyId),
    /// Another application - or the system itself - owns the combination.
    TakenByAnotherApp,
    /// The key does not exist on the current keyboard layout (X11 has no
    /// keycode for its keysym, Win32 no virtual-key code, ...).
    KeyNotMappable,
    /// The desktop asked the user and the user declined (the Wayland
    /// `GlobalShortcuts` portal's dialog was cancelled).
    Denied,
    /// Global hotkeys are unsupported in the current session; the string explains why (such as a
    /// missing `GlobalShortcuts` portal on Wayland or no X display).
    Unavailable(AzString),
    /// No global-hotkey backend exists on this platform (iOS, Android, web).
    Unsupported,
    /// The platform refused for a reason of its own; the string carries it.
    Platform(AzString),
}

impl fmt::Display for GlobalHotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAccelerator(why) => write!(f, "invalid global hotkey: {}", why.as_str()),
            Self::AlreadyRegistered(id) => write!(
                f,
                "this app already registered that combination (global hotkey {})",
                id.id
            ),
            Self::TakenByAnotherApp => write!(
                f,
                "the combination is taken: another application or the system already owns it"
            ),
            Self::KeyNotMappable => {
                write!(f, "the key does not exist on the current keyboard layout")
            }
            Self::Denied => write!(f, "the desktop's shortcut dialog was declined"),
            Self::Unavailable(why) => {
                write!(f, "global hotkeys are unavailable here: {}", why.as_str())
            }
            Self::Unsupported => write!(f, "global hotkeys are not supported on this platform"),
            Self::Platform(why) => write!(f, "the platform refused the hotkey: {}", why.as_str()),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for GlobalHotkeyError {}

impl GlobalHotkeyError {
    /// The message [`fmt::Display`] prints, as an `AzString` for the C API.
    #[must_use]
    pub fn to_display_string(&self) -> AzString {
        AzString::from(alloc::format!("{self}"))
    }
}

/// Registration status of a global hotkey accelerator (`Active` or `Failed` immediately on
/// most platforms; `Pending` on Wayland while awaiting the portal confirmation dialog).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
// The C API's repr(C) status: boxing the error would change its ABI.
#[allow(variant_size_differences)]
pub enum GlobalHotkeyStatus {
    /// Nobody declares it and no failure is remembered for it.
    NotRegistered,
    /// Asked for; the desktop has not answered yet.
    Pending,
    /// Grabbed: pressing the combination runs its owner's callback.
    Active,
    /// Registration was refused by the platform; sticky until retried via
    /// `CallbackInfo::retry_global_hotkey` so fallback logic or declined dialogs do not loop on relayout.
    Failed(GlobalHotkeyError),
}

impl GlobalHotkeyStatus {
    /// `Pending` or `Active`: the registration counts as held.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_live(&self) -> bool {
        matches!(self, Self::Pending | Self::Active)
    }
}

/// One global hotkey a `layout()` pass (or the app) wants, and what runs when
/// it fires. The global-hotkey twin of `CoreCallbackData`: the accelerator
/// takes the event filter's place.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct GlobalHotkeyCallbackData {
    /// The combination - also the declaration's identity.
    pub hotkey: GlobalHotkey,
    /// What the desktop shows for it: the Wayland portal's approval dialog
    /// and its shortcut settings. Empty = the combination's display string.
    pub description: AzString,
    /// Runs when the combination is pressed, with a `CallbackInfo` of the
    /// window the press is delivered to.
    pub callback: CoreCallback,
    /// The data `callback` receives.
    pub refany: RefAny,
}

impl_option!(
    GlobalHotkeyCallbackData,
    OptionGlobalHotkeyCallbackData,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    GlobalHotkeyCallbackData,
    GlobalHotkeyCallbackDataVec,
    GlobalHotkeyCallbackDataVecDestructor,
    GlobalHotkeyCallbackDataVecDestructorType,
    GlobalHotkeyCallbackDataVecSlice,
    OptionGlobalHotkeyCallbackData
);
impl_vec_clone!(
    GlobalHotkeyCallbackData,
    GlobalHotkeyCallbackDataVec,
    GlobalHotkeyCallbackDataVecDestructor
);
impl_vec_mut!(GlobalHotkeyCallbackData, GlobalHotkeyCallbackDataVec);
impl_vec_debug!(GlobalHotkeyCallbackData, GlobalHotkeyCallbackDataVec);
impl_vec_partialeq!(GlobalHotkeyCallbackData, GlobalHotkeyCallbackDataVec);
impl_vec_eq!(GlobalHotkeyCallbackData, GlobalHotkeyCallbackDataVec);
impl_vec_partialord!(GlobalHotkeyCallbackData, GlobalHotkeyCallbackDataVec);
impl_vec_ord!(GlobalHotkeyCallbackData, GlobalHotkeyCallbackDataVec);
impl_vec_hash!(GlobalHotkeyCallbackData, GlobalHotkeyCallbackDataVec);

impl GlobalHotkeyCallbackData {
    /// A declaration without a description.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `GlobalHotkeyCallbackData::create` (`CallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// A newly constructed `GlobalHotkeyCallbackData` instance ready for configuration or use.
    #[must_use]
    pub const fn create(hotkey: GlobalHotkey, data: RefAny, callback: CoreCallback) -> Self {
        Self {
            hotkey,
            description: AzString::from_const_str(""),
            callback,
            refany: data,
        }
    }
}

/// Whose declaration a press of an accelerator runs, as seen from the window
/// (or the app callback) that asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum GlobalHotkeyOwner {
    /// The `AppConfig`'s list or its derived callback, and no window.
    App,
    /// The window whose `layout()` / `CallbackInfo` is asking.
    ThisWindow,
    /// Another window of this app (the most recently focused declarer, then
    /// the oldest window).
    OtherWindow,
    /// Nobody declares it any more; it is listed for its remembered failure.
    Nobody,
}

/// What an app can read about one accelerator.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct GlobalHotkeyInfo {
    /// Registered hotkey definition requested by the application.
    pub hotkey: GlobalHotkey,
    /// Registration outcome indicating whether the OS granted or rejected the shortcut.
    pub status: GlobalHotkeyStatus,
    /// Shortcut trigger string reported by the desktop environment (reflects user overrides in
    /// the Wayland portal dialog, or the combination display string elsewhere).
    pub trigger: AzString,
    /// Source declaring this hotkey (static config vs. derived callback).
    pub owner: GlobalHotkeyOwner,
}

impl_option!(
    GlobalHotkeyInfo,
    OptionGlobalHotkeyInfo,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    GlobalHotkeyInfo,
    GlobalHotkeyInfoVec,
    GlobalHotkeyInfoVecDestructor,
    GlobalHotkeyInfoVecDestructorType,
    GlobalHotkeyInfoVecSlice,
    OptionGlobalHotkeyInfo
);
impl_vec_clone!(
    GlobalHotkeyInfo,
    GlobalHotkeyInfoVec,
    GlobalHotkeyInfoVecDestructor
);
impl_vec_mut!(GlobalHotkeyInfo, GlobalHotkeyInfoVec);
impl_vec_debug!(GlobalHotkeyInfo, GlobalHotkeyInfoVec);
impl_vec_partialeq!(GlobalHotkeyInfo, GlobalHotkeyInfoVec);
impl_vec_eq!(GlobalHotkeyInfo, GlobalHotkeyInfoVec);
impl_vec_partialord!(GlobalHotkeyInfo, GlobalHotkeyInfoVec);
impl_vec_ord!(GlobalHotkeyInfo, GlobalHotkeyInfoVec);
impl_vec_hash!(GlobalHotkeyInfo, GlobalHotkeyInfoVec);

/// Where `hotkey` stands in a snapshot: its entry's status, or
/// `NotRegistered` when the snapshot does not list it.
#[must_use]
pub fn status_in(snapshot: &[GlobalHotkeyInfo], hotkey: &GlobalHotkey) -> GlobalHotkeyStatus {
    snapshot
        .iter()
        .find(|info| info.hotkey == *hotkey)
        .map_or(GlobalHotkeyStatus::NotRegistered, |info| {
            info.status.clone()
        })
}

/// Pressed or released. The backends report presses today; `Released` is
/// reserved for push-to-talk (open question Q5 of the design report).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum GlobalHotkeyState {
    /// The global shortcut was pressed down.
    Pressed,
    /// The global shortcut was released.
    Released,
}

/// The press being delivered, readable from the fired callback
/// (`CallbackInfo::get_global_hotkey_event`), so that one callback can serve
/// several accelerators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct GlobalHotkeyEvent {
    /// Key and modifier combination that triggered the global hotkey event.
    pub hotkey: GlobalHotkey,
    /// Whether the global hotkey transitioned to `Pressed` or `Released`.
    pub state: GlobalHotkeyState,
    /// Milliseconds on the backend's clock; 0 where the OS gives none.
    pub timestamp_ms: u64,
}

impl_option!(
    GlobalHotkeyEvent,
    OptionGlobalHotkeyEvent,
    [Debug, Clone, Copy, PartialEq, Eq, Hash]
);

// Declaration recorder

/// More distinct global hotkeys than any real app declares; a callback
/// exceeding this is generating them programmatically. The tail is dropped
/// and the drain says so (`overflowed`).
pub const GLOBAL_HOTKEY_DECLARATION_CAP: usize = 256;

/// What one `layout()` (or `AppConfig` hotkeys callback) call declared,
/// drained on the same thread right after it returns.
#[derive(Debug, Clone, Default)]
pub struct RecordedGlobalHotkeys {
    /// One entry per accelerator; a duplicate replaced the earlier one.
    pub declared: Vec<GlobalHotkeyCallbackData>,
    /// The call read a status: re-run it when a status changes.
    pub read_status: bool,
    /// More than [`GLOBAL_HOTKEY_DECLARATION_CAP`] declarations: the tail
    /// was dropped.
    pub overflowed: bool,
}

/// Thread-local recorder backing `LayoutCallbackInfo::add_global_hotkey` and
/// [`GlobalHotkeysCallbackInfo::add_global_hotkey`].
///
/// Drained synchronously on the calling thread after the callback returns because the
/// FFI-frozen `Copy` info structs cannot store declared lists.
#[cfg(feature = "std")]
mod recorder {
    use super::{GlobalHotkeyCallbackData, RecordedGlobalHotkeys, GLOBAL_HOTKEY_DECLARATION_CAP};

    std::thread_local! {
        // Thread-scoped for the reason in the docs above: the FFI-frozen `Copy` info structs have
        // no field to carry what the callback declares, and it runs on this thread.
        static RECORDED: core::cell::RefCell<RecordedGlobalHotkeys> =
            const {
                core::cell::RefCell::new(RecordedGlobalHotkeys {
                    declared: Vec::new(),
                    read_status: false,
                    overflowed: false,
                })
            };
    }

    pub(super) fn declare(item: GlobalHotkeyCallbackData) {
        RECORDED.with(|recorded| {
            let mut recorded = recorded.borrow_mut();
            let earlier = recorded
                .declared
                .iter()
                .position(|d| d.hotkey == item.hotkey);
            if let Some(index) = earlier {
                // The last declaration of an accelerator wins.
                recorded.declared.remove(index);
            } else if recorded.declared.len() >= GLOBAL_HOTKEY_DECLARATION_CAP {
                recorded.overflowed = true;
                return;
            }
            recorded.declared.push(item);
        });
    }

    pub(super) fn read_status() {
        RECORDED.with(|recorded| recorded.borrow_mut().read_status = true);
    }

    pub(super) fn take() -> RecordedGlobalHotkeys {
        RECORDED.with(|recorded| core::mem::take(&mut *recorded.borrow_mut()))
    }
}

/// Record one declaration of the running callback.
#[cfg(feature = "std")]
pub(crate) fn record_declaration(item: GlobalHotkeyCallbackData) {
    recorder::declare(item);
}

/// Without `std` there is no thread-local to record into, and no platform
/// with global hotkeys: the declaration is accepted and dropped.
#[cfg(not(feature = "std"))]
pub(crate) fn record_declaration(_item: GlobalHotkeyCallbackData) {}

/// Record that the running callback read a status.
#[cfg(feature = "std")]
pub(crate) fn record_status_read() {
    recorder::read_status();
}

#[cfg(not(feature = "std"))]
pub(crate) fn record_status_read() {}

/// Drains global hotkeys declared on the current thread since the previous drain.
///
/// Call immediately before and after invoking a `layout()` or `AppConfig` hotkeys callback.
#[cfg(feature = "std")]
#[must_use]
pub fn take_recorded_global_hotkeys() -> RecordedGlobalHotkeys {
    recorder::take()
}

#[cfg(not(feature = "std"))]
#[must_use]
pub fn take_recorded_global_hotkeys() -> RecordedGlobalHotkeys {
    RecordedGlobalHotkeys::default()
}

// AppConfig global hotkeys callback (apps without windows)

/// Callback deriving app-level global hotkeys from application state via
/// `GlobalHotkeysCallbackInfo::add_global_hotkey`.
///
/// Runs at startup, after callbacks returning `Update::RefreshDom` or
/// `Update::RefreshDomAllWindows`, and when a read hotkey status changes (does not re-run on
/// window resize or theme changes).
///
/// # Arguments
///
/// * Caller-owned application state wrapped in a `RefAny` (the app root state passed to `App::create`).
/// * Registration context (`GlobalHotkeysCallbackInfo`) used to declare active shortcuts via `add_global_hotkey`.
pub type GlobalHotkeysCallbackType = extern "C" fn(RefAny, GlobalHotkeysCallbackInfo);

/// Wrapper around `GlobalHotkeysCallbackType` (see `AppConfig::with_global_hotkeys_callback`).
#[repr(C)]
pub struct GlobalHotkeysCallback {
    /// C function pointer invoked with the updated derived hotkey bindings during hotkey sync.
    pub cb: GlobalHotkeysCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

impl_callback!(GlobalHotkeysCallback, GlobalHotkeysCallbackType);

impl GlobalHotkeysCallback {
    /// Creates a `GlobalHotkeysCallback` wrapping C function pointer `cb`.
    ///
    /// # Arguments
    ///
    /// * `cb` - Callback of type `GlobalHotkeysCallbackType` invoked by `GlobalHotkeysCallback::create` (`GlobalHotkeysCallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// A newly constructed `GlobalHotkeysCallback` instance ready for configuration or use.
    #[must_use]
    pub fn create(cb: GlobalHotkeysCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

// Host-invoker plumbing for managed-FFI bindings (see core/src/host_invoker.rs).
crate::impl_managed_callback! {
    wrapper:        GlobalHotkeysCallback,
    info_ty:        GlobalHotkeysCallbackInfo,
    return_ty:      (),
    // unit default-return, spelled so clippy's unused_unit stays quiet.
    default_ret:    Default::default(),
    invoker_static: GLOBAL_HOTKEYS_CALLBACK_INVOKER,
    invoker_ty:     AzGlobalHotkeysCallbackInvoker,
    thunk_fn:       az_global_hotkeys_callback_thunk,
    setter_fn:      AzApp_setGlobalHotkeysCallbackInvoker,
    from_handle_fn: AzGlobalHotkeysCallback_createFromHostHandle,
    from_handle_byref_fn: AzGlobalHotkeysCallback_createFromHostHandleByref,
}

impl_option!(
    GlobalHotkeysCallback,
    OptionGlobalHotkeysCallback,
    copy = false,
    [Debug, Clone]
);

/// Window-independent registration context passed to the `AppConfig` global hotkeys callback;
/// `Copy` and pointer-sized, borrowing an engine-owned snapshot for the call duration.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct GlobalHotkeysCallbackInfo {
    /// The app's global hotkeys when the call began (owner relative to the
    /// app).
    ref_data: *const GlobalHotkeyInfoVec,
    /// Pointer to the callable (`OptionRefAny`) for FFI language bindings.
    callable_ptr: *const OptionRefAny,
    /// Extension for future ABI stability (mutable data)
    _abi_mut: *mut core::ffi::c_void,
    /// The call this info was handed to (`HostCtxCarrier::set_call_number`), 0 before that.
    call: u64,
}

impl fmt::Debug for GlobalHotkeysCallbackInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlobalHotkeysCallbackInfo")
            .finish_non_exhaustive()
    }
}

impl GlobalHotkeysCallbackInfo {
    /// An info reading `snapshot`, which must outlive every use of it (the
    /// engine builds it on the stack around one call).
    #[must_use]
    pub const fn new(snapshot: &GlobalHotkeyInfoVec) -> Self {
        Self {
            ref_data: core::ptr::from_ref::<GlobalHotkeyInfoVec>(snapshot),
            callable_ptr: core::ptr::null(),
            _abi_mut: core::ptr::null_mut(),
            call: 0,
        }
    }

    /// Set the callable pointer for FFI language bindings.
    pub const fn set_callable_ptr(&mut self, callable: &OptionRefAny) {
        self.callable_ptr = core::ptr::from_ref::<OptionRefAny>(callable);
    }

    /// Get the callable for FFI language bindings (Python, etc.)
    ///
    /// # Returns
    ///
    /// `OptionRefAny::Some(RefAny)` when available, or `OptionRefAny::None` if absent.
    #[must_use]
    pub fn get_ctx(&self) -> OptionRefAny {
        if self.callable_ptr.is_null() {
            OptionRefAny::None
        } else {
            // SAFETY: set by `invoke` for the duration of the call.
            crate::host_invoker::ensure_call_runs(self.call, "GlobalHotkeysCallbackInfo");
            unsafe { (*self.callable_ptr).clone() }
        }
    }

    /// Registers an app-level system-wide `hotkey` for the current state (unchanged accelerators are kept active across updates).
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `GlobalHotkeysCallbackInfo::add_global_hotkey` (`CallbackType` callback wrapper).
    pub fn add_global_hotkey<C: Into<CoreCallback>>(
        &self,
        hotkey: GlobalHotkey,
        data: RefAny,
        callback: C,
    ) {
        record_declaration(GlobalHotkeyCallbackData::create(
            hotkey,
            data,
            callback.into(),
        ));
    }

    /// `add_global_hotkey` with the text the desktop shows for it.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    /// * `description` - Description string (for example `"Hello"`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `GlobalHotkeysCallbackInfo::add_global_hotkey_with_description` (`CallbackType` callback wrapper).
    pub fn add_global_hotkey_with_description<C: Into<CoreCallback>>(
        &self,
        hotkey: GlobalHotkey,
        description: AzString,
        data: RefAny,
        callback: C,
    ) {
        record_declaration(GlobalHotkeyCallbackData {
            hotkey,
            description,
            callback: callback.into(),
            refany: data,
        });
    }

    /// Returns the registration status of `hotkey` and subscribes this callback to future status changes.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    ///
    /// # Returns
    ///
    /// The requested global hotkey status as `GlobalHotkeyStatus` (passed as `GlobalHotkeyStatus`).
    #[must_use]
    pub fn get_global_hotkey_status(&self, hotkey: GlobalHotkey) -> GlobalHotkeyStatus {
        record_status_read();
        if self.ref_data.is_null() {
            return GlobalHotkeyStatus::NotRegistered;
        }
        crate::host_invoker::ensure_call_runs(self.call, "GlobalHotkeysCallbackInfo");
        // SAFETY: `ref_data` points at the engine's snapshot for this call.
        let snapshot = unsafe { &*self.ref_data };
        status_in(snapshot.as_ref(), &hotkey)
    }

    /// Returns all active or failed app global hotkeys and subscribes this callback to status updates.
    ///
    /// # Returns
    ///
    /// The requested global hotkeys as `GlobalHotkeyInfoVec` (passed as `GlobalHotkeyInfoVec`).
    #[must_use]
    pub fn get_global_hotkeys(&self) -> GlobalHotkeyInfoVec {
        record_status_read();
        if self.ref_data.is_null() {
            return GlobalHotkeyInfoVec::from_const_slice(&[]);
        }
        crate::host_invoker::ensure_call_runs(self.call, "GlobalHotkeysCallbackInfo");
        // SAFETY: as above.
        unsafe { (*self.ref_data).clone() }
    }
}

impl crate::host_invoker::HostCtxCarrier for GlobalHotkeysCallbackInfo {
    fn install_host_ctx(&mut self, ctx: &OptionRefAny) {
        // Points at the wrapper's own `ctx`, which `invoke` borrows for the
        // whole call.
        self.set_callable_ptr(ctx);
    }

    fn set_call_number(&mut self, call: u64) {
        self.call = call;
    }
}

impl_result!(
    GlobalHotkey,
    GlobalHotkeyError,
    ResultGlobalHotkeyGlobalHotkeyError,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

fn invalid(why: String) -> GlobalHotkeyError {
    GlobalHotkeyError::InvalidAccelerator(AzString::from(why))
}

impl GlobalHotkey {
    /// A combination from its parts. Not validated - see `validate`.
    ///
    /// # Arguments
    ///
    /// * `modifiers` - Modifiers parameter (`HotkeyModifiers`, passed as `HotkeyModifiers`).
    /// * `key` - Keyboard virtual key code (`VirtualKeyCode`) (for example `VirtualKeyCode::Return`).
    ///
    /// # Returns
    ///
    /// A newly constructed `GlobalHotkey` instance ready for configuration or use.
    #[must_use]
    pub const fn create(modifiers: HotkeyModifiers, key: VirtualKeyCode) -> Self {
        Self { modifiers, key }
    }

    /// Returns whether `keyboard` matches this hotkey's key and exact modifier set (see `parse` and `to_display_string`).
    ///
    /// # Arguments
    ///
    /// * `keyboard` - Keyboard parameter (`*const KeyboardState`, passed as `*const KeyboardState`).
    ///
    /// # Returns
    ///
    /// `true` if `matches` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn matches(&self, keyboard: &crate::window::KeyboardState) -> bool {
        keyboard.current_virtual_keycode.into_option() == Some(self.key)
            && self.modifiers
                == HotkeyModifiers {
                    ctrl: keyboard.ctrl_down(),
                    alt: keyboard.alt_down(),
                    shift: keyboard.shift_down(),
                    meta: keyboard.super_down(),
                }
    }

    /// Parses a keyboard shortcut string (such as `"CmdOrCtrl+Shift+Space"` or `"F13"`) for the host platform (see `parse_for`).
    ///
    /// # Errors
    ///
    /// Returns `GlobalHotkeyError::InvalidAccelerator` if parsing or validation fails (see `parse_for`).
    ///
    /// # Arguments
    ///
    /// * `accelerator` - Accelerator string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `ResultGlobalHotkeyGlobalHotkeyError::Ok(...)` on success, or `Err(...)` describing what failed.
    pub fn parse(accelerator: &str) -> Result<Self, GlobalHotkeyError> {
        Self::parse_for(accelerator, crate::window::mac_shortcut_conventions())
    }

    /// Parses an accelerator string for the target platform (`mac`) and validates it via
    /// [`Self::validate`].
    ///
    /// Parts are `+`-separated (case-insensitive, order-independent modifiers):
    /// - Modifiers: `Ctrl`/`Control`, `Alt`/`Option`/`Opt`, `Shift`, `Cmd`/`Command`/`Super`/`Win`/`Meta`/`Logo`,
    ///   `CmdOrCtrl`/`CommandOrControl`/`Primary`.
    /// - Key (exactly one): letters, digits, `F1`..`F24`, navigation/editing keys, punctuation,
    ///   numpad keys, and media keys.
    ///
    /// # Errors
    /// Returns [`GlobalHotkeyError::InvalidAccelerator`] if parsing or validation fails.
    pub fn parse_for(accelerator: &str, mac: bool) -> Result<Self, GlobalHotkeyError> {
        if accelerator.trim().is_empty() {
            return Err(invalid(String::from("the accelerator is empty")));
        }
        let mut modifiers = HotkeyModifiers::NONE;
        let mut key: Option<VirtualKeyCode> = None;
        for raw in accelerator.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                return Err(invalid(alloc::format!(
                    "{accelerator:?} has an empty part (write the + key as \"Plus\")"
                )));
            }
            if let Some(m) = modifier_from_token(token, mac) {
                modifiers = modifiers.union(m);
                continue;
            }
            let Some(k) = key_from_token(token) else {
                return Err(invalid(alloc::format!(
                    "{token:?} is neither a modifier nor a key a global hotkey can use"
                )));
            };
            if let Some(previous) = key {
                return Err(invalid(alloc::format!(
                    "{accelerator:?} names two keys ({} and {}): a hotkey is modifiers plus ONE key",
                    key_display_name(previous).unwrap_or("?"),
                    key_display_name(k).unwrap_or("?"),
                )));
            }
            key = Some(k);
        }
        let Some(key) = key else {
            return Err(invalid(alloc::format!(
                "{accelerator:?} names no key: a hotkey needs one key besides its modifiers"
            )));
        };
        let hotkey = Self { modifiers, key };
        hotkey.validate()?;
        Ok(hotkey)
    }

    /// Converts a `VirtualKeyCodeCombo` into a platform `GlobalHotkey` (see `from_combo_for`).
    ///
    /// # Errors
    ///
    /// Returns `GlobalHotkeyError::InvalidAccelerator` if zero or multiple keys are present, or if
    /// `GlobalHotkey::validate` rejects the combination (see `from_combo_for`).
    ///
    /// # Arguments
    ///
    /// * `combo` - Combo parameter (`VirtualKeyCodeCombo`, passed as `VirtualKeyCodeCombo`).
    ///
    /// # Returns
    ///
    /// `ResultGlobalHotkeyGlobalHotkeyError::Ok(...)` on success, or `Err(...)` describing what failed.
    pub fn from_combo(combo: &VirtualKeyCodeCombo) -> Result<Self, GlobalHotkeyError> {
        Self::from_combo_for(combo, crate::window::mac_shortcut_conventions())
    }

    /// Converts a menu-style [`VirtualKeyCodeCombo`] into a [`GlobalHotkey`].
    ///
    /// Left/right modifiers collapse to a single flag, `LWin`/`RWin` map to the primary
    /// shortcut modifier (`Cmd` if `mac`, else `Ctrl`), and remaining codes provide the single key.
    ///
    /// # Errors
    /// Returns [`GlobalHotkeyError::InvalidAccelerator`] if zero or multiple keys are present,
    /// or if [`Self::validate`] rejects the combination.
    pub fn from_combo_for(
        combo: &VirtualKeyCodeCombo,
        mac: bool,
    ) -> Result<Self, GlobalHotkeyError> {
        let mut modifiers = HotkeyModifiers::NONE;
        let mut key: Option<VirtualKeyCode> = None;
        for k in combo.keys.as_ref() {
            let add = match k {
                K::LControl | K::RControl => HotkeyModifiers {
                    ctrl: true,
                    ..HotkeyModifiers::NONE
                },
                K::LShift | K::RShift => HotkeyModifiers {
                    shift: true,
                    ..HotkeyModifiers::NONE
                },
                K::LAlt | K::RAlt => HotkeyModifiers {
                    alt: true,
                    ..HotkeyModifiers::NONE
                },
                K::LWin | K::RWin => HotkeyModifiers::primary_for(mac),
                other => {
                    if let Some(previous) = key {
                        return Err(invalid(alloc::format!(
                            "the combination names two keys ({previous:?} and {other:?}): a \
                             hotkey is modifiers plus ONE key"
                        )));
                    }
                    key = Some(*other);
                    continue;
                }
            };
            modifiers = modifiers.union(add);
        }
        let Some(key) = key else {
            return Err(invalid(String::from(
                "the combination names no key besides its modifiers",
            )));
        };
        let hotkey = Self { modifiers, key };
        hotkey.validate()?;
        Ok(hotkey)
    }

    /// Validates that the key combination is safe and supported as a global hotkey.
    ///
    /// - The key must be nameable across platforms and not a modifier or lock key.
    /// - Keys that type characters or move the caret require Ctrl, Alt, or Meta (bare or
    ///   Shift-only grabs are rejected; function, Print Screen, Pause, Scroll Lock, and media keys may stand alone).
    ///
    /// # Errors
    /// Returns [`GlobalHotkeyError::InvalidAccelerator`] on an invalid combination.
    pub fn validate(&self) -> Result<(), GlobalHotkeyError> {
        if matches!(
            self.key,
            K::LControl
                | K::RControl
                | K::LShift
                | K::RShift
                | K::LAlt
                | K::RAlt
                | K::LWin
                | K::RWin
        ) {
            return Err(invalid(alloc::format!(
                "{:?} is a modifier; a hotkey needs one non-modifier key",
                self.key
            )));
        }
        let Some(name) = key_display_name(self.key) else {
            return Err(invalid(alloc::format!(
                "{:?} cannot be used in a global hotkey",
                self.key
            )));
        };
        if !may_stand_alone(self.key) && !self.modifiers.has_non_shift() {
            return Err(invalid(alloc::format!(
                "{name} needs Ctrl, Alt or Cmd/Super: grabbing it bare or with Shift alone would \
                 swallow it in every other application"
            )));
        }
        Ok(())
    }

    /// The combination as a person reads it on the host platform:
    /// `Cmd+Shift+K` on macOS, `Ctrl+Alt+K` on Windows (`Win` for the Windows
    /// key) and Linux (`Super`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[must_use]
    pub fn to_display_string(&self) -> AzString {
        let mac = crate::window::mac_shortcut_conventions();
        let meta = if mac {
            "Cmd"
        } else if cfg!(target_os = "windows") {
            "Win"
        } else {
            "Super"
        };
        AzString::from(self.format_with(mac, meta))
    }

    /// The combination as [`Self::parse_for`] reads it back: `Cmd+Ctrl+Option+Shift+K`
    /// order and names when `mac`, `Ctrl+Alt+Shift+Super+K` otherwise.
    #[must_use]
    pub fn to_display_string_for(&self, mac: bool) -> String {
        self.format_with(mac, if mac { "Cmd" } else { "Super" })
    }

    fn format_with(self, mac: bool, meta_name: &str) -> String {
        let mut out = String::new();
        let mut push = |part: &str| {
            if !out.is_empty() {
                out.push('+');
            }
            out.push_str(part);
        };
        // Cmd leads on a Mac ("Cmd+Shift+K", how Mac users say it); the
        // Windows / Super key trails elsewhere ("Ctrl+Alt+Super+K").
        if mac && self.modifiers.meta {
            push(meta_name);
        }
        if self.modifiers.ctrl {
            push("Ctrl");
        }
        if self.modifiers.alt {
            push(if mac { "Option" } else { "Alt" });
        }
        if self.modifiers.shift {
            push("Shift");
        }
        if !mac && self.modifiers.meta {
            push(meta_name);
        }
        push(key_display_name(self.key).unwrap_or("?"));
        out
    }
}

/// Shared table of supported hotkey keys `(key, display name, xkb keysym name)` used by the
/// parser, formatter, X11 grab, and Wayland portal trigger serializer.
static NAMED_KEYS: &[(VirtualKeyCode, &str, &str)] = &[
    (K::A, "A", "a"),
    (K::B, "B", "b"),
    (K::C, "C", "c"),
    (K::D, "D", "d"),
    (K::E, "E", "e"),
    (K::F, "F", "f"),
    (K::G, "G", "g"),
    (K::H, "H", "h"),
    (K::I, "I", "i"),
    (K::J, "J", "j"),
    (K::K, "K", "k"),
    (K::L, "L", "l"),
    (K::M, "M", "m"),
    (K::N, "N", "n"),
    (K::O, "O", "o"),
    (K::P, "P", "p"),
    (K::Q, "Q", "q"),
    (K::R, "R", "r"),
    (K::S, "S", "s"),
    (K::T, "T", "t"),
    (K::U, "U", "u"),
    (K::V, "V", "v"),
    (K::W, "W", "w"),
    (K::X, "X", "x"),
    (K::Y, "Y", "y"),
    (K::Z, "Z", "z"),
    (K::Key0, "0", "0"),
    (K::Key1, "1", "1"),
    (K::Key2, "2", "2"),
    (K::Key3, "3", "3"),
    (K::Key4, "4", "4"),
    (K::Key5, "5", "5"),
    (K::Key6, "6", "6"),
    (K::Key7, "7", "7"),
    (K::Key8, "8", "8"),
    (K::Key9, "9", "9"),
    (K::F1, "F1", "F1"),
    (K::F2, "F2", "F2"),
    (K::F3, "F3", "F3"),
    (K::F4, "F4", "F4"),
    (K::F5, "F5", "F5"),
    (K::F6, "F6", "F6"),
    (K::F7, "F7", "F7"),
    (K::F8, "F8", "F8"),
    (K::F9, "F9", "F9"),
    (K::F10, "F10", "F10"),
    (K::F11, "F11", "F11"),
    (K::F12, "F12", "F12"),
    (K::F13, "F13", "F13"),
    (K::F14, "F14", "F14"),
    (K::F15, "F15", "F15"),
    (K::F16, "F16", "F16"),
    (K::F17, "F17", "F17"),
    (K::F18, "F18", "F18"),
    (K::F19, "F19", "F19"),
    (K::F20, "F20", "F20"),
    (K::F21, "F21", "F21"),
    (K::F22, "F22", "F22"),
    (K::F23, "F23", "F23"),
    (K::F24, "F24", "F24"),
    (K::Escape, "Escape", "Escape"),
    (K::Space, "Space", "space"),
    (K::Return, "Enter", "Return"),
    (K::Tab, "Tab", "Tab"),
    (K::Back, "Backspace", "BackSpace"),
    (K::Delete, "Delete", "Delete"),
    (K::Insert, "Insert", "Insert"),
    (K::Home, "Home", "Home"),
    (K::End, "End", "End"),
    (K::PageUp, "PageUp", "Page_Up"),
    (K::PageDown, "PageDown", "Page_Down"),
    (K::Left, "Left", "Left"),
    (K::Right, "Right", "Right"),
    (K::Up, "Up", "Up"),
    (K::Down, "Down", "Down"),
    (K::Snapshot, "PrintScreen", "Print"),
    (K::Pause, "Pause", "Pause"),
    (K::Scroll, "ScrollLock", "Scroll_Lock"),
    (K::Minus, "Minus", "minus"),
    (K::Equals, "Equals", "equal"),
    (K::Plus, "Plus", "plus"),
    (K::Comma, "Comma", "comma"),
    (K::Period, "Period", "period"),
    (K::Slash, "Slash", "slash"),
    (K::Backslash, "Backslash", "backslash"),
    (K::Semicolon, "Semicolon", "semicolon"),
    (K::Apostrophe, "Apostrophe", "apostrophe"),
    (K::Grave, "Grave", "grave"),
    (K::LBracket, "BracketLeft", "bracketleft"),
    (K::RBracket, "BracketRight", "bracketright"),
    (K::Numpad0, "Numpad0", "KP_0"),
    (K::Numpad1, "Numpad1", "KP_1"),
    (K::Numpad2, "Numpad2", "KP_2"),
    (K::Numpad3, "Numpad3", "KP_3"),
    (K::Numpad4, "Numpad4", "KP_4"),
    (K::Numpad5, "Numpad5", "KP_5"),
    (K::Numpad6, "Numpad6", "KP_6"),
    (K::Numpad7, "Numpad7", "KP_7"),
    (K::Numpad8, "Numpad8", "KP_8"),
    (K::Numpad9, "Numpad9", "KP_9"),
    (K::NumpadAdd, "NumpadAdd", "KP_Add"),
    (K::NumpadSubtract, "NumpadSubtract", "KP_Subtract"),
    (K::NumpadMultiply, "NumpadMultiply", "KP_Multiply"),
    (K::NumpadDivide, "NumpadDivide", "KP_Divide"),
    (K::NumpadDecimal, "NumpadDecimal", "KP_Decimal"),
    (K::NumpadEnter, "NumpadEnter", "KP_Enter"),
    (K::PlayPause, "MediaPlayPause", "XF86AudioPlay"),
    (K::MediaStop, "MediaStop", "XF86AudioStop"),
    (K::NextTrack, "MediaNextTrack", "XF86AudioNext"),
    (K::PrevTrack, "MediaPrevTrack", "XF86AudioPrev"),
    (K::Mute, "VolumeMute", "XF86AudioMute"),
    (K::VolumeUp, "VolumeUp", "XF86AudioRaiseVolume"),
    (K::VolumeDown, "VolumeDown", "XF86AudioLowerVolume"),
];

/// Spellings the parser accepts besides the display names (lower case).
static KEY_ALIASES: &[(&str, VirtualKeyCode)] = &[
    ("esc", K::Escape),
    ("return", K::Return),
    ("bksp", K::Back),
    ("del", K::Delete),
    ("ins", K::Insert),
    ("pgup", K::PageUp),
    ("pgdn", K::PageDown),
    ("pgdown", K::PageDown),
    ("arrowleft", K::Left),
    ("arrowright", K::Right),
    ("arrowup", K::Up),
    ("arrowdown", K::Down),
    ("print", K::Snapshot),
    ("prtsc", K::Snapshot),
    ("snapshot", K::Snapshot),
    ("scroll", K::Scroll),
    ("-", K::Minus),
    ("=", K::Equals),
    ("equal", K::Equals),
    (",", K::Comma),
    (".", K::Period),
    ("/", K::Slash),
    ("\\", K::Backslash),
    (";", K::Semicolon),
    ("'", K::Apostrophe),
    ("quote", K::Apostrophe),
    ("`", K::Grave),
    ("backquote", K::Grave),
    ("backtick", K::Grave),
    ("[", K::LBracket),
    ("]", K::RBracket),
    ("leftbracket", K::LBracket),
    ("rightbracket", K::RBracket),
    ("playpause", K::PlayPause),
    ("mediaplay", K::PlayPause),
    ("medianext", K::NextTrack),
    ("nexttrack", K::NextTrack),
    ("mediaprev", K::PrevTrack),
    ("prevtrack", K::PrevTrack),
    ("mediaprevioustrack", K::PrevTrack),
    ("mute", K::Mute),
];

/// The name a person reads for `key`, or `None` for a key a global hotkey
/// cannot use.
#[must_use]
pub fn key_display_name(key: VirtualKeyCode) -> Option<&'static str> {
    NAMED_KEYS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, display, _)| *display)
}

/// Returns the XKB keysym name for `key` (used by X11 `XStringToKeysym` and the Wayland
/// portal's `preferred_trigger`), or `None` if unsupported.
#[must_use]
pub fn xkb_keysym_name(key: VirtualKeyCode) -> Option<&'static str> {
    NAMED_KEYS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, _, xkb)| *xkb)
}

/// Formats this hotkey in XDG `GlobalShortcuts` `preferred_trigger` syntax
/// (`CTRL`/`ALT`/`SHIFT`/`LOGO` plus XKB keysym joined by `+`), or `None` if unnamed.
#[must_use]
pub fn portal_trigger(hotkey: &GlobalHotkey) -> Option<String> {
    let name = xkb_keysym_name(hotkey.key)?;
    let mut out = String::new();
    let mut push = |part: &str| {
        if !out.is_empty() {
            out.push('+');
        }
        out.push_str(part);
    };
    if hotkey.modifiers.ctrl {
        push("CTRL");
    }
    if hotkey.modifiers.alt {
        push("ALT");
    }
    if hotkey.modifiers.shift {
        push("SHIFT");
    }
    if hotkey.modifiers.meta {
        push("LOGO");
    }
    push(name);
    Some(out)
}

/// Returns `true` for non-typing keys (function, media, Print Screen, Pause, Scroll Lock)
/// that may be grabbed without Ctrl, Alt, or Meta.
const fn may_stand_alone(key: VirtualKeyCode) -> bool {
    matches!(
        key,
        K::F1
            | K::F2
            | K::F3
            | K::F4
            | K::F5
            | K::F6
            | K::F7
            | K::F8
            | K::F9
            | K::F10
            | K::F11
            | K::F12
            | K::F13
            | K::F14
            | K::F15
            | K::F16
            | K::F17
            | K::F18
            | K::F19
            | K::F20
            | K::F21
            | K::F22
            | K::F23
            | K::F24
            | K::Snapshot
            | K::Pause
            | K::Scroll
            | K::PlayPause
            | K::MediaStop
            | K::NextTrack
            | K::PrevTrack
            | K::Mute
            | K::VolumeUp
            | K::VolumeDown
    )
}

/// Is `token` one of `names`, ignoring ASCII case?
fn any_ci(names: &[&str], token: &str) -> bool {
    names.iter().any(|n| n.eq_ignore_ascii_case(token))
}

fn modifier_from_token(token: &str, mac: bool) -> Option<HotkeyModifiers> {
    if any_ci(&["ctrl", "control", "ctl"], token) {
        Some(HotkeyModifiers {
            ctrl: true,
            ..HotkeyModifiers::NONE
        })
    } else if any_ci(&["alt", "option", "opt"], token) {
        Some(HotkeyModifiers {
            alt: true,
            ..HotkeyModifiers::NONE
        })
    } else if any_ci(&["shift"], token) {
        Some(HotkeyModifiers {
            shift: true,
            ..HotkeyModifiers::NONE
        })
    } else if any_ci(&[
        "cmd", "command", "super", "win", "windows", "meta", "logo",
    ], token) {
        Some(HotkeyModifiers {
            meta: true,
            ..HotkeyModifiers::NONE
        })
    } else if any_ci(&[
        "cmdorctrl",
        "commandorcontrol",
        "ctrlorcmd",
        "primary",
    ], token) {
        Some(HotkeyModifiers::primary_for(mac))
    } else {
        None
    }
}

fn key_from_token(token: &str) -> Option<VirtualKeyCode> {
    NAMED_KEYS
        .iter()
        .find(|(_, display, _)| display.eq_ignore_ascii_case(token))
        .map(|(k, _, _)| *k)
        .or_else(|| {
            KEY_ALIASES
                .iter()
                .find(|(alias, _)| alias.eq_ignore_ascii_case(token))
                .map(|(_, k)| *k)
        })
}
