//! Host-language callback invoker registry for managed FFI bindings.
//!
//! Bindings that cannot emit C-ABI trampolines for by-value aggregate arguments register
//! static-thunk handle releasers ([`AzApp_setHostHandleReleaser`]) and either per-kind invokers
//! via [`crate::impl_managed_callback!`] or a fallback [`AzApp_setGenericInvoker`]. Host
//! callables are carried as opaque `u64` handle IDs inside [`RefAny`] and released on drop.

use core::{
    ffi::c_void,
    sync::atomic::{AtomicUsize, Ordering},
};

use azul_css::AzString;

use crate::refany::RefAny;

/// RTTI id stamped into every `RefAny` created via [`host_handle_to_refany`].
///
/// Hosts must not reuse this id for their own user-data `RefAnys`, otherwise
/// `refany_to_host_handle` would mis-identify their data as a host handle
/// and the destructor would call the registered releaser with a bogus id.
/// The high 32 bits are reserved for azul-internal RTTI ids; the low 32
/// spell `'H','S','T','H'` so the value reads `0xA20A_4853_5448_5F44`.
pub const AZ_HOST_HANDLE_RTTI_ID: u64 = 0xA20A_4853_5448_5F44;

/// Heap payload stored inside the [`RefAny`] returned by [`host_handle_to_refany`],
/// holding the opaque host-language ID for the callable stored on the host side.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct HostHandlePayload {
    pub id: u64,
}

/// A single atomic-pointer slot for one registered host-side function
/// pointer.
///
/// `0` means "not registered"; the static thunks bail out (returning
/// the kind's default value) when they see an unregistered slot rather than
/// transmuting `0` into a fn pointer and crashing.
#[repr(C)]
#[derive(Debug)]
pub struct InvokerSlot {
    fn_ptr: AtomicUsize,
}

impl InvokerSlot {
    /// Create an empty slot. `const` so it can be used to declare `static`
    /// per-kind slots in `impl_managed_callback!` expansions.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            fn_ptr: AtomicUsize::new(0),
        }
    }

    /// Replace the registered function pointer.
    ///
    /// `SeqCst` because the slot is read on every callback fire and we
    /// don't want any stale-pointer windows after the host swaps invokers
    /// (rare but legal, e.g. unloading a Lua module that registered).
    pub fn set(&self, ptr: usize) {
        self.fn_ptr.store(ptr, Ordering::SeqCst);
    }

    /// Read the current function pointer; `0` if unregistered.
    pub fn get(&self) -> usize {
        self.fn_ptr.load(Ordering::SeqCst)
    }
}

impl Default for InvokerSlot {
    fn default() -> Self {
        Self::new()
    }
}

/// Process-global slot for the host's "drop a handle id" callback. Set via
/// [`AzApp_setHostHandleReleaser`]. Read by [`host_handle_destructor`]
/// when a host-handle [`RefAny`]'s last clone drops.
///
/// Process-wide because the C ABI forces it: the host registers one function pointer through an
/// `extern "C"` entry point, and the destructor stamped into a `RefAny` has no argument to find it by.
pub static HOST_HANDLE_RELEASER: InvokerSlot = InvokerSlot::new();

/// Process-global slot for the host's *generic* invoker.
///
/// Set via [`AzApp_setGenericInvoker`]. Used as a fallback in macro-generated
/// per-kind thunks when the per-kind invoker is not registered, and as
/// the **only** dispatch path for user-defined custom callback kinds in
/// libffi-restricted hosts (Lua, PHP, koffi, ...) that cannot easily ship
/// an upstream `impl_managed_callback!` invocation.
///
/// Signature on the host side:
///
/// ```c
/// typedef void (*AzGenericInvoker)(
///     uint64_t           handle,    /* host-handle id from the RefAny ctx */
///     const char*        kind,      /* null-terminated wrapper name */
///     const void* const* args,      /* array of pointers, one per arg, in declared order */
///     size_t             n_args,    /* args[] length */
///     void*              ret        /* where to write the return value (kind-specific size) */
/// );
/// extern void AzApp_setGenericInvoker(AzGenericInvoker);
/// ```
///
/// The `args` array carries pointers into the framework's by-value frame;
/// host code must not retain them past the call. The host dispatches from the `kind` string
/// (matching the wrapper struct name, e.g. `"Callback"`, `"LayoutCallback"`,
/// `"ButtonOnClickCallback"`).
///
/// Process-wide because the C ABI forces it (see [`HOST_HANDLE_RELEASER`]).
pub static GENERIC_INVOKER: InvokerSlot = InvokerSlot::new();

/// Type alias for the generic invoker callable. Hosts cast a libffi
/// closure to this signature once at module load.
pub type AzGenericInvoker = extern "C" fn(
    handle: u64,
    kind: *const core::ffi::c_char,
    args: *const *const c_void,
    n_args: usize,
    ret: *mut c_void,
);

/// Register the generic invoker for user-defined custom callback kinds
/// or as a fallback for per-kind dispatch. Called once at module load;
/// subsequent registrations replace the previous slot.
///
/// Safety: `invoker` must remain a valid [`AzGenericInvoker`] function
/// pointer for the lifetime of any callback dispatched through it
/// (typically the whole process).
#[no_mangle]
pub extern "C" fn AzApp_setGenericInvoker(invoker: AzGenericInvoker) {
    GENERIC_INVOKER.set(invoker as usize);
}

/// Register the host-language releaser. Hosts call this once at module
/// load time; subsequent registrations replace the previous slot.
///
/// `releaser` will be invoked as `releaser(id)` whenever a host-handle
/// `RefAny` (the kind built by [`host_handle_to_refany`]) drops its last
/// reference so the host can remove `id` from its `id -> callable` table.
///
/// Safety: `releaser` must remain a valid `extern "C" fn(u64)` for the lifetime
/// of any live host-handle [`RefAny`] (typically the whole process). Passing a
/// function pointer that becomes invalid (e.g., from an unloaded library) without
/// re-registering will crash on the next collection.
#[no_mangle]
pub extern "C" fn AzApp_setHostHandleReleaser(releaser: extern "C" fn(u64)) {
    HOST_HANDLE_RELEASER.set(releaser as usize);
}

