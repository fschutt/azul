//! iOS stubs for macOS-only `SystemConfiguration` symbols referenced by dependencies (`n0-dns-resolver`, `netdev`).
//!
//! iOS marks `SCDynamicStore*` and `SCNetwork*`/`SCPreferences*` `API_UNAVAILABLE(ios)`, so linking them
//! directly fails `scripts/ci/ios_symbol_gate.py`. Defining these 23 symbols here keeps them local to the
//! archive with safe no-op behavior: NULL for missing store/interface lookups, empty CFString/CFArray where
//! Rust bindings require non-null objects, and `kCFNull` for `const CFStringRef` globals (since
//! `system-configuration` releases `kSCDynamicStoreUseSessionKeys` under the CREATE rule).
//!
//! Compiled for iOS and iOS Simulator only, excluding Mac Catalyst (`target_abi = "macabi"`).

#![allow(non_snake_case, non_upper_case_globals)]

use std::{
    ffi::{c_char, c_void},
    ptr::{addr_of, addr_of_mut, null},
};

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    /// The immortal `CFNull` singleton.
    static kCFNull: *const c_void;
    /// The callbacks of an array of CF objects (only its address is used).
    static kCFTypeArrayCallBacks: [u8; 1];
    fn CFArrayCreate(
        allocator: *const c_void,
        values: *const *const c_void,
        count: isize,
        callbacks: *const c_void,
    ) -> *const c_void;
    fn CFStringCreateWithCString(allocator: *const c_void, c_str: *const c_char, encoding: u32) -> *const c_void;
}

/// `kCFStringEncodingUTF8`.
const UTF8: u32 = 0x0800_0100;

/// Empty key string for missing store lookups (Rust key-builder bindings disallow null).
fn empty_string() -> *const c_void {
    // SAFETY: a null allocator selects the default allocator; the string literal is NUL-terminated UTF-8.
    unsafe { CFStringCreateWithCString(null(), c"".as_ptr(), UTF8) }
}

// Stubbed C entry points

/// `SCDynamicStoreCreate`: no store can be opened here.
#[no_mangle]
pub extern "C" fn SCDynamicStoreCreate(
    _allocator: *const c_void,
    _name: *const c_void,
    _callout: *const c_void,
    _context: *mut c_void,
) -> *const c_void {
    null()
}

/// `SCDynamicStoreCreateWithOptions`: no store can be opened here (`n0-dns-resolver` then uses public resolvers).
#[no_mangle]
pub extern "C" fn SCDynamicStoreCreateWithOptions(
    _allocator: *const c_void,
    _name: *const c_void,
    _options: *const c_void,
    _callout: *const c_void,
    _context: *mut c_void,
) -> *const c_void {
    null()
}

/// `SCDynamicStoreCopyValue`: returns null (no stored value).
#[no_mangle]
pub extern "C" fn SCDynamicStoreCopyValue(_store: *const c_void, _key: *const c_void) -> *const c_void {
    null()
}

/// `SCDynamicStoreKeyCreateNetworkGlobalEntity`: returns an empty string (bindings disallow null).
#[no_mangle]
pub extern "C" fn SCDynamicStoreKeyCreateNetworkGlobalEntity(
    _allocator: *const c_void,
    _domain: *const c_void,
    _entity: *const c_void,
) -> *const c_void {
    empty_string()
}

/// `SCDynamicStoreKeyCreateNetworkServiceEntity`: returns an empty string (bindings disallow null).
#[no_mangle]
pub extern "C" fn SCDynamicStoreKeyCreateNetworkServiceEntity(
    _allocator: *const c_void,
    _domain: *const c_void,
    _service_id: *const c_void,
    _entity: *const c_void,
) -> *const c_void {
    empty_string()
}

/// `SCNetworkInterfaceCopyAll`: returns an empty array (bindings disallow null).
#[no_mangle]
pub extern "C" fn SCNetworkInterfaceCopyAll() -> *const c_void {
    // SAFETY: zero values, the callbacks of a CF array; the result is owned by the caller (the create rule).
    unsafe { CFArrayCreate(null(), null(), 0, addr_of!(kCFTypeArrayCallBacks).cast()) }
}

/// `SCNetworkInterfaceGetBSDName`: no interface, no name.
#[no_mangle]
pub extern "C" fn SCNetworkInterfaceGetBSDName(_interface: *const c_void) -> *const c_void {
    null()
}

/// `SCNetworkInterfaceGetInterfaceType`: no interface, no type.
#[no_mangle]
pub extern "C" fn SCNetworkInterfaceGetInterfaceType(_interface: *const c_void) -> *const c_void {
    null()
}

/// `SCNetworkInterfaceGetLocalizedDisplayName`: no interface, no name.
#[no_mangle]
pub extern "C" fn SCNetworkInterfaceGetLocalizedDisplayName(_interface: *const c_void) -> *const c_void {
    null()
}

/// `SCNetworkProtocolGetConfiguration`: no protocol, no configuration.
#[no_mangle]
pub extern "C" fn SCNetworkProtocolGetConfiguration(_protocol: *const c_void) -> *const c_void {
    null()
}

/// `SCNetworkServiceCopyAll`: no preferences, no services.
#[no_mangle]
pub extern "C" fn SCNetworkServiceCopyAll(_prefs: *const c_void) -> *const c_void {
    null()
}

/// `SCNetworkServiceCopyProtocol`: no service, no protocol.
#[no_mangle]
pub extern "C" fn SCNetworkServiceCopyProtocol(_service: *const c_void, _protocol_type: *const c_void) -> *const c_void {
    null()
}

/// `SCNetworkServiceGetInterface`: no service, no interface.
#[no_mangle]
pub extern "C" fn SCNetworkServiceGetInterface(_service: *const c_void) -> *const c_void {
    null()
}

/// `SCNetworkServiceGetName`: no service, no name.
#[no_mangle]
pub extern "C" fn SCNetworkServiceGetName(_service: *const c_void) -> *const c_void {
    null()
}

/// `SCPreferencesCreate`: the network preferences cannot be opened here.
#[no_mangle]
pub extern "C" fn SCPreferencesCreate(_allocator: *const c_void, _name: *const c_void, _prefs_id: *const c_void) -> *const c_void {
    null()
}

// Constant CFStringRef globals

/// Defines the constants (`const CFStringRef` of the framework) and the function that fills them.
macro_rules! constants {
    ($($name:ident),+ $(,)?) => {
        $(
            #[no_mangle]
            pub static mut $name: *const c_void = null();
        )+

        /// Runs before `main`: every constant holds `kCFNull` (see the module documentation).
        extern "C" fn fill_constants() {
            // SAFETY: the dynamic loader runs this at image load after CoreFoundation initialization and before any
            // app thread exists; `kCFNull` is a pointer-sized CoreFoundation constant, and these statics are only written here.
            unsafe {
                let null_object = kCFNull;
                $( addr_of_mut!($name).write(null_object); )+
            }
        }
    };
}

constants!(
    kSCDynamicStoreDomainState,
    kSCDynamicStorePropNetPrimaryService,
    kSCDynamicStoreUseSessionKeys,
    kSCEntNetDNS,
    kSCEntNetIPv4,
    kSCNetworkProtocolTypeIPv4,
    kSCNetworkProtocolTypeIPv6,
    kSCPropNetDNSServerAddresses,
);

/// The loader's list of initialisers of this image (`S_MOD_INIT_FUNC_POINTERS`).
#[used]
#[link_section = "__DATA,__mod_init_func"]
static FILL_CONSTANTS: extern "C" fn() = fill_constants;
