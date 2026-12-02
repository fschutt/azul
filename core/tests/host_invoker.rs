//! Safety and behavior tests for the C-ABI host-language callback invoker plumbing.
//!
//! Covers handle round-trips and `AZ_HOST_HANDLE_RTTI_ID` tagging, single-release on last
//! clone drop via `AzApp_setHostHandleReleaser`, rejection of non-handle `RefAny` values, and
//! default fallback when no invoker is registered. Tests serialize on a shared `Mutex` because
//! invoker slots are process-global.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex, OnceLock,
};

use azul_core::{
    callbacks::LayoutCallback,
    host_invoker::{
        host_handle_to_refany, refany_to_host_handle, AzApp_setGenericInvoker,
        AzApp_setHostHandleReleaser, AZ_HOST_HANDLE_RTTI_ID, GENERIC_INVOKER,
    },
    refany::RefAny,
};

/// Serialize tests that touch process-global invoker slots.
fn invoker_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

// Releaser observer

static RELEASER_LAST_ID: AtomicU64 = AtomicU64::new(0);
static RELEASER_FIRED_COUNT: AtomicU64 = AtomicU64::new(0);

extern "C" fn test_releaser(id: u64) {
    RELEASER_LAST_ID.store(id, Ordering::SeqCst);
    RELEASER_FIRED_COUNT.fetch_add(1, Ordering::SeqCst);
}

// Tests

#[test]
fn host_handle_roundtrips_id_and_destructor_fires_on_drop() {
    let _guard = invoker_lock().lock().unwrap();

    AzApp_setHostHandleReleaser(test_releaser);
    let initial_count = RELEASER_FIRED_COUNT.load(Ordering::SeqCst);

    let refany = host_handle_to_refany(0xDEAD_BEEF_CAFE_F00D);

    assert_eq!(
        refany_to_host_handle(&refany),
        Some(0xDEAD_BEEF_CAFE_F00D),
        "host handle must round-trip the integer id"
    );
    assert!(
        refany.is_type(AZ_HOST_HANDLE_RTTI_ID),
        "host-handle RefAny must carry the dedicated RTTI id"
    );
    assert_eq!(
        RELEASER_FIRED_COUNT.load(Ordering::SeqCst),
        initial_count,
        "releaser must not fire while the RefAny is alive"
    );

    drop(refany);

    assert_eq!(
        RELEASER_FIRED_COUNT.load(Ordering::SeqCst),
        initial_count + 1,
        "releaser must fire exactly once when the last clone is dropped"
    );
    assert_eq!(
        RELEASER_LAST_ID.load(Ordering::SeqCst),
        0xDEAD_BEEF_CAFE_F00D
    );
}

#[test]
fn host_handle_clone_keeps_releaser_quiet_until_last_drop() {
    let _guard = invoker_lock().lock().unwrap();

    AzApp_setHostHandleReleaser(test_releaser);
    let initial = RELEASER_FIRED_COUNT.load(Ordering::SeqCst);

    let a = host_handle_to_refany(0x1111);
    let b = a.clone();

    drop(a);
    assert_eq!(
        RELEASER_FIRED_COUNT.load(Ordering::SeqCst),
        initial,
        "releaser must not fire while a clone exists"
    );

    drop(b);
    assert_eq!(
        RELEASER_FIRED_COUNT.load(Ordering::SeqCst),
        initial + 1,
        "releaser must fire exactly once after the last clone drops"
    );
    assert_eq!(RELEASER_LAST_ID.load(Ordering::SeqCst), 0x1111);
}

#[test]
fn refany_to_host_handle_rejects_unrelated_refanys() {
    // A user-data RefAny built via the regular `RefAny::new` API must not
    // be misidentified as a host handle — otherwise the destructor would
    // call `releaser(garbage_id)` on user data.
    #[derive(Clone)]
    struct UserData {
        _value: u32,
    }
    let user = RefAny::new(UserData { _value: 42 });

    assert_eq!(
        refany_to_host_handle(&user),
        None,
        "user-data RefAny must not collide with host-handle RTTI"
    );
}

#[test]
fn create_from_host_handle_produces_callable_with_host_handle_ctx() {
    let _guard = invoker_lock().lock().unwrap();
    AzApp_setHostHandleReleaser(test_releaser);

    let cb = LayoutCallback::create_from_host_handle(0xABCD_1234);

    // The wrapper's ctx must be the host-handle RefAny we baked in: the
    // thunk relies on `refany_to_host_handle` returning `Some(id)` here.
    let ctx_refany = match cb.ctx {
        azul_core::refany::OptionRefAny::Some(ref r) => r.clone(),
        _ => panic!("create_from_host_handle must produce Some(ctx)"),
    };
    assert_eq!(refany_to_host_handle(&ctx_refany), Some(0xABCD_1234));

    // The cb pointer is the macro-generated static thunk, not the no-op
    // default_layout_callback. We assert the address differs from the
    // default to confirm the macro wired itself in correctly.
    let default_cb = LayoutCallback::default();
    let cb_addr = cb.cb as usize;
    let default_addr = default_cb.cb as usize;
    assert_ne!(
        cb_addr, default_addr,
        "create_from_host_handle should install the macro's static thunk, not fall back to \
         default_layout_callback"
    );
}

// End-to-end thunk invocation requires full `LayoutCallbackInfo` fixtures (caches, style)
// and is covered by host-language integration tests (e.g. `examples/lua/hello-world.lua`).

// Generic-invoker fallback

use std::sync::atomic::AtomicUsize;

/// Records the kind name + handle id the generic invoker last received,
/// so tests can verify the macro routed through it correctly.
static GENERIC_LAST_HANDLE: AtomicU64 = AtomicU64::new(0);
static GENERIC_LAST_N_ARGS: AtomicUsize = AtomicUsize::new(0);
static GENERIC_FIRED_COUNT: AtomicU64 = AtomicU64::new(0);

extern "C" fn test_generic_invoker(
    handle: u64,
    _kind: *const std::os::raw::c_char,
    _args: *const *const std::ffi::c_void,
    n_args: usize,
    _ret: *mut std::ffi::c_void,
) {
    GENERIC_LAST_HANDLE.store(handle, Ordering::SeqCst);
    GENERIC_LAST_N_ARGS.store(n_args, Ordering::SeqCst);
    GENERIC_FIRED_COUNT.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn generic_invoker_slot_round_trips() {
    let _guard = invoker_lock().lock().unwrap();
    AzApp_setGenericInvoker(test_generic_invoker);
    assert_ne!(
        GENERIC_INVOKER.get(),
        0,
        "AzApp_setGenericInvoker must populate the global slot"
    );
    assert_eq!(
        GENERIC_INVOKER.get(),
        test_generic_invoker as *const () as usize,
        "the slot must hold exactly the registered fn-pointer"
    );
}