/// Destructor stamped into every host-handle [`RefAny`]. Reads the payload's
/// `id` and forwards it to the registered releaser; if no releaser has been
/// registered (e.g., host hasn't initialized yet, or this is a release-build
/// dll loaded by a non-managed-FFI consumer) the destructor is a no-op so
/// the C side doesn't crash.
extern "C" fn host_handle_destructor(ptr: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: the destructor only runs for RefAnys built via
    // host_handle_to_refany, whose payload type is HostHandlePayload.
    let payload = unsafe { &*(ptr as *const HostHandlePayload) };

    let releaser_addr = HOST_HANDLE_RELEASER.get();
    if releaser_addr == 0 {
        return;
    }
    // SAFETY: HOST_HANDLE_RELEASER only ever holds a value that came from
    // `releaser as usize` in `AzApp_setHostHandleReleaser`, where `releaser`
    // is an `extern "C" fn(u64)`.
    let releaser: extern "C" fn(u64) = unsafe { core::mem::transmute(releaser_addr) };
    // Catch panics because this `extern "C"` destructor invokes arbitrary host code
    // (often via libffi) and unwinding across FFI is UB (`no_std` uses `panic = "abort"`).
    #[cfg(feature = "std")]
    {
        drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || releaser(payload.id),
        )));
    }
    #[cfg(not(feature = "std"))]
    {
        releaser(payload.id);
    }
}

/// Wrap a host-language `u64` handle in a [`RefAny`] suitable for storing
/// in a callback wrapper's `ctx` field.
///
/// The returned `RefAny`'s destructor calls back through the registered
/// host releaser when the last clone is dropped, giving the host an
/// opportunity to release whatever its `id` was keying.
pub fn host_handle_to_refany(id: u64) -> RefAny {
    let payload = HostHandlePayload { id };
    let type_name: AzString = "AzHostHandle".into();
    RefAny::new_c(
        &raw const payload as *const c_void,
        size_of::<HostHandlePayload>(),
        align_of::<HostHandlePayload>(),
        AZ_HOST_HANDLE_RTTI_ID,
        type_name,
        host_handle_destructor,
        0,
        0,
    )
}

/// Read the host-language id back out of a [`RefAny`] previously created
/// via [`host_handle_to_refany`].
///
/// Returns `None` for any other `RefAny`, so
/// a static thunk that mistakenly receives a non-host-handle ctx falls
/// back to the kind's default value rather than reading random bytes.
#[must_use]
pub fn refany_to_host_handle(refany: &RefAny) -> Option<u64> {
    if !refany.is_type(AZ_HOST_HANDLE_RTTI_ID) {
        return None;
    }
    let ptr = refany.get_data_ptr() as *const HostHandlePayload;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: type-id check above guarantees the payload was a HostHandlePayload.
    Some(unsafe { (*ptr).id })
}

/// C-ABI: build a [`RefAny`] wrapping a host-language id.
///
/// Shares the same releaser mechanism as callbacks for user-data lifetime tracking:
/// the destructor fires the releaser registered via [`AzApp_setHostHandleReleaser`]
/// once the last clone drops so the host can release its `id -> value` entry.
#[no_mangle]
pub extern "C" fn AzRefAny_newHostHandle(id: u64) -> RefAny {
    host_handle_to_refany(id)
}

/// C-ABI: read the host-language id from a [`RefAny`] previously built via
/// [`AzRefAny_newHostHandle`] (or any other host-handle constructor).
///
/// Returns `0` if `refany` is null or not a host handle. Host bindings must
/// reserve `0` as "no value" ([`host_handle_to_refany`] never produces `0`
/// when host id allocation starts at `1`).
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // SAFETY/FFI: `*const T` is the C-ABI signature; the fn
                                           // null-checks then derefs under the documented caller
                                           // contract (C guarantees a valid ptr/len). Marking it
                                           // `unsafe fn` would force unsafe blocks into the
                                           // generated dll bindings.
pub extern "C" fn AzRefAny_getHostHandle(refany: *const RefAny) -> u64 {
    if refany.is_null() {
        return 0;
    }
    // SAFETY: caller's responsibility per `*const` signature.
    let r = unsafe { &*refany };
    refany_to_host_handle(r).unwrap_or(0)
}

/// Implemented by every `info` type passed to a host-invoked callback kind
/// (`CallbackInfo`, `LayoutCallbackInfo`, `VirtualViewCallbackInfo`,
/// `ThreadSender`, ...).
///
/// [`install_host_ctx`](Self::install_host_ctx) exposes a wrapper's host context to
/// the per-kind thunk when engine or widget code invokes a user callback from inside
/// another handler whose own `info` carries a different context. Engine code must
/// invoke managed wrappers via `<Wrapper>::invoke`.
pub trait HostCtxCarrier {
    fn install_host_ctx(&mut self, ctx: &crate::refany::OptionRefAny);

    /// Writes down which call this info belongs to ([`Invocation::number`]). An info that points at
    /// the engine's stack asks [`ensure_call_runs`] before each read through the pointer: the info is
    /// `Copy`, so an app can keep one and ask it after the callback has returned. An info that points
    /// at no stack needs no number and keeps this empty body.
    fn set_call_number(&mut self, _call: u64) {}

    /// The words of the window this callback runs for ([`CallbackWords`]): the info
    /// of a callback that has a window says them, any other says none. `<Wrapper>::invoke`
    /// asks for them before it calls the callback, so [`running_words`] has them for the
    /// whole call.
    fn words(&self) -> Option<CallbackWords> {
        None
    }
}

/// What the window of a running callback says its words with: its language and its Fluent
/// localizer.
///
/// A callback is no layout pass, so nothing hands it these. They are set for it, by
/// `<Wrapper>::invoke` (the one way the engine calls a callback), from the window the callback
/// belongs to: a callback says the words of its own window whatever thread it runs on, however
/// long ago a layout pass ran, and whichever window laid out last.
#[derive(Debug, Clone)]
pub struct CallbackWords {
    /// The window's language as a BCP 47 tag (`de-DE`): the app's `set_locale` choice, else the
    /// system's.
    pub locale: AzString,
    /// The window's Fluent localizer, `azul_layout::fluent::FluentLocalizerHandle` (opaque to
    /// `azul-core`); `None` when the app registered no translations.
    pub localizer: Option<alloc::sync::Arc<dyn core::any::Any + Send + Sync>>,
}

