//! macOS global hotkeys via Carbon's `RegisterEventHotKey` (HIToolbox).
//!
//! Dynamically loads `HIToolbox` (`RegisterEventHotKey` requires no Accessibility or Input
//! Monitoring TCC permission and can consume matching shortcuts, unlike `CGEventTap` or
//! `NSEvent` global monitors). Hotkeys arrive as `NSEventTypeSystemDefined`, dispatch via
//! `[NSApp sendEvent:]` to the application event target handler on the main thread, and enqueue
//! presses into [`HotkeySink`].
//!
//! Registered with `kEventHotKeyExclusive` so shortcuts held by another app fail with
//! `TakenByAnotherApp`; system shortcuts owned by WindowServer may register without firing.

use std::{
    collections::BTreeMap,
    ffi::{c_ulong, c_void},
    sync::OnceLock,
};

use azul_core::global_hotkey::{GlobalHotkey, GlobalHotkeyError, GlobalHotkeyId};
use azul_layout::managers::global_hotkey::{BackendGrant, GlobalHotkeyBackend, HotkeySink};

type OsStatus = i32;
type EventTargetRef = *mut c_void;
type EventRef = *mut c_void;
type EventHandlerCallRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHotKeyRef = *mut c_void;

/// `struct EventTypeSpec { OSType eventClass; UInt32 eventKind; }`
#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

/// `struct EventHotKeyID { OSType signature; UInt32 id; }` (8 bytes, passed by value).
#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

type EventHandlerProc =
    unsafe extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OsStatus;

/// `'keyb'`
const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
/// `kEventHotKeyPressed`
const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
/// `kEventParamDirectObject`, `'----'`
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
/// `typeEventHotKeyID`, `'hkid'`
const TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
/// `kEventHotKeyExclusive`
const K_EVENT_HOT_KEY_EXCLUSIVE: u32 = 1 << 0;
/// `eventHotKeyExistsErr`
const EVENT_HOT_KEY_EXISTS_ERR: OsStatus = -9878;
/// `eventHotKeyInvalidErr`
const EVENT_HOT_KEY_INVALID_ERR: OsStatus = -9879;
/// `eventNotHandledErr` - lets another handler see an event that is not ours.
const EVENT_NOT_HANDLED_ERR: OsStatus = -9874;
const NO_ERR: OsStatus = 0;

/// The `EventHotKeyID.signature` of every azul hot key, `'AZHK'`, so the
/// handler never claims a hot key another component of the process made.
const SIGNATURE: u32 = u32::from_be_bytes(*b"AZHK");

/// Carbon's modifier bits (`Events.h`).
const CMD_KEY: u32 = 1 << 8;
const SHIFT_KEY: u32 = 1 << 9;
const OPTION_KEY: u32 = 1 << 11;
const CONTROL_KEY: u32 = 1 << 12;

/// What the capability probe and the backend call themselves.
pub(super) const NAME: &str = "Carbon RegisterEventHotKey (HIToolbox)";

/// The HIToolbox entry points, resolved once. The library is leaked so the
/// fn pointers stay valid (HIToolbox never unloads anyway).
struct Carbon {
    get_application_event_target: unsafe extern "C" fn() -> EventTargetRef,
    install_event_handler: unsafe extern "C" fn(
        EventTargetRef,
        EventHandlerProc,
        c_ulong,
        *const EventTypeSpec,
        *mut c_void,
        *mut EventHandlerRef,
    ) -> OsStatus,
    remove_event_handler: unsafe extern "C" fn(EventHandlerRef) -> OsStatus,
    register_event_hot_key: unsafe extern "C" fn(
        u32,
        u32,
        EventHotKeyId,
        EventTargetRef,
        u32,
        *mut EventHotKeyRef,
    ) -> OsStatus,
    unregister_event_hot_key: unsafe extern "C" fn(EventHotKeyRef) -> OsStatus,
    get_event_parameter: unsafe extern "C" fn(
        EventRef,
        u32,
        u32,
        *mut u32,
        c_ulong,
        *mut c_ulong,
        *mut c_void,
    ) -> OsStatus,
}