/// Return type of a host-invoked callback kind, written by the host via an
/// out-pointer without dropping prior contents.
///
/// The thunk pre-fills `out` with a non-owning sentinel ([`unwritten`](Self::unwritten))
/// so host writes never leak memory; the kind's own fallback (`default_ret`) is built
/// only if the host is absent, panics, or leaves `out` [`is_unwritten`](Self::is_unwritten).
pub trait HostOut: Sized {
    /// Sentinel written into `out` before invoking the host; must be non-owning.
    fn unwritten() -> Self;
    /// Returns `true` if `out` still holds the [`unwritten`](Self::unwritten) sentinel,
    /// causing the thunk to return the kind's fallback without dropping `out`.
    fn is_unwritten(&self) -> bool {
        false
    }
}

impl HostOut for () {
    fn unwritten() -> Self {}
}

impl HostOut for crate::callbacks::Update {
    fn unwritten() -> Self {
        Self::DoNothing
    }
}

impl HostOut for crate::callbacks::TimerCallbackReturn {
    /// A timer whose host never answers stops rather than firing forever.
    fn unwritten() -> Self {
        Self::terminate_unchanged()
    }
}

impl HostOut for crate::callbacks::VirtualViewReturn {
    fn unwritten() -> Self {
        Self::default()
    }
}

impl HostOut for crate::dom::Dom {
    /// Built from `const` empty slices: owns no heap memory.
    fn unwritten() -> Self {
        Self::create_body()
    }
}

impl HostOut for crate::geom::LogicalRect {
    /// A NaN origin: no host answers with one.
    fn unwritten() -> Self {
        Self::new(
            crate::geom::LogicalPosition::new(f32::NAN, f32::NAN),
            crate::geom::LogicalSize::zero(),
        )
    }
    fn is_unwritten(&self) -> bool {
        self.origin.x.is_nan()
    }
}

impl HostOut for crate::geom::LogicalRectVec {
    /// Empty: an unallocated vector.
    fn unwritten() -> Self {
        Self::from_const_slice(&[])
    }
    fn is_unwritten(&self) -> bool {
        self.is_empty()
    }
}

impl HostOut for AzString {
    fn unwritten() -> Self {
        Self::from_const_str("")
    }
}

impl HostOut for RefAny {
    /// Non-owning sentinel: a null `RefCount` never accesses memory on drop.
    fn unwritten() -> Self {
        Self {
            sharing_info: crate::refany::RefCount {
                ptr: core::ptr::null(),
                run_destructor: false,
            },
            instance_id: 0,
        }
    }
    fn is_unwritten(&self) -> bool {
        self.sharing_info.ptr.is_null()
    }
}

impl HostOut for crate::resources::ImageRef {
    /// Non-owning sentinel, never dropped (`ImageRef`'s drop dereferences
    /// `copies`).
    fn unwritten() -> Self {
        Self {
            data: core::ptr::null(),
            copies: core::ptr::null(),
            id: 0,
            run_destructor: false,
        }
    }
    fn is_unwritten(&self) -> bool {
        self.data.is_null()
    }
}

impl HostOut for crate::db::DbValue {
    fn unwritten() -> Self {
        Self::Null
    }
}

impl HostOut for crate::events::CustomE2eOpResult {
    /// "Not my op", with a static empty payload.
    fn unwritten() -> Self {
        Self::default()
    }
}

// Thread-local invocation slot for callback kinds whose arguments carry no context.

/// The data argument of a callback kind: a `RefAny` by value (every kind but
/// one) or `&mut RefAny` (`MarginBoxCallback`). Either way the host invoker
/// receives a pointer to the `RefAny` itself.
pub trait DataArg {
    fn data_ptr(&self) -> *const RefAny;
}

impl DataArg for RefAny {
    fn data_ptr(&self) -> *const RefAny {
        self
    }
}

impl DataArg for &mut RefAny {
    fn data_ptr(&self) -> *const RefAny {
        &raw const **self
    }
}

/// The callback running on this thread: the function, the wrapper's context, and the words of the window it runs for.
#[cfg(feature = "std")]
struct Running {
    callee: usize,
    ctx: crate::refany::OptionRefAny,
    words: Option<alloc::sync::Arc<CallbackWords>>,
}

#[cfg(feature = "std")]
std::thread_local! {
    /// The callback function libazul is invoking on this thread right now,
    /// with its wrapper's context and its window's words. Set by every
    /// macro-generated `<Wrapper>::invoke`, restored when that call returns.
    ///
    /// Thread-scoped because the callee is a bare C function pointer with the kind's own
    /// arguments (no context among them): the invocation is the one running on this thread.
    /// The words are scoped the same way, for the same reason: the callee says a word with a free
    /// function (`FluentLocalizerHandle::of_running_callback`), which has no argument to find its window by.
    static INVOCATION: core::cell::RefCell<Option<Running>> =
        const { core::cell::RefCell::new(None) };
    /// The numbers of the calls that run on this thread, the innermost last ([`ensure_call_runs`]).
    static RUNNING_CALLS: core::cell::RefCell<alloc::vec::Vec<u64>> =
        const { core::cell::RefCell::new(alloc::vec::Vec::new()) };
}

/// The number of the next call. A number is never used twice, so an info kept from one call is not
/// taken for the info of a later one. 0 is no call.
#[cfg(feature = "std")]
static NEXT_CALL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);