fn carbon() -> Option<&'static Carbon> {
    static CARBON: OnceLock<Option<Carbon>> = OnceLock::new();
    CARBON
        .get_or_init(|| unsafe {
            // HIToolbox directly; the Carbon umbrella re-exports it and is
            // the fallback should the sub-framework path ever move.
            let lib = libloading::Library::new(
                "/System/Library/Frameworks/Carbon.framework/Frameworks/HIToolbox.framework/HIToolbox",
            )
            .or_else(|_| {
                libloading::Library::new("/System/Library/Frameworks/Carbon.framework/Carbon")
            })
            .ok()?;
            let get_application_event_target = *lib
                .get::<unsafe extern "C" fn() -> EventTargetRef>(b"GetApplicationEventTarget\0")
                .ok()?;
            let install_event_handler = *lib
                .get::<unsafe extern "C" fn(
                    EventTargetRef,
                    EventHandlerProc,
                    c_ulong,
                    *const EventTypeSpec,
                    *mut c_void,
                    *mut EventHandlerRef,
                ) -> OsStatus>(b"InstallEventHandler\0")
                .ok()?;
            let remove_event_handler = *lib
                .get::<unsafe extern "C" fn(EventHandlerRef) -> OsStatus>(
                    b"RemoveEventHandler\0",
                )
                .ok()?;
            let register_event_hot_key = *lib
                .get::<unsafe extern "C" fn(
                    u32,
                    u32,
                    EventHotKeyId,
                    EventTargetRef,
                    u32,
                    *mut EventHotKeyRef,
                ) -> OsStatus>(b"RegisterEventHotKey\0")
                .ok()?;
            let unregister_event_hot_key = *lib
                .get::<unsafe extern "C" fn(EventHotKeyRef) -> OsStatus>(
                    b"UnregisterEventHotKey\0",
                )
                .ok()?;
            let get_event_parameter = *lib
                .get::<unsafe extern "C" fn(
                    EventRef,
                    u32,
                    u32,
                    *mut u32,
                    c_ulong,
                    *mut c_ulong,
                    *mut c_void,
                ) -> OsStatus>(b"GetEventParameter\0")
                .ok()?;
            std::mem::forget(lib);
            Some(Carbon {
                get_application_event_target,
                install_event_handler,
                remove_event_handler,
                register_event_hot_key,
                unregister_event_hot_key,
                get_event_parameter,
            })
        })
        .as_ref()
}

/// Carbon event handler invoked on the main thread during AppKit dispatch; forwards matching
/// presses into the boxed [`HotkeySink`] `user_data`.
unsafe extern "C" fn hot_key_handler(
    _call: EventHandlerCallRef,
    event: EventRef,
    user_data: *mut c_void,
) -> OsStatus {
    let Some(carbon) = carbon() else {
        return EVENT_NOT_HANDLED_ERR;
    };
    if user_data.is_null() {
        return EVENT_NOT_HANDLED_ERR;
    }
    let mut hot_key = EventHotKeyId {
        signature: 0,
        id: 0,
    };
    let status = unsafe {
        (carbon.get_event_parameter)(
            event,
            K_EVENT_PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOT_KEY_ID,
            core::ptr::null_mut(),
            core::mem::size_of::<EventHotKeyId>() as c_ulong,
            core::ptr::null_mut(),
            (&mut hot_key as *mut EventHotKeyId).cast::<c_void>(),
        )
    };
    if status != NO_ERR || hot_key.signature != SIGNATURE {
        return EVENT_NOT_HANDLED_ERR;
    }
    // SAFETY: `user_data` is the `Box<HotkeySink>` the backend leaked in
    // `ensure_handler` and frees only after `RemoveEventHandler`, both on
    // this (main) thread - so it is alive whenever this handler runs.
    let sink = unsafe { &*(user_data as *const HotkeySink) };
    sink.fired(GlobalHotkeyId { id: hot_key.id });
    NO_ERR
}

/// Resolves the macOS virtual keycode (`kVK_*`) for `key` under the active keyboard layout.
fn keycode_of(key: azul_core::window::VirtualKeyCode) -> Option<u32> {
    (0u16..0x80)
        .find(|code| {
            crate::desktop::shell2::macos::keyboard_layout::virtual_key_for_keycode(*code)
                == Some(key)
        })
        .map(u32::from)
}

fn carbon_modifiers(hotkey: &GlobalHotkey) -> u32 {
    let m = hotkey.modifiers;
    let mut bits = 0;
    if m.meta {
        bits |= CMD_KEY;
    }
    if m.shift {
        bits |= SHIFT_KEY;
    }
    if m.alt {
        bits |= OPTION_KEY;
    }
    if m.ctrl {
        bits |= CONTROL_KEY;
    }
    bits
}

/// Is Carbon loadable? No side effect beyond the (cached) dlopen.
pub(super) fn probe() -> Result<(), String> {
    if carbon().is_some() {
        Ok(())
    } else {
        Err(String::from(
            "HIToolbox (Carbon.framework) could not be loaded, so RegisterEventHotKey is missing",
        ))
    }
}

/// One app's Carbon hot keys.
///
/// Pointers are kept as `usize` so the backend is `Send` (the manager is
/// shared as `Arc<Mutex<..>>`); every Carbon call happens on the main thread.
pub(super) struct CarbonBackend {
    sink: HotkeySink,
    /// The live `EventHotKeyRef`s, by OS id.
    hot_keys: BTreeMap<u32, usize>,
    /// The installed handler and its `Box<HotkeySink>` user data, once the
    /// first hot key needed them.
    handler: Option<(usize, usize)>,
}