/// Panics when the callback that an info was handed to has already returned (or runs on another
/// thread): what the info points at is gone, and a read would give foreign bytes.
///
/// `call` is the number the info got from [`HostCtxCarrier::set_call_number`]. 0 is an info that was
/// not handed to a callback yet: the engine that made it still holds what it points at.
///
/// # Panics
///
/// When the call `call` does not run on this thread.
#[inline]
pub fn ensure_call_runs(call: u64, info_type: &str) {
    #[cfg(feature = "std")]
    if call != 0 {
        let runs = RUNNING_CALLS
            .try_with(|calls| calls.borrow().contains(&call))
            .unwrap_or(false);
        assert!(
            runs,
            "a {info_type} was used after its callback had returned, or on another thread. It is \
             valid only inside the callback: read what you need there and keep that"
        );
    }
    #[cfg(not(feature = "std"))]
    {
        // drop: without std nothing counts the calls
        let _ = (call, info_type);
    }
}

/// Marks one callback invocation on this thread; dropping it restores the
/// invocation that was running before (callbacks nest).
#[must_use = "the invocation ends when this guard drops"]
#[derive(Debug)]
pub struct Invocation {
    #[cfg(feature = "std")]
    prev: Option<Running>,
    /// See [`Self::number`].
    number: u64,
}

impl Invocation {
    /// The number of this call, for [`HostCtxCarrier::set_call_number`]. 0 without `std`.
    #[must_use]
    pub const fn number(&self) -> u64 {
        self.number
    }
}

#[cfg(feature = "std")]
impl core::fmt::Debug for Running {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Running")
            .field("callee", &self.callee)
            .field("words", &self.words)
            .finish_non_exhaustive()
    }
}

/// Records that `callee` is being invoked, until the returned guard drops.
///
/// `callee` is the wrapper's `cb`, as a function address. The invocation has the wrapper's
/// `ctx` and the `words` of its window. A callback with no words of its own (its info has no
/// window, or it is a kind without an info) says the words of the callback it runs inside, if any.
pub fn enter_invocation(
    callee: usize,
    ctx: &crate::refany::OptionRefAny,
    words: Option<CallbackWords>,
) -> Invocation {
    #[cfg(feature = "std")]
    {
        let words = words.map(alloc::sync::Arc::new);
        let prev = INVOCATION
            .try_with(|s| {
                let mut slot = s.borrow_mut();
                let words = words.or_else(|| slot.as_ref().and_then(|r| r.words.clone()));
                slot.replace(Running {
                    callee,
                    ctx: ctx.clone(),
                    words,
                })
            })
            .ok()
            .flatten();
        let number = NEXT_CALL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        // drop: no list while the thread ends, and then no callback runs
        let _ = RUNNING_CALLS.try_with(|calls| calls.borrow_mut().push(number));
        Invocation { prev, number }
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = (callee, ctx, words);
        Invocation { number: 0 }
    }
}

/// Says `words` for what runs on this thread, until the returned guard drops.
///
/// This is for a call that is made without an info of a window. A `VirtualView` callback's info
/// has none, and the view is rendered on a scroll too, outside any pass of its window's `layout()`.
pub fn enter_words(words: CallbackWords) -> Invocation {
    enter_invocation(0, &crate::refany::OptionRefAny::None, Some(words))
}

impl Drop for Invocation {
    fn drop(&mut self) {
        #[cfg(feature = "std")]
        {
            let number = self.number;
            // drop: no list while the thread ends, so nothing to take out
            let _ = RUNNING_CALLS.try_with(|calls| {
                calls.borrow_mut().retain(|call| *call != number);
            });
            let prev = self.prev.take();
            // The replaced entry drops after the slot is released: dropping a
            // host handle calls the host's releaser, which may run a callback.
            let current = INVOCATION.try_with(|s| s.replace(prev)).ok().flatten();
            drop(current);
        }
    }
}

/// The context of the running invocation of `callee` on this thread, or
/// `None` when the innermost invocation is of another function (a callee
/// never sees a context that was not meant for it).
#[must_use]
pub fn invocation_ctx(callee: usize) -> crate::refany::OptionRefAny {
    #[cfg(feature = "std")]
    {
        INVOCATION
            .try_with(|s| match &*s.borrow() {
                Some(running) if running.callee == callee => running.ctx.clone(),
                _ => crate::refany::OptionRefAny::None,
            })
            .unwrap_or(crate::refany::OptionRefAny::None)
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = callee;
        crate::refany::OptionRefAny::None
    }
}

/// The words of the window the callback running on this thread belongs to, or `None` outside a
/// callback (a layout pass, a worker thread, a test) and in a callback whose info has no window.
#[must_use]
pub fn running_words() -> Option<alloc::sync::Arc<CallbackWords>> {
    #[cfg(feature = "std")]
    {
        INVOCATION
            .try_with(|s| s.borrow().as_ref().and_then(|r| r.words.clone()))
            .ok()
            .flatten()
    }
    #[cfg(not(feature = "std"))]
    {
        None
    }
}

/// C-ABI: the context of the wrapper whose callback `callee` libazul is
/// invoking on this thread right now.
///
/// A binding's C-ABI trampoline calls it with its own address to find the
/// closure it stands for, for the callback kinds whose arguments carry no
/// context (an info type without `get_ctx`).
#[no_mangle]
pub extern "C" fn AzApp_getInvocationCtx(callee: *const c_void) -> crate::refany::OptionRefAny {
    invocation_ctx(callee as usize)
}

/// Out-pointer twin of [`AzApp_getInvocationCtx`] for FFIs that cannot
/// receive a struct by value.
///
/// # Safety
///
/// `out` must be null or valid for writing one `OptionRefAny`.
#[no_mangle]
pub unsafe extern "C" fn AzApp_getInvocationCtxByref(
    callee: *const c_void,
    out: *mut crate::refany::OptionRefAny,
) {
    if !out.is_null() {
        unsafe { core::ptr::write(out, invocation_ctx(callee as usize)) };
    }
}

/// Macro that expands to the per-callback-kind boilerplate.
///
/// The boilerplate is a static thunk (compiled into libazul) that the framework calls with
/// by-value args, a `<Wrapper>::create_from_host_handle(u64)` constructor, an
/// `AzApp_set<Kind>Invoker` setter the host calls once at module load, and
/// `<Wrapper>::invoke`, the only way engine code may call the wrapper.
///
/// All identifiers are passed in explicitly so we don't need a proc-macro
/// dependency just to concatenate idents. `from_handle_byref_fn` (the
/// out-pointer twin `Az<Wrapper>_createFromHostHandleByref`) is required in
/// every form: every binding without struct-by-value support links it for
/// every kind.
///
/// The per-kind invoker receives the host handle, then every argument of the
/// callback by pointer in declared order, then an out-pointer for the return
/// value - the signature `managed_host_invoker::invoker_c_arg_list` declares
/// for every binding.
///
/// Where the thunk finds the host handle (the wrapper's context):
///
/// - `info_ty` forms: in an info argument that implements [`HostCtxCarrier`]
///   and has `get_ctx()`; `invoke` installs the wrapper's context there.
/// - the `ctx_field` form, for kinds none of whose arguments can carry a
///   context: in the invocation slot ([`invocation_ctx`]) `invoke` sets.
///
/// Every `invoke` also sets the invocation slot, so a binding's own C
/// trampoline can read the context of any kind through
/// [`AzApp_getInvocationCtx`]. The slot holds the words of the callback's window too
/// ([`HostCtxCarrier::words`], read through [`running_words`]), so the callback can say a word
/// without being handed its window.
///
/// `default_ret` is returned when the context is not a host handle, no
/// invoker is registered, the host panics, or it leaves `out` unwritten (see
/// [`HostOut`]). It is only built then, so it may own memory and may read the
/// callback's arguments (the fresh dataset of a merge, the current caret
/// rectangle): a missing host degrades to "no callback", not to garbage.
#[macro_export]
macro_rules! impl_managed_callback {
    // Form 1: `(RefAny, info) -> ret` - `Callback`, `LayoutCallback`,
    // `ButtonOnClickCallback` and most widget callbacks.
    (
        wrapper:        $wrapper:ty,
        info_ty:        $info_ty:ty,
        return_ty:      $ret:ty,
        default_ret:    $default:expr,
        invoker_static: $invoker_static:ident,
        invoker_ty:     $invoker_ty:ident,
        thunk_fn:       $thunk_fn:ident,
        setter_fn:      $setter_fn:ident,
        from_handle_fn: $from_handle_fn:ident,
        from_handle_byref_fn: $from_handle_byref_fn:ident,
    ) => {
        $crate::impl_managed_callback! {
            wrapper:        $wrapper,
            pre_args:       [],
            info_ty:        $info_ty,
            return_ty:      $ret,
            default_ret:    $default,
            invoker_static: $invoker_static,
            invoker_ty:     $invoker_ty,
            thunk_fn:       $thunk_fn,
            setter_fn:      $setter_fn,
            from_handle_fn: $from_handle_fn,
            from_handle_byref_fn: $from_handle_byref_fn,
            extra_args:     [],
        }
    };
    // Form 2: `(RefAny, info, extras...) -> ret` - e.g.
    // `CheckBoxOnToggleCallback(RefAny, CallbackInfo, CheckBoxState)`.
    (
        wrapper:        $wrapper:ty,
        info_ty:        $info_ty:ty,
        return_ty:      $ret:ty,
        default_ret:    $default:expr,
        invoker_static: $invoker_static:ident,
        invoker_ty:     $invoker_ty:ident,
        thunk_fn:       $thunk_fn:ident,
        setter_fn:      $setter_fn:ident,
        from_handle_fn: $from_handle_fn:ident,
        from_handle_byref_fn: $from_handle_byref_fn:ident,
        extra_args:     [ $( $extra_name:ident : $extra_ty:ty ),* $(,)? ] $(,)?
    ) => {
        $crate::impl_managed_callback! {
            wrapper:        $wrapper,
            pre_args:       [],
            info_ty:        $info_ty,
            return_ty:      $ret,
            default_ret:    $default,
            invoker_static: $invoker_static,
            invoker_ty:     $invoker_ty,
            thunk_fn:       $thunk_fn,
            setter_fn:      $setter_fn,
            from_handle_fn: $from_handle_fn,
            from_handle_byref_fn: $from_handle_byref_fn,
            extra_args:     [ $( $extra_name : $extra_ty ),* ],
        }
    };
    // Form 3: `(RefAny, pre..., info, extras...) -> ret` - arguments before the
    // info, e.g. `WriteBackCallback(RefAny, RefAny, CallbackInfo)`.
    (
        wrapper:        $wrapper:ty,
        pre_args:       [ $( $pre_name:ident : $pre_ty:ty ),* $(,)? ],
        info_ty:        $info_ty:ty,
        return_ty:      $ret:ty,
        default_ret:    $default:expr,
        invoker_static: $invoker_static:ident,
        invoker_ty:     $invoker_ty:ident,
        thunk_fn:       $thunk_fn:ident,
        setter_fn:      $setter_fn:ident,
        from_handle_fn: $from_handle_fn:ident,
        from_handle_byref_fn: $from_handle_byref_fn:ident,
        extra_args:     [ $( $extra_name:ident : $extra_ty:ty ),* $(,)? ] $(,)?
    ) => {
        $crate::impl_managed_callback! {
            @expand
            wrapper:        $wrapper,
            ctx_field:      ctx,
            data:           [data: $crate::refany::RefAny],
            args:           [ $( $pre_name : $pre_ty, )* info: $info_ty $( , $extra_name : $extra_ty )* ],
            ctx_from:       [ info info ],
            return_ty:      $ret,
            default_ret:    $default,
            invoker_static: $invoker_static,
            invoker_ty:     $invoker_ty,
            thunk_fn:       $thunk_fn,
            setter_fn:      $setter_fn,
            from_handle_fn: $from_handle_fn,
            from_handle_byref_fn: $from_handle_byref_fn,
            rest:           [],
        }
    };
    // Form 4: kinds none of whose arguments carry a context (`DbMergeCallback
    // (RefAny, DbConflict)`, `DatasetMergeCallback(RefAny, RefAny)`,
    // `MarginBoxCallback(&mut RefAny, PageInfo)`, ...): the thunk reads the
    // context from the invocation slot `invoke` sets. `ctx_field` is the
    // wrapper's `OptionRefAny` field; `rest` fills any further fields of
    // `create_from_host_handle`'s wrapper.
    (
        wrapper:        $wrapper:ty,
        ctx_field:      $ctx_field:ident,
        data:           $data:ident : $data_ty:ty,
        args:           [ $( $arg:ident : $arg_ty:ty ),* $(,)? ],
        return_ty:      $ret:ty,
        default_ret:    $default:expr,
        invoker_static: $invoker_static:ident,
        invoker_ty:     $invoker_ty:ident,
        thunk_fn:       $thunk_fn:ident,
        setter_fn:      $setter_fn:ident,
        from_handle_fn: $from_handle_fn:ident,
        from_handle_byref_fn: $from_handle_byref_fn:ident,
        $( rest: $rest:expr, )?
    ) => {
        $crate::impl_managed_callback! {
            @expand
            wrapper:        $wrapper,
            ctx_field:      $ctx_field,
            data:           [$data: $data_ty],
            args:           [ $( $arg : $arg_ty ),* ],
            ctx_from:       [ invocation ],
            return_ty:      $ret,
            default_ret:    $default,
            invoker_static: $invoker_static,
            invoker_ty:     $invoker_ty,
            thunk_fn:       $thunk_fn,
            setter_fn:      $setter_fn,
            from_handle_fn: $from_handle_fn,
            from_handle_byref_fn: $from_handle_byref_fn,
            rest:           [ $( $rest )? ],
        }
    };

    // Form 5: a kind with no data argument (`RegisterComponentLibraryFn`,
    // `fn() -> ComponentLibrary`): like form 4, the context comes from the
    // invocation slot.
    (
        wrapper:        $wrapper:ty,
        ctx_field:      $ctx_field:ident,
        args:           [ $( $arg:ident : $arg_ty:ty ),* $(,)? ],
        return_ty:      $ret:ty,
        default_ret:    $default:expr,
        invoker_static: $invoker_static:ident,
        invoker_ty:     $invoker_ty:ident,
        thunk_fn:       $thunk_fn:ident,
        setter_fn:      $setter_fn:ident,
        from_handle_fn: $from_handle_fn:ident,
        from_handle_byref_fn: $from_handle_byref_fn:ident,
        $( rest: $rest:expr, )?
    ) => {
        $crate::impl_managed_callback! {
            @expand
            wrapper:        $wrapper,
            ctx_field:      $ctx_field,
            data:           [],
            args:           [ $( $arg : $arg_ty ),* ],
            ctx_from:       [ invocation ],
            return_ty:      $ret,
            default_ret:    $default,
            invoker_static: $invoker_static,
            invoker_ty:     $invoker_ty,
            thunk_fn:       $thunk_fn,
            setter_fn:      $setter_fn,
            from_handle_fn: $from_handle_fn,
            from_handle_byref_fn: $from_handle_byref_fn,
            rest:           [ $( $rest )? ],
        }
    };

    // Where a thunk reads its host handle from.
    (@thunk_ctx [ info $info:ident ] $thunk_fn:ident) => {
        $info.get_ctx()
    };
    (@thunk_ctx [ invocation ] $thunk_fn:ident) => {
        $crate::host_invoker::invocation_ctx($thunk_fn as *const () as usize)
    };
    // What `invoke` installs besides the invocation slot.
    (@install [ info $info:ident ] $ctx:expr) => {
        let mut $info = $info;
        <_ as $crate::host_invoker::HostCtxCarrier>::install_host_ctx(&mut $info, $ctx);
    };
    (@install [ invocation ] $ctx:expr) => {};
    // The info says which call it belongs to, so it answers only while that call runs.
    (@number [ info $info:ident ] $invocation:ident) => {
        <_ as $crate::host_invoker::HostCtxCarrier>::set_call_number(
            &mut $info,
            $invocation.number(),
        );
    };
    (@number [ invocation ] $invocation:ident) => {};
    // The words of the window the callback runs for: its info says them; a kind without an info
    // has none of its own and says the words of the callback it runs inside.
    (@words [ info $info:ident ]) => {
        <_ as $crate::host_invoker::HostCtxCarrier>::words(&$info)
    };
    (@words [ invocation ]) => {
        None
    };

    (
        @expand
        wrapper:        $wrapper:ty,
        ctx_field:      $ctx_field:ident,
        data:           [ $( $data:ident : $data_ty:ty )? ],
        args:           [ $( $arg:ident : $arg_ty:ty ),* ],
        ctx_from:       [ $( $ctx_from:tt )* ],
        return_ty:      $ret:ty,
        default_ret:    $default:expr,
        invoker_static: $invoker_static:ident,
        invoker_ty:     $invoker_ty:ident,
        thunk_fn:       $thunk_fn:ident,
        setter_fn:      $setter_fn:ident,
        from_handle_fn: $from_handle_fn:ident,
        from_handle_byref_fn: $from_handle_byref_fn:ident,
        rest:           [ $( $rest:expr )? ],
    ) => {
        /// Process-global slot for this callback kind's host-side invoker.
        pub static $invoker_static: $crate::host_invoker::InvokerSlot =
            $crate::host_invoker::InvokerSlot::new();

        /// Pointer-arg variant of this callback kind's typedef: the host
        /// handle, every argument by pointer in declared order, and an
        /// out-pointer for the return value.
        ///
        /// Every managed-FFI runtime can call this shape (no aggregate by value
        /// anywhere; `LuaJIT` FFI in particular cannot return aggregates larger
        /// than 8 bytes from a callback, so even an `Update` return goes
        /// through `out`).
        pub type $invoker_ty = extern "C" fn(
            handle: u64,
            $( $data: *const $crate::refany::RefAny, )?
            $( $arg : *const $arg_ty , )*
            out: *mut $ret,
        );

        /// Register the host-side invoker for this callback kind.
        #[no_mangle]
        pub extern "C" fn $setter_fn(invoker: $invoker_ty) {
            $invoker_static.set(invoker as usize);
        }

        /// Static thunk compiled into libazul: the `cb` of every wrapper
        /// `create_from_host_handle` builds. Finds the host handle in the
        /// wrapper's context and forwards pointers to the registered invoker.
        extern "C" fn $thunk_fn(
            $( $data: $data_ty, )?
            $( $arg : $arg_ty , )*
        ) -> $ret {
            // The wrapper name as a C string: what the generic invoker's
            // dispatch table keys on.
            const KIND_STR: &str = concat!(stringify!($wrapper), "\0");

            // Contain panics across this `extern "C"` boundary via `catch_unwind`
            // (falling back to `default_ret`); arguments remain borrowed so `default_ret`
            // can still inspect them.
            let body = || -> $ret {
                let ctx = $crate::impl_managed_callback!(@thunk_ctx [ $( $ctx_from )* ] $thunk_fn);
                let handle = match ctx {
                    $crate::refany::OptionRefAny::Some(ref refany) => {
                        match $crate::host_invoker::refany_to_host_handle(refany) {
                            Some(id) => id,
                            None => return $default,
                        }
                    }
                    _ => return $default,
                };
                let invoker_addr = $invoker_static.get();
                if invoker_addr == 0 {
                    // Per-kind invoker not registered: fall back to the
                    // generic invoker, for hosts that wired up only
                    // `AzApp_setGenericInvoker`.
                    let generic_addr = $crate::host_invoker::GENERIC_INVOKER.get();
                    if generic_addr == 0 {
                        return $default;
                    }
                    // SAFETY: GENERIC_INVOKER only ever holds an address that
                    // came from `invoker as usize` in `AzApp_setGenericInvoker`.
                    let generic: $crate::host_invoker::AzGenericInvoker =
                        unsafe { core::mem::transmute(generic_addr) };
                    // One pointer per argument, in declared order; valid for
                    // the duration of this call only.
                    let args: &[*const core::ffi::c_void] = &[
                        $( $crate::host_invoker::DataArg::data_ptr(&$data) as *const core::ffi::c_void, )?
                        $( &raw const $arg as *const core::ffi::c_void , )*
                    ];
                    let mut out = core::mem::ManuallyDrop::new(
                        <$ret as $crate::host_invoker::HostOut>::unwritten(),
                    );
                    generic(
                        handle,
                        KIND_STR.as_ptr() as *const core::ffi::c_char,
                        args.as_ptr(),
                        args.len(),
                        &raw mut *out as *mut core::ffi::c_void,
                    );
                    if $crate::host_invoker::HostOut::is_unwritten(&*out) {
                        return $default;
                    }
                    return core::mem::ManuallyDrop::into_inner(out);
                }
                // SAFETY: $invoker_static only ever holds a value that came from
                // `invoker as usize` in `$setter_fn`, typed `$invoker_ty`.
                let invoker: $invoker_ty = unsafe { core::mem::transmute(invoker_addr) };
                // Pre-filled with a non-owning sentinel overwritten by the host without
                // dropping, held in `ManuallyDrop` until the host returns.
                let mut out = core::mem::ManuallyDrop::new(
                    <$ret as $crate::host_invoker::HostOut>::unwritten(),
                );
                invoker(
                    handle,
                    $( $crate::host_invoker::DataArg::data_ptr(&$data), )?
                    $( &raw const $arg , )*
                    &raw mut *out,
                );
                if $crate::host_invoker::HostOut::is_unwritten(&*out) {
                    return $default;
                }
                core::mem::ManuallyDrop::into_inner(out)
            };

            #[cfg(feature = "std")]
            {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
                    Ok(out) => out,
                    Err(_) => $default,
                }
            }
            #[cfg(not(feature = "std"))]
            {
                body()
            }
        }

        impl $wrapper {
            /// Build a wrapper whose `cb` is the static thunk above and
            /// whose context carries the host's `u64` handle. The host
            /// language is responsible for keeping its id->callable table
            /// in sync with the releaser registered via
            /// `AzApp_setHostHandleReleaser`.
            #[must_use] pub fn create_from_host_handle(handle: u64) -> Self {
                Self {
                    cb: $thunk_fn,
                    $ctx_field: $crate::refany::OptionRefAny::Some(
                        $crate::host_invoker::host_handle_to_refany(handle),
                    ),
                    $( ..$rest )?
                }
            }

            /// Returns the fallback value for this callback kind when the host cannot answer.
            #[allow(unused_variables)]
            // The body is each kind's `default_ret`; few of those are const.
            #[allow(clippy::missing_const_for_fn)]
            pub fn fallback_return(
                $( $data: &$data_ty, )?
                $( $arg : &$arg_ty , )*
            ) -> $ret {
                $default
            }

            /// Invoke the wrapped callback with this wrapper's context where
            /// the callee looks for it: the invocation slot, and the info
            /// argument for kinds that have one (see
            /// [`$crate::host_invoker::HostCtxCarrier`]). Engine code must
            /// call a wrapper through this, never `(self.cb)(..)`: a
            /// managed-language callback reached any other way sees no
            /// context and returns its default without calling the host.
            pub fn invoke(
                &self,
                $( $data: $data_ty, )?
                $( $arg : $arg_ty , )*
            ) -> $ret {
                $crate::impl_managed_callback!(@install [ $( $ctx_from )* ] &self.$ctx_field);
                let _invocation = $crate::host_invoker::enter_invocation(
                    self.cb as *const () as usize,
                    &self.$ctx_field,
                    $crate::impl_managed_callback!(@words [ $( $ctx_from )* ]),
                );
                $crate::impl_managed_callback!(@number [ $( $ctx_from )* ] _invocation);
                // direct-cb-call: this is `invoke` itself.
                (self.cb)($( $data, )? $( $arg ),* )
            }
        }

        /// C-ABI export wrapping `<Wrapper>::create_from_host_handle`.
        #[no_mangle]
        pub extern "C" fn $from_handle_fn(handle: u64) -> $wrapper {
            <$wrapper>::create_from_host_handle(handle)
        }

        /// Out-pointer twin of `from_handle_fn` for FFIs that cannot receive
        /// union-bearing structs by value (purego, cffi-lua, ...); required
        /// uniformly for every host-invoker kind.
        #[no_mangle]
        #[doc(hidden)]
        pub unsafe extern "C" fn $from_handle_byref_fn(handle: u64, out: *mut $wrapper) { unsafe {
            if !out.is_null() {
                core::ptr::write(out, <$wrapper>::create_from_host_handle(handle));
            }
        }}
    };
}