impl CarbonBackend {
    pub(super) fn new(sink: HotkeySink) -> Self {
        Self {
            sink,
            hot_keys: BTreeMap::new(),
            handler: None,
        }
    }

    /// Install the handler on the application event target, once per
    /// backend. `Err` when Carbon refused - then no hot key could ever be
    /// delivered.
    fn ensure_handler(&mut self, carbon: &Carbon) -> Result<(), GlobalHotkeyError> {
        if self.handler.is_some() {
            return Ok(());
        }
        let spec = EventTypeSpec {
            event_class: K_EVENT_CLASS_KEYBOARD,
            event_kind: K_EVENT_HOT_KEY_PRESSED,
        };
        let user_data = Box::into_raw(Box::new(self.sink.clone()));
        let mut handler_ref: EventHandlerRef = core::ptr::null_mut();
        let status = unsafe {
            (carbon.install_event_handler)(
                (carbon.get_application_event_target)(),
                hot_key_handler,
                1,
                &spec,
                user_data.cast::<c_void>(),
                &mut handler_ref,
            )
        };
        if status != NO_ERR {
            // SAFETY: Carbon refused, so nothing else holds the pointer.
            drop(unsafe { Box::from_raw(user_data) });
            return Err(GlobalHotkeyError::Platform(
                format!("InstallEventHandler failed (OSStatus {status})").into(),
            ));
        }
        self.handler = Some((handler_ref as usize, user_data as usize));
        Ok(())
    }
}

impl GlobalHotkeyBackend for CarbonBackend {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&self) -> Result<(), String> {
        probe()
    }

    fn register(
        &mut self,
        os_id: GlobalHotkeyId,
        hotkey: &GlobalHotkey,
        _description: &str,
    ) -> Result<BackendGrant, GlobalHotkeyError> {
        let Some(carbon) = carbon() else {
            return Err(GlobalHotkeyError::Unavailable(
                "HIToolbox (Carbon.framework) could not be loaded".into(),
            ));
        };
        let Some(keycode) = keycode_of(hotkey.key) else {
            return Err(GlobalHotkeyError::KeyNotMappable);
        };
        self.ensure_handler(carbon)?;
        let mut hot_key_ref: EventHotKeyRef = core::ptr::null_mut();
        let status = unsafe {
            (carbon.register_event_hot_key)(
                keycode,
                carbon_modifiers(hotkey),
                EventHotKeyId {
                    signature: SIGNATURE,
                    id: os_id.id,
                },
                (carbon.get_application_event_target)(),
                K_EVENT_HOT_KEY_EXCLUSIVE,
                &mut hot_key_ref,
            )
        };
        match status {
            NO_ERR if !hot_key_ref.is_null() => {
                self.hot_keys.insert(os_id.id, hot_key_ref as usize);
                Ok(BackendGrant::Active)
            }
            EVENT_HOT_KEY_EXISTS_ERR => Err(GlobalHotkeyError::TakenByAnotherApp),
            EVENT_HOT_KEY_INVALID_ERR => Err(GlobalHotkeyError::KeyNotMappable),
            other => Err(GlobalHotkeyError::Platform(
                format!("RegisterEventHotKey failed (OSStatus {other})").into(),
            )),
        }
    }

    fn unregister(&mut self, os_id: GlobalHotkeyId) {
        let hot_key_ref = self.hot_keys.remove(&os_id.id);
        if let (Some(carbon), Some(hot_key_ref)) = (carbon(), hot_key_ref) {
            unsafe {
                let _ = (carbon.unregister_event_hot_key)(hot_key_ref as EventHotKeyRef);
            }
        }
    }

    // `poll` / `needs_loop_polling`: the defaults. The hot key is an NSEvent,
    // so it wakes the run loop by itself, and AppKit's dispatch runs the
    // handler.
}

impl Drop for CarbonBackend {
    /// Unregisters all hotkeys and removes the Carbon event handler so no callbacks outlive the manager.
    fn drop(&mut self) {
        let Some(carbon) = carbon() else {
            return;
        };
        for (_, hot_key_ref) in core::mem::take(&mut self.hot_keys) {
            unsafe {
                let _ = (carbon.unregister_event_hot_key)(hot_key_ref as EventHotKeyRef);
            }
        }
        if let Some((handler_ref, user_data)) = self.handler.take() {
            unsafe {
                let _ = (carbon.remove_event_handler)(handler_ref as EventHandlerRef);
                // SAFETY: the handler is removed, so nothing reads the box
                // any more; it came from `Box::into_raw` in `ensure_handler`.
                drop(Box::from_raw(user_data as *mut HotkeySink));
            }
        }
    }
}