// NOTE on Miri coverage: the *genuine* FFI transmutes here (a raw host fn
// pointer stored as `usize` in an `InvokerSlot`, transmuted back to a fn
// pointer) cannot be driven from real C under Miri. Instead the tests below
// register real Rust `extern "C"` fns through the public C-ABI setters, so the
// `set(ptr as usize)` -> `get()` -> `transmute` round-trip is exercised
// end-to-end with a live pointer (Miri-clean, no UB). The panic-containment
// test drives the macro-generated thunk's `catch_unwind` with a pure-Rust
// panic raised *inside* the thunk body (before any extern-"C" boundary), which
// is the realistic containment path.
#[cfg(all(test, feature = "std"))]
#[allow(
    clippy::items_after_statements,
    clippy::redundant_clone,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    trivial_casts,
    clippy::borrow_as_ptr,
    clippy::cast_ptr_alignment,
    clippy::unused_self,
    unused_qualifications,
    unreachable_pub,
    private_interfaces
)] // test-only fakes drive the FFI macro; pedantic lints are noise here
mod tests {
    use core::sync::atomic::{AtomicU64, Ordering as AtOrdering};
    use std::sync::Mutex;

    use super::*;

    // The invoker/releaser slots are process-global; serialize tests that
    // touch them so parallel test threads don't clobber each other.
    // `pub(super)` so `autotest_generated` shares the same mutex.
    pub(super) static TEST_LOCK: Mutex<()> = Mutex::new(());

    // Records the id the releaser was called with, so we can assert the
    // transmuted-back fn pointer was invoked with the correct payload id.
    static LAST_RELEASED: AtomicU64 = AtomicU64::new(0);

    extern "C" fn recording_releaser(id: u64) {
        LAST_RELEASED.store(id, AtOrdering::SeqCst);
    }

    #[test]
    fn destructor_transmutes_and_invokes_releaser() {
        let _g = TEST_LOCK.lock().unwrap();
        LAST_RELEASED.store(0, AtOrdering::SeqCst);
        // Register via the real C-ABI setter (exercises `releaser as usize`).
        AzApp_setHostHandleReleaser(recording_releaser);
        let mut payload = HostHandlePayload { id: 0xABCD_1234 };
        // Drive the destructor directly with a pointer to the payload — the
        // same shape a host-handle RefAny hands it. Exercises the payload
        // deref + the usize->fn-pointer transmute + the invoke.
        host_handle_destructor((&raw mut payload).cast::<c_void>());
        assert_eq!(LAST_RELEASED.load(AtOrdering::SeqCst), 0xABCD_1234);
        // Clear the slot so a later drop can't call a stale test fn pointer.
        HOST_HANDLE_RELEASER.set(0);
    }

    #[test]
    fn destructor_null_ptr_is_noop() {
        // Returns before touching any global; no lock needed.
        host_handle_destructor(core::ptr::null_mut());
    }

    #[test]
    fn host_handle_roundtrips_through_refany() {
        let _g = TEST_LOCK.lock().unwrap();
        // Ensure the round-trip RefAny's drop fires no releaser.
        HOST_HANDLE_RELEASER.set(0);
        let refany = host_handle_to_refany(0x55);
        // Exercises the type-id-guarded raw-ptr deref in refany_to_host_handle.
        assert_eq!(refany_to_host_handle(&refany), Some(0x55));
    }

    // A fake callback kind used to instantiate `impl_managed_callback!` and
    // assert the generated thunk contains a panic instead of unwinding out of
    // its `extern "C"` boundary.
    #[derive(PartialEq, Debug)]
    struct FakeRet(u32);

    impl crate::host_invoker::HostOut for FakeRet {
        fn unwritten() -> Self {
            FakeRet(0)
        }
    }

    struct FakeInfo;
    impl crate::host_invoker::HostCtxCarrier for FakeInfo {
        fn install_host_ctx(&mut self, _ctx: &crate::refany::OptionRefAny) {}
    }
    impl FakeInfo {
        // Panics from *inside* the thunk body (pure-Rust unwind), so the
        // thunk's `catch_unwind` is the thing under test.
        fn get_ctx(&self) -> crate::refany::OptionRefAny {
            panic!("boom from get_ctx");
        }
    }

    struct FakeWrapper {
        #[allow(dead_code)]
        cb: extern "C" fn(crate::refany::RefAny, FakeInfo) -> FakeRet,
        #[allow(dead_code)]
        ctx: crate::refany::OptionRefAny,
    }

    crate::impl_managed_callback! {
        wrapper:        FakeWrapper,
        info_ty:        FakeInfo,
        return_ty:      FakeRet,
        default_ret:    FakeRet(99),
        invoker_static: AZ_TEST_FAKE_INVOKER,
        invoker_ty:     AzTestFakeInvoker,
        thunk_fn:       az_test_fake_thunk,
        setter_fn:      az_test_fake_set_invoker,
        from_handle_fn: az_test_fake_from_handle,
        from_handle_byref_fn: az_test_fake_from_handle_byref,
    }

    #[test]
    fn thunk_contains_panic_and_returns_default() {
        let _g = TEST_LOCK.lock().unwrap();
        HOST_HANDLE_RELEASER.set(0);
        let data = host_handle_to_refany(1);
        // get_ctx() panics inside the thunk body; catch_unwind must contain it
        // and hand back `default_ret` rather than unwinding across FFI.
        let out = az_test_fake_thunk(data, FakeInfo);
        assert_eq!(out, FakeRet(99));
    }
}

#[cfg(test)]
#[path = "host_invoker_test.rs"]
mod host_invoker_test;

/// C-ABI: [`AzRefAny_newHostHandle`] through an out-pointer, for the bindings
/// that take a produced struct that way (the Go binding, for one).
///
/// # Safety
///
/// `out` is null (no-op) or valid for writing one [`RefAny`].
/// Whatever it held is overwritten without being dropped.
#[no_mangle]
pub unsafe extern "C" fn AzRefAny_newHostHandleByref(id: u64, out: *mut RefAny) { unsafe {
    if !out.is_null() {
        core::ptr::write(out, host_handle_to_refany(id));
    }
}}
