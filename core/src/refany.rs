//! Type-erased, reference-counted smart pointer ([`RefAny`]) with runtime borrow checking.
//!
//! Provides an `Arc<RefCell<dyn Any>>`-like container with a C-ABI-compatible layout
//! (`RefCountInner`) for cross-language FFI. Reference counts and borrow counters use
//! `AtomicUsize` with `SeqCst` ordering, and downcasts verify `type_id` and layout alignment
//! before dereferencing.

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{
    alloc::Layout,
    ffi::c_void,
    fmt,
    sync::atomic::{AtomicUsize, Ordering as AtomicOrdering},
};

use azul_css::AzString;

/// C-compatible destructor function type for `RefAny`.
/// Called when the last reference to a `RefAny` is dropped.
pub type RefAnyDestructorType = extern "C" fn(*mut c_void);

// JSON serialization callbacks (`extern "C" fn(RefAny) -> Json` /
// `extern "C" fn(Json) -> ResultRefAnyString`) are defined in `azul_layout::json`;
// `azul_core` stores them as `usize` (`0` = unset).

/// Whether a borrow of the data behind a [`RefAny`] was taken ([`RefCount::try_borrow`],
/// [`RefCount::try_borrow_mut`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum BorrowAnswer {
    /// The borrow is taken and counted. It ends with `decrease_ref` (`decrease_refmut`).
    Taken,
    /// Another borrow is in the way: nothing was taken, ask again later.
    InUse,
    /// The data was already released: there is nothing to borrow any more.
    Gone,
}

/// Shared reference-counting, borrow-tracking, layout, and type metadata for [`RefAny`].
///
/// Counters (`num_copies`, `num_refs`, `num_mutable_refs`) use `SeqCst` atomics so concurrent
/// clones observe a single total borrow/drop order.
#[derive(Debug)]
#[repr(C)]
// `_internal_*` are C-ABI field names exposed in api.json; the `_` prefix is the
// intentional "internal" convention and cannot be renamed without breaking the ABI.
#[allow(clippy::pub_underscore_fields)]
pub struct RefCountInner {
    /// Type-erased pointer to heap-allocated data.
    ///
    /// SAFETY: Must be properly aligned for the stored type (guaranteed by
    /// `Layout::from_size_align` in `new_c`). Never null for non-ZST types.
    ///
    /// This pointer is shared by all `RefAny` clones, so `replace_contents`
    /// updates are visible to all clones.
    pub _internal_ptr: *const c_void,

    /// Number of `RefAny` instances sharing the same data.
    /// When this reaches 0, the data is deallocated.
    pub num_copies: AtomicUsize,

    /// Number of active shared borrows (`Ref<T>`).
    /// While > 0, mutable borrows are forbidden.
    pub num_refs: AtomicUsize,

    /// Number of active mutable borrows (`RefMut<T>`).
    /// While > 0, all other borrows are forbidden.
    pub num_mutable_refs: AtomicUsize,

    /// Size of the stored type in bytes (from `size_of::<T>()`).
    pub _internal_len: usize,

    /// Layout size for deallocation (from `Layout::size()`).
    pub _internal_layout_size: usize,

    /// Required alignment in bytes (`align_of::<T>()`), which must match the allocation
    /// layout.
    pub _internal_layout_align: usize,

    /// Runtime type identifier (`TypeId::of::<T>()` hash) checked before downcasting.
    pub type_id: u64,

    /// Human-readable type name (e.g., "`MyStruct`") for debugging.
    pub type_name: AzString,

    /// Function pointer to correctly drop the type-erased data.
    /// SAFETY: Must be called with a pointer to data of the correct type.
    pub custom_destructor: extern "C" fn(*mut c_void),

    /// Function pointer to serialize `RefAny` to JSON (0 = not set).
    /// Cast to `RefAnySerializeFnType` (defined in `azul_layout::json`) when called.
    /// Type: extern "C" fn(RefAny) -> Json
    pub serialize_fn: usize,

    /// Function pointer to deserialize JSON to new `RefAny` (0 = not set).
    /// Cast to `RefAnyDeserializeFnType` (defined in `azul_layout::json`) when called.
    /// Type: extern "C" fn(Json) -> `ResultRefAnyString`
    pub deserialize_fn: usize,

    /// Function pointer to an on-update observer (`0` = unset), set via
    /// [`RefAny::set_update_fn`].
    ///
    /// Cast to `extern "C" fn(*const c_void, usize)` and invoked from `downcast_mut` with the
    /// pre-mutation data pointer and byte length before handing out the mutable borrow.
    pub update_fn: usize,
}

/// Wrapper around a heap-allocated `RefCountInner`.
///
/// This is the shared metadata that all `RefAny` clones point to.
/// The `RefCount` is responsible for all memory management:
///
/// - `RefCount::clone()` increments `num_copies` in `RefCountInner`
/// - `RefCount::drop()` decrements `num_copies` and, if it reaches 0:
///   1. Frees the `RefCountInner`
///   2. Calls the custom destructor on the data
///   3. Deallocates the data memory
///
/// # Why `run_destructor: bool`
///
/// This flag tracks whether this `RefCount` instance should decrement
/// `num_copies` when dropped. Set to `true` for all clones (including
/// those created by `RefAny::clone()` and `AZ_REFLECT` macros).
/// Set to `false` after the decrement has been performed to prevent
/// double-decrement.
#[derive(Hash, PartialEq, PartialOrd, Ord, Eq)]
#[repr(C)]
pub struct RefCount {
    /// Raw pointer to the shared reference-counted payload and type metadata.
    pub ptr: *const RefCountInner,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

impl fmt::Debug for RefCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.downcast().fmt(f)
    }
}

impl Clone for RefCount {
    /// Clones the `RefCount` and atomically increments `num_copies` (`SeqCst`).
    fn clone(&self) -> Self {
        // Increment `num_copies` so `RefCountInner` remains alive while `AZ_REFLECT`
        // `Ref`/`RefMut` guards exist.
        if !self.ptr.is_null() {
            // SAFETY: `ptr` is non-null (checked) and came from `Box::into_raw`
            // in `RefCount::new`; it stays alive as long as any clone exists
            // because every clone increments `num_copies` here.
            unsafe {
                (*self.ptr).num_copies.fetch_add(1, AtomicOrdering::SeqCst);
            }
        }
        Self {
            ptr: self.ptr,
            run_destructor: true,
        }
    }
}

impl Drop for RefCount {
    /// Decrements the reference count when a `RefCount` clone is dropped.
    ///
    /// If this was the last reference (`num_copies` reaches 0), this will also
    /// free the `RefCountInner` and call the custom destructor.
    #[allow(clippy::used_underscore_binding)] // `_`-prefixed fields are an intentional FFI/api.json
                                              // naming convention; internal access is required
    fn drop(&mut self) {
        // Only decrement if run_destructor is true (meaning this is a clone)
        // and the pointer is valid
        if !self.run_destructor || self.ptr.is_null() {
            return;
        }
        self.run_destructor = false;

        // Clear `self.ptr` first: `AzRefCount_delete` runs `drop_in_place` on C-owned memory,
        // so nulling the pointer turns a duplicate C delete into a safe no-op.
        let inner = self.ptr;
        self.ptr = core::ptr::null();

        // Saturate at 0 with `checked_sub` so an unmatched decrement becomes a no-op instead of
        // wrapping `num_copies` to `usize::MAX`.
        // SAFETY: `inner` is non-null (guarded above) and points to the live
        // `RefCountInner` from `Box::into_raw`; only the atomic field is touched.
        let current_copies = unsafe {
            match (*inner).num_copies.try_update(
                AtomicOrdering::SeqCst,
                AtomicOrdering::SeqCst,
                |n| n.checked_sub(1),
            ) {
                Ok(prev) => prev,
                Err(_zero) => return,
            }
        };

        // If previous value wasn't 1, other references still exist
        if current_copies != 1 {
            return;
        }

        // We're the last reference! Clean up.
        // SAFETY: ptr came from Box::into_raw, and we're the last reference
        let sharing_info = unsafe { Box::from_raw(inner.cast_mut()) };
        let sharing_info = *sharing_info; // Box deallocates RefCountInner here

        // Get the data pointer
        let data_ptr = sharing_info._internal_ptr;

        // Handle zero-sized types specially
        if sharing_info._internal_len == 0
            || sharing_info._internal_layout_size == 0
            || data_ptr.is_null()
        {
            let mut _dummy: [u8; 0] = [];
            // Call destructor even for ZSTs (may have side effects)
            (sharing_info.custom_destructor)(_dummy.as_mut_ptr().cast::<c_void>());
        } else {
            // Reconstruct the allocation layout from the validated stored size and alignment.
            let layout = Layout::from_size_align(
                sharing_info._internal_layout_size,
                sharing_info._internal_layout_align,
            )
            .expect("RefCount::drop: stored layout was invalid");

            // Phase 1: Run the custom destructor
            (sharing_info.custom_destructor)(data_ptr.cast_mut());

            // Phase 2: Deallocate the memory
            // SAFETY: `data_ptr` was allocated in `new_c` (or `replace_contents`)
            // with exactly this `layout`, and we are the last reference, so no
            // other clone can observe the freed block.
            unsafe {
                alloc::alloc::dealloc(data_ptr as *mut u8, layout);
            }
        }
    }
}

/// Debug-friendly snapshot of `RefCountInner` with non-atomic values.
#[derive(Debug, Clone)]
pub(crate) struct RefCountInnerDebug {
    pub(crate) num_copies: usize,
    pub(crate) num_refs: usize,
    pub(crate) num_mutable_refs: usize,
    pub(crate) _internal_len: usize,
    pub(crate) _internal_layout_size: usize,
    pub(crate) _internal_layout_align: usize,
    pub(crate) type_id: u64,
    pub(crate) type_name: AzString,
    pub(crate) custom_destructor: usize,
    /// Serialization function pointer (0 = not set)
    pub(crate) serialize_fn: usize,
    /// Deserialization function pointer (0 = not set)
    pub(crate) deserialize_fn: usize,
}

/// Logs once per process to stderr when a caller attempts to downcast a released `RefAny`.
///
/// Prevents hot-path log flooding while still surfacing dropped-data callbacks
/// (`RUST_BACKTRACE=1` identifies the call site).
#[cfg(feature = "std")]
fn report_released_downcast() {
    use std::sync::atomic::{AtomicBool, Ordering};
    // Process-wide because the notice says it is said once per process: a downcast of a released
    // `RefAny` can come from any callback of any window, and a per-window notice would repeat it.
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        eprintln!(
            "[azul][refany] a RELEASED RefAny was downcast: its RefCount is already freed, so the \
             borrow returned None and whatever wanted the data did nothing. This is a \
             use-after-release in the CALLER, not here. Re-run with RUST_BACKTRACE=1 to name it. \
             (said once per process)"
        );
        // `capture` takes the backtrace only where `RUST_BACKTRACE` (or `RUST_LIB_BACKTRACE`) asks
        // for one: std reads that, this crate reads no environment.
        let backtrace = std::backtrace::Backtrace::capture();
        if backtrace.status() == std::backtrace::BacktraceStatus::Captured {
            eprintln!("{backtrace}");
        }
    }
}

#[cfg(not(feature = "std"))]
const fn report_released_downcast() {}

impl RefCount {
    /// Creates a new `RefCount` by boxing the metadata on the heap.
    ///
    /// # Safety
    ///
    /// Safe because we're creating a new allocation with `Box::new`,
    /// then immediately leaking it with `into_raw` to get a stable pointer.
    fn new(ref_count: RefCountInner) -> Self {
        Self {
            ptr: Box::into_raw(Box::new(ref_count)),
            run_destructor: true,
        }
    }

    /// Returns `true` if this `RefCount`'s metadata has already been released (`ptr` is null).
    ///
    /// [`Drop`] nulls `ptr` after freeing `RefCountInner` so repeated C-side deletes are
    /// no-ops; safe callers should treat a released `RefCount` as empty (see [`RefAny::get_type_id`]).
    pub(crate) const fn is_released(&self) -> bool {
        self.ptr.is_null()
    }

    /// Dereferences the raw pointer to access the metadata.
    ///
    /// # Safety
    ///
    /// Safe because:
    /// - The pointer is created from `Box::into_raw`, so it's valid and properly aligned
    /// - The lifetime is tied to `&self`, ensuring the pointer is still alive
    /// - Reference counting ensures the data isn't freed while references exist
    fn downcast(&self) -> &RefCountInner {
        assert!(
            !self.ptr.is_null(),
            "[RefCount::downcast] FATAL: self.ptr is null!"
        );
        // SAFETY: `ptr` is non-null (asserted) and came from `Box::into_raw`; the
        // returned reference is bounded by `&self`, and refcounting keeps the
        // `RefCountInner` alive for at least that long.
        unsafe { &*self.ptr }
    }

    /// Creates a debug snapshot of the current reference counts.
    ///
    /// Loads all atomic values with `SeqCst` ordering to get a consistent view.
    #[allow(clippy::used_underscore_binding)] // `_`-prefixed fields are an intentional FFI/api.json
                                              // naming convention; internal access is required
    pub(crate) fn debug_get_refcount_copied(&self) -> RefCountInnerDebug {
        let dc = self.downcast();
        RefCountInnerDebug {
            num_copies: dc.num_copies.load(AtomicOrdering::SeqCst),
            num_refs: dc.num_refs.load(AtomicOrdering::SeqCst),
            num_mutable_refs: dc.num_mutable_refs.load(AtomicOrdering::SeqCst),
            _internal_len: dc._internal_len,
            _internal_layout_size: dc._internal_layout_size,
            _internal_layout_align: dc._internal_layout_align,
            type_id: dc.type_id,
            type_name: dc.type_name.clone(),
            custom_destructor: dc.custom_destructor as usize,
            serialize_fn: dc.serialize_fn,
            deserialize_fn: dc.deserialize_fn,
        }
    }

    /// Takes a shared borrow, in one step: two threads that ask at the same moment never hold a
    /// shared and an exclusive borrow at once.
    ///
    /// # Returns
    ///
    /// `BorrowAnswer::Taken` when the borrow is held now; end it with [`Self::decrease_ref`].
    #[must_use]
    pub fn try_borrow(&self) -> BorrowAnswer {
        if self.is_released() {
            return BorrowAnswer::Gone;
        }
        // Counted BEFORE the look at the exclusive borrow (`SeqCst`): paired with
        // `try_borrow_mut`, which claims first and then looks at this counter, at least one of
        // two that race sees the other.
        self.increase_ref();
        if self.can_be_shared() {
            BorrowAnswer::Taken
        } else {
            self.decrease_ref();
            BorrowAnswer::InUse
        }
    }

    /// Takes the exclusive borrow, in one step: of two threads that ask at the same moment at
    /// most one gets it.
    ///
    /// # Returns
    ///
    /// `BorrowAnswer::Taken` when the borrow is held now; end it with [`Self::decrease_refmut`].
    #[must_use]
    pub fn try_borrow_mut(&self) -> BorrowAnswer {
        if self.is_released() {
            return BorrowAnswer::Gone;
        }
        let inner = self.downcast();
        if inner
            .num_mutable_refs
            .compare_exchange(0, 1, AtomicOrdering::SeqCst, AtomicOrdering::SeqCst)
            .is_err()
        {
            return BorrowAnswer::InUse;
        }
        if inner.num_refs.load(AtomicOrdering::SeqCst) == 0 {
            BorrowAnswer::Taken
        } else {
            // a shared borrow is live
            inner.num_mutable_refs.store(0, AtomicOrdering::SeqCst);
            BorrowAnswer::InUse
        }
    }

    /// Returns `true` if no mutable borrow is active (`SeqCst`). Not public: between this answer
    /// and a borrow another thread can take one, so callers use [`Self::try_borrow`].
    #[must_use]
    pub(crate) fn can_be_shared(&self) -> bool {
        self.downcast()
            .num_mutable_refs
            .load(AtomicOrdering::SeqCst)
            == 0
    }

    /// Returns `true` only if no shared or mutable borrows are active (`SeqCst`).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn can_be_shared_mut(&self) -> bool {
        let info = self.downcast();
        info.num_mutable_refs.load(AtomicOrdering::SeqCst) == 0
            && info.num_refs.load(AtomicOrdering::SeqCst) == 0
    }

    /// Atomically increments the shared borrow counter (`SeqCst`).
    pub(crate) fn increase_ref(&self) {
        self.downcast()
            .num_refs
            .fetch_add(1, AtomicOrdering::SeqCst);
    }

    /// Atomically decrements the shared borrow counter (`SeqCst`), saturating at 0.
    ///
    /// Saturating prevents unmatched C-side `Ref` deletes from wrapping `num_refs` to
    /// `usize::MAX` and permanently blocking mutable borrows.
    pub fn decrease_ref(&self) {
        let _ = self.downcast().num_refs.try_update(
            AtomicOrdering::SeqCst,
            AtomicOrdering::SeqCst,
            |n| n.checked_sub(1),
        );
    }

    /// Atomically increments the mutable borrow counter (`SeqCst`).
    #[cfg(test)]
    pub(crate) fn increase_refmut(&self) {
        self.downcast()
            .num_mutable_refs
            .fetch_add(1, AtomicOrdering::SeqCst);
    }

    /// Atomically decrements the mutable borrow counter (`SeqCst`), saturating at 0.
    ///
    /// Saturating prevents double C-side `RefMut` deletes from wrapping `num_mutable_refs`
    /// and corrupting exclusive borrow checks.
    pub fn decrease_refmut(&self) {
        let _ = self.downcast().num_mutable_refs.try_update(
            AtomicOrdering::SeqCst,
            AtomicOrdering::SeqCst,
            |n| n.checked_sub(1),
        );
    }
}

/// RAII guard for a shared borrow of type `T` from a `RefAny`.
///
/// Similar to `std::cell::Ref`, this automatically decrements the borrow
/// counter when dropped, ensuring borrows are properly released.
///
/// # Deref
///
/// Implements `Deref<Target = T>` so you can use it like `&T`.
#[derive(Debug)]
#[repr(C)]
pub struct Ref<'a, T> {
    ptr: &'a T,
    sharing_info: RefCount,
}

impl<T> Drop for Ref<'_, T> {
    /// Automatically releases the shared borrow when the guard goes out of scope.
    ///
    /// # Safety
    ///
    /// Safe because `decrease_ref` uses atomic operations and is designed to be
    /// called exactly once per `Ref` instance.
    fn drop(&mut self) {
        self.sharing_info.decrease_ref();
    }
}

impl<T> core::ops::Deref for Ref<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        self.ptr
    }
}

/// RAII guard for a mutable borrow of type `T` from a `RefAny`.
///
/// Similar to `std::cell::RefMut`, this automatically decrements the mutable
/// borrow counter when dropped, releasing exclusive access.
///
/// # Deref / `DerefMut`
///
/// Implements both `Deref` and `DerefMut` so you can use it like `&mut T`.
#[derive(Debug)]
#[repr(C)]
pub struct RefMut<'a, T> {
    ptr: &'a mut T,
    sharing_info: RefCount,
}

impl<T> Drop for RefMut<'_, T> {
    /// Automatically releases the mutable borrow when the guard goes out of scope.
    ///
    /// # Safety
    ///
    /// Safe because `decrease_refmut` uses atomic operations and is designed to be
    /// called exactly once per `RefMut` instance.
    fn drop(&mut self) {
        self.sharing_info.decrease_refmut();
    }
}

impl<T> core::ops::Deref for RefMut<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &*self.ptr
    }
}

impl<T> core::ops::DerefMut for RefMut<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.ptr
    }
}

/// Type-erased, reference-counted smart pointer with runtime borrow checking.
///
/// `RefAny` is similar to `Arc<RefCell<dyn Any>>`, providing:
/// - Type erasure (stores any `'static` type)
/// - Reference counting (clones share the same data)
/// - Runtime borrow checking (enforces Rust's borrowing rules at runtime)
/// - FFI compatibility (`#[repr(C)]` and C-compatible API)
///
/// # Thread Safety
///
/// - `Send`: Can be moved between threads (heap-allocated data, atomic counters)
/// - `Sync`: Can be shared between threads (`downcast_ref/mut` require `&mut self`)
///
/// # Memory Safety
///
/// Alignment, copy counts, and pointer provenance are verified with Miri to prevent undefined behavior.
///
/// # Usage
///
/// ```rust
/// # use azul_core::refany::RefAny;
/// let data = RefAny::new(42i32);
/// let mut data_clone = data.clone(); // shares the same heap allocation
///
/// // Runtime-checked downcasting with type safety
/// if let Some(value_ref) = data_clone.downcast_ref::<i32>() {
///     assert_eq!(*value_ref, 42);
/// };
///
/// // Runtime-checked mutable borrowing
/// if let Some(mut value_mut) = data_clone.downcast_mut::<i32>() {
///     *value_mut = 100;
/// };
/// ```
#[derive(Debug)]
#[repr(C)]
pub struct RefAny {
    /// Shared reference-counted metadata (`RefCountInner`: reference counts, type info, destructor, and data pointer) accessed across `RefAny` clones, with `run_destructor` controlling drop-time decrement.
    pub sharing_info: RefCount,

    /// Unique ID for this specific clone (root = 0, subsequent clones increment).
    ///
    /// Used to distinguish between the original and clones for debugging.
    pub instance_id: u64,
}

// Equality, `Hash`, and `Ord` are hand-written to key on `sharing_info` alone and omit
// `instance_id` (a per-clone counter), so clones sharing the same `RefCountInner` compare
// equal and uphold `Hash`/`Ord`/`Eq` consistency.
impl PartialEq for RefAny {
    fn eq(&self, other: &Self) -> bool {
        self.sharing_info == other.sharing_info
    }
}

impl Eq for RefAny {}

impl core::hash::Hash for RefAny {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        core::hash::Hash::hash(&self.sharing_info, state);
    }
}

impl PartialOrd for RefAny {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RefAny {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.sharing_info.cmp(&other.sharing_info)
    }
}

impl_option!(
    RefAny,
    OptionRefAny,
    copy = false,
    [Debug, Hash, Clone, PartialEq, PartialOrd, Ord, Eq]
);

// Unconditional `Send` is an intentional C-ABI constraint (`RefAny` erases `T`); callers must
// keep `!Send` payloads on their originating thread.
//
// SAFETY: RefAny is Send because:
// - The data pointer points to heap memory (can be sent between threads)
// - All shared state (RefCountInner) uses atomic operations
// - No thread-local storage is used
#[allow(clippy::non_send_fields_in_send_ty)] // see SAFETY note above: atomic refcount, no TLS, no
                                             // cross-thread deref
unsafe impl Send for RefAny {}

// SAFETY: RefAny is Sync because:
// - Methods on `&RefAny` (like `clone`, `get_type_id`) only use atomic operations or read immutable
//   data, which is inherently thread-safe
// - The runtime borrow checker (via `can_be_shared/shared_mut`) uses SeqCst atomics
//
// Like `Send` above, unconditional `Sync` is required by the type-erased C-ABI handle.
unsafe impl Sync for RefAny {}

impl RefAny {
    /// Creates a new type-erased `RefAny` containing `value`, storing `TypeId::of::<T>()` and
    /// a type-specific destructor for heap cleanup.
    ///
    /// # Example
    ///
    /// ```rust
    /// # use azul_core::refany::RefAny;
    /// let mut data = RefAny::new(42i32);
    /// let value = data.downcast_ref::<i32>().unwrap();
    /// assert_eq!(*value, 42);
    /// ```
    pub fn new<T: 'static>(value: T) -> Self {
        /// Type-specific destructor that moves one `U` out of `ptr` and drops it.
        ///
        /// # Safety
        ///
        /// `ptr` must point to a valid, exclusively owned `U` created by `RefAny::new<U>`
        /// (copies 1 element via `copy_nonoverlapping`, not `size_of::<U>()` elements).
        extern "C" fn default_custom_destructor<U: 'static>(ptr: *mut c_void) {
            use core::{mem, ptr};

            // The actual drop glue. `U::drop` is arbitrary user code and this
            // function is `extern "C"` (called across the FFI boundary from the
            // C ABI teardown), so a panic escaping here would unwind across that
            // boundary = UB.
            // SAFETY: this fn is only installed by `RefAny::new::<U>`, so `ptr`
            // points to an initialized, properly aligned `U` that no other code
            // still references (we are in the final drop). We move it out exactly
            // once (`count = 1`) and run its drop glue.
            let run = || unsafe {
                // `RefAny::new` does not allocate for ZSTs and `RefCount::drop` passes a 1-byte-aligned
                // dummy pointer, which can violate `copy_nonoverlapping` alignment checks; drop a
                // zero-sized `U` directly without touching `ptr`.
                if size_of::<U>() == 0 {
                    // Sound for a ZST (exactly one value, touches no memory); the
                    // size_of == 0 guard is what makes assume_init well-defined here.
                    #[allow(clippy::uninit_assumed_init)]
                    drop(mem::MaybeUninit::<U>::uninit().assume_init());
                    return;
                }

                // Allocate uninitialized stack space for one `U`
                let mut stack_mem = mem::MaybeUninit::<U>::uninit();

                // Copy 1 element of type U from heap to stack
                ptr::copy_nonoverlapping(
                    ptr as *const U,
                    stack_mem.as_mut_ptr(),
                    1, // CRITICAL: This is element count, not byte count!
                );

                // Take ownership and run the destructor
                let stack_mem = stack_mem.assume_init();
                drop(stack_mem); // Runs U's Drop implementation
            };

            // Catch panics from `U::drop` so they cannot unwind across `extern "C"` (`no_std` builds
            // use `panic = "abort"`).
            #[cfg(feature = "std")]
            {
                drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)));
            }
            #[cfg(not(feature = "std"))]
            {
                run();
            }
        }

        let type_name = ::core::any::type_name::<T>();
        let type_id = Self::get_type_id_static::<T>();

        let st = AzString::from_const_str(type_name);
        let s = Self::new_c(
            (&raw const value) as *const c_void,
            ::core::mem::size_of::<T>(),
            ::core::mem::align_of::<T>(), // CRITICAL: Pass alignment to prevent UB
            type_id,
            st,
            default_custom_destructor::<T>,
            0, // serialize_fn: not set for Rust types by default
            0, // deserialize_fn: not set for Rust types by default
        );
        ::core::mem::forget(value); // Prevent double-drop
        s
    }

    /// C-ABI compatible function to create a `RefAny` from raw components.
    ///
    /// This is the low-level constructor used by FFI bindings (C, Python, etc.).
    ///
    /// # Parameters
    ///
    /// - `ptr`: Pointer to the value to store (will be copied)
    /// - `len`: Size of the value in bytes (`size_of::<T>()`)
    /// - `align`: Required alignment in bytes (`align_of::<T>()`)
    /// - `type_id`: Unique identifier for the type (for downcast safety)
    /// - `type_name`: Human-readable type name (for debugging)
    /// - `custom_destructor`: Function to call when the last reference is dropped
    /// - `serialize_fn`: Function pointer for JSON serialization (`0` = not set)
    /// - `deserialize_fn`: Function pointer for JSON deserialization (`0` = not set)
    ///
    /// # Safety
    ///
    /// Caller must ensure:
    /// - `ptr` points to valid data of size `len` with alignment `align`
    /// - `type_id` uniquely identifies the type
    /// - `custom_destructor` correctly drops the type at `ptr`
    /// - `len` and `align` match the actual type's layout
    /// - If `serialize_fn != 0`, it must be a valid function pointer of type `extern "C" fn(RefAny) -> Json`
    /// - If `deserialize_fn != 0`, it must be a valid function pointer of type `extern "C" fn(Json) -> ResultRefAnyString`
    ///
    /// # Zero-Sized Types
    ///
    /// Zero-sized types (ZSTs) use a null pointer while still tracking type info and calling the destructor (which may have side effects even for ZSTs).
    ///
    /// # Panics
    ///
    /// Panics if `ptr` is null while `len > 0` (a non-empty value must have a valid backing pointer).
    ///
    /// # Returns
    ///
    /// A new `RefAny` instance initialized via `new_c` (for example `RefAny::new_c(...)`).
    #[allow(clippy::used_underscore_binding)] // `_`-prefixed fields are an intentional FFI/api.json
                                              // naming convention; internal access is required
    pub fn new_c(
        // *const T
        ptr: *const c_void,
        // sizeof(T)
        len: usize,
        // alignof(T)
        align: usize,
        // unique ID of the type (used for type comparison when downcasting)
        type_id: u64,
        // name of the class such as "app::MyData", usually compiler- or macro-generated
        type_name: AzString,
        custom_destructor: extern "C" fn(*mut c_void),
        // function pointer for JSON serialization (0 = not set)
        serialize_fn: usize,
        // function pointer for JSON deserialization (0 = not set)
        deserialize_fn: usize,
    ) -> Self {
        use core::ptr;

        // Reject null pointers for non-ZST types before copying.
        assert!(
            !(len > 0 && ptr.is_null()),
            "RefAny::new_c: NULL pointer passed for non-ZST type (size={}). This would cause \
             undefined behavior. Type: {:?}",
            len,
            type_name.as_str()
        );

        // Special case: Zero-sized types
        //
        // Calling `alloc(Layout { size: 0, .. })` is UB, so we use a null pointer.
        // The destructor is still called (it may have side effects even for ZSTs).
        let (_internal_ptr, layout) = if len == 0 {
            let _dummy: [u8; 0] = [];
            (ptr::null_mut(), Layout::for_value(&_dummy))
        } else {
            // Allocate with the caller-provided `align` rather than `[u8]` alignment.
            let layout = Layout::from_size_align(len, align).expect("Failed to create layout");

            // Allocate heap memory with correct alignment
            // SAFETY: `layout` has non-zero size (this branch is `len != 0`), the
            // required precondition for `alloc`; null return is handled below.
            let heap_struct_as_bytes = unsafe { alloc::alloc::alloc(layout) };

            // Handle allocation failure (aborts the program)
            if heap_struct_as_bytes.is_null() {
                alloc::alloc::handle_alloc_error(layout);
            }

            // Copy the data byte-by-byte to the heap
            // SAFETY: Both pointers are valid, non-overlapping, and properly aligned
            unsafe { ptr::copy_nonoverlapping(ptr as *const u8, heap_struct_as_bytes, len) };

            (heap_struct_as_bytes, layout)
        };

        let ref_count_inner = RefCountInner {
            _internal_ptr: _internal_ptr as *const c_void,
            num_copies: AtomicUsize::new(1), // This is the first instance
            num_refs: AtomicUsize::new(0),   // No borrows yet
            num_mutable_refs: AtomicUsize::new(0), // No mutable borrows yet
            _internal_len: len,
            _internal_layout_size: layout.size(),
            _internal_layout_align: layout.align(),
            type_id,
            type_name,
            custom_destructor,
            serialize_fn,
            deserialize_fn,
            update_fn: 0, // on-update observer not set by default; see set_update_fn
        };

        let sharing_info = RefCount::new(ref_count_inner);

        Self {
            sharing_info,
            instance_id: 0, // Root instance
        }
    }

    /// Returns the raw data pointer for FFI downcasting.
    ///
    /// This is used by the `AZ_REFLECT` macros in C/C++ to access the
    /// type-erased data pointer for downcasting operations.
    ///
    /// # Safety
    ///
    /// The returned pointer must only be dereferenced after verifying
    /// the type ID matches the expected type. Callers are responsible
    /// for proper type safety checks.
    #[allow(clippy::used_underscore_binding)]
    // `_`-prefixed fields are an intentional FFI/api.json naming convention; internal access is
    // required
    #[must_use]
    pub fn get_data_ptr(&self) -> *const c_void {
        self.sharing_info.downcast()._internal_ptr
    }

    /// Returns the byte length of the type-erased payload behind
    /// [`Self::get_data_ptr`] (`size_of::<T>()` of the stored type;
    /// `0` for ZSTs).
    #[allow(clippy::used_underscore_binding)]
    // `_`-prefixed fields are an intentional FFI/api.json naming convention; internal access is
    // required
    #[must_use]
    pub fn get_data_len(&self) -> usize {
        self.sharing_info.downcast()._internal_len
    }

    /// Returns `true` if `num_copies == 1` and no shared or mutable borrows are active (`SeqCst`).
    pub(crate) fn has_no_copies(&self) -> bool {
        self.sharing_info
            .downcast()
            .num_copies
            .load(AtomicOrdering::SeqCst)
            == 1
            && self
                .sharing_info
                .downcast()
                .num_refs
                .load(AtomicOrdering::SeqCst)
                == 0
            && self
                .sharing_info
                .downcast()
                .num_mutable_refs
                .load(AtomicOrdering::SeqCst)
                == 0
    }

    /// Attempts to downcast to a shared reference of type `U`.
    ///
    /// Returns `None` if the runtime `type_id` does not match `U`, a mutable borrow is active,
    /// or the data pointer is null for a non-ZST type (ZSTs use a null pointer by design and
    /// return a dangling-but-aligned reference).
    #[allow(clippy::used_underscore_binding)]
    // `_`-prefixed fields are an intentional FFI/api.json naming convention; internal access is
    // required
    #[inline]
    pub fn downcast_ref<U: 'static>(&mut self) -> Option<Ref<'_, U>> {
        // Return `None` for released handles without invoking `RefCount::downcast`.
        if self.sharing_info.is_released() {
            report_released_downcast();
            return None;
        }
        // Runtime type check: prevent downcasting to wrong type
        let stored_type_id = self.get_type_id();
        let target_type_id = Self::get_type_id_static::<U>();
        let is_same_type = stored_type_id == target_type_id;

        if !is_same_type {
            return None;
        }

        match self.sharing_info.try_borrow() {
            BorrowAnswer::Taken => {}
            BorrowAnswer::InUse | BorrowAnswer::Gone => return None,
        }

        // Get data pointer from shared RefCountInner (stable while we hold the
        // shared borrow: `replace_contents` needs `num_refs == 0` to proceed).
        let data_ptr = self.sharing_info.downcast()._internal_ptr;

        // ZSTs store a null pointer by design; only fail on a null pointer when `size_of::<U>() != 0`.
        if data_ptr.is_null() && size_of::<U>() != 0 {
            self.sharing_info.decrease_ref();
            return None;
        }

        Some(Ref {
            // SAFETY: type check passed. For a real value `data_ptr` is non-null
            // and correctly aligned; for a ZST (null pointer) we hand out a
            // dangling-but-aligned `NonNull::dangling` reference, valid precisely
            // because it is never dereferenced for bytes.
            ptr: unsafe {
                if data_ptr.is_null() {
                    &*core::ptr::NonNull::<U>::dangling().as_ptr()
                } else {
                    &*(data_ptr as *const U)
                }
            },
            sharing_info: self.sharing_info.clone(),
        })
    }

    /// Attempts to downcast to a mutable reference of type `U`.
    ///
    /// Returns `None` if the runtime `type_id` does not match `U`, any shared or mutable borrow
    /// is active, or the data pointer is null for a non-ZST type. ZSTs return a
    /// dangling-but-aligned `&mut U` without firing the on-update observer.
    #[allow(clippy::used_underscore_binding)]
    // `_`-prefixed fields are an intentional FFI/api.json naming convention; internal access is
    // required
    #[inline]
    pub fn downcast_mut<U: 'static>(&mut self) -> Option<RefMut<'_, U>> {
        if self.sharing_info.is_released() {
            report_released_downcast();
            return None;
        }
        // Runtime type check
        let is_same_type = self.get_type_id() == Self::get_type_id_static::<U>();
        if !is_same_type {
            return None;
        }

        match self.sharing_info.try_borrow_mut() {
            BorrowAnswer::Taken => {}
            BorrowAnswer::InUse | BorrowAnswer::Gone => return None,
        }
        let inner = self.sharing_info.downcast();

        // Get data pointer from shared RefCountInner
        let data_ptr = inner._internal_ptr;

        // ZSTs store a null pointer by design and skip the update observer; non-ZST null pointers
        // fail and release `num_mutable_refs`.
        if data_ptr.is_null() {
            if size_of::<U>() != 0 {
                inner.num_mutable_refs.store(0, AtomicOrdering::SeqCst);
                return None;
            }
            return Some(RefMut {
                // SAFETY: type check passed; `U` is a ZST, so a dangling-but-
                // aligned pointer is a valid `&mut` never dereferenced for bytes.
                ptr: unsafe { &mut *core::ptr::NonNull::<U>::dangling().as_ptr() },
                sharing_info: self.sharing_info.clone(),
            });
        }

        // Invoke the pre-mutation observer (if set) before handing out `&mut U`.
        let update_fn = inner.update_fn;
        if update_fn != 0 {
            // SAFETY: `update_fn` is non-zero (checked) and, per `set_update_fn`'s
            // contract, is a valid `extern "C" fn(*const c_void, usize)`. The
            // round-trip goes through an int-to-pointer CAST (not a direct
            // usize->fn transmute): a transmuted integer carries no provenance,
            // which is UB to call (Miri rejects it); the cast re-acquires it.
            let cb: extern "C" fn(*const c_void, usize) =
                unsafe { core::mem::transmute(update_fn as *const ()) };
            let len = inner._internal_len;
            // Catch panics from the host `extern "C"` observer so they cannot unwind across FFI
            // (`no_std` builds use `panic = "abort"`).
            #[cfg(feature = "std")]
            {
                drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                    || {
                        cb(data_ptr, len);
                    },
                )));
            }
            #[cfg(not(feature = "std"))]
            {
                cb(data_ptr, len);
            }
        }

        Some(RefMut {
            // SAFETY: Type and borrow checks passed, exclusive access guaranteed
            ptr: unsafe { &mut *(data_ptr as *mut U) },
            sharing_info: self.sharing_info.clone(),
        })
    }

    /// Computes a `u64` runtime type hash from `TypeId::of::<T>()` for C-ABI storage.
    #[inline]
    fn get_type_id_static<T: 'static>() -> u64 {
        use core::{any::TypeId, mem};

        let t_id = TypeId::of::<T>();

        // SAFETY: TypeId is a valid type, we're only reading it
        let struct_as_bytes = unsafe {
            core::slice::from_raw_parts((&raw const t_id) as *const u8, size_of::<TypeId>())
        };

        // Fold every byte of `TypeId` (16 bytes on current toolchains) via rotate+multiply so
        // types differing only in upper bytes cannot collide in `downcast_*`.
        struct_as_bytes.iter().fold(0u64, |hash, &b| {
            (hash.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95)
        })
    }

    /// Checks if the stored type matches the given type ID.
    #[must_use]
    pub fn is_type(&self, type_id: u64) -> bool {
        // Route through `get_type_id()` so released or zero-initialized handles return `false`
        // rather than panicking in `RefCount::downcast`.
        self.get_type_id() == type_id
    }

    /// Returns the stored type ID.
    #[must_use]
    pub fn get_type_id(&self) -> u64 {
        // Released handles have no type; return `0` (which no valid `TypeId` hashes to) instead
        // of triggering `RefCount::downcast`'s null assertion.
        if self.sharing_info.is_released() {
            return 0;
        }
        self.sharing_info.downcast().type_id
    }

    /// Returns the human-readable type name for debugging.
    #[must_use]
    pub fn get_type_name(&self) -> AzString {
        if self.sharing_info.is_released() {
            return AzString::from_const_str("<released>");
        }
        self.sharing_info.downcast().type_name.clone()
    }

    /// Returns the current reference count (number of `RefAny` clones sharing this data).
    ///
    /// This is useful for debugging and metadata purposes.
    #[must_use]
    pub fn get_ref_count(&self) -> usize {
        self.sharing_info
            .downcast()
            .num_copies
            .load(AtomicOrdering::SeqCst)
    }

    /// Returns the serialize function pointer (0 = not set).
    ///
    /// This is used for JSON serialization of `RefAny` contents.
    #[must_use]
    pub fn get_serialize_fn(&self) -> usize {
        self.sharing_info.downcast().serialize_fn
    }

    /// Returns the deserialize function pointer (0 = not set).
    ///
    /// This is used for JSON deserialization to create a new `RefAny`.
    #[must_use]
    pub fn get_deserialize_fn(&self) -> usize {
        self.sharing_info.downcast().deserialize_fn
    }

    /// Sets the serialize function pointer.
    ///
    /// # Safety
    ///
    /// The caller must ensure the function pointer is valid and has the correct
    /// signature: `extern "C" fn(RefAny) -> Json`
    ///
    /// **Known issue:** `&mut self` is exclusive to this clone, not to the shared
    /// `RefCountInner`. Concurrent calls via different clones are a data race
    /// because `serialize_fn` is a plain `usize`, not atomic.
    pub fn set_serialize_fn(&mut self, serialize_fn: usize) {
        // Warning: `&mut self` only covers this clone; concurrent calls on sibling clones race
        // on the shared `RefCountInner`.
        let inner = self.sharing_info.ptr.cast_mut();
        // SAFETY: `inner` came from `Box::into_raw` and is live (we hold `self`).
        unsafe {
            (*inner).serialize_fn = serialize_fn;
        }
    }

    /// Sets the deserialize function pointer.
    ///
    /// # Safety
    ///
    /// The caller must ensure the function pointer is valid and has the correct
    /// signature: `extern "C" fn(Json) -> ResultRefAnyString`
    ///
    /// **Known issue:** `&mut self` is exclusive to this clone, not to the shared
    /// `RefCountInner`. Concurrent calls via different clones are a data race
    /// because `deserialize_fn` is a plain `usize`, not atomic.
    pub fn set_deserialize_fn(&mut self, deserialize_fn: usize) {
        // Warning: `&mut self` only covers this clone; concurrent calls on sibling clones race
        // on the shared `RefCountInner`.
        let inner = self.sharing_info.ptr.cast_mut();
        // SAFETY: `inner` came from `Box::into_raw` and is live (we hold `self`).
        unsafe {
            (*inner).deserialize_fn = deserialize_fn;
        }
    }

    /// Registers an on-update observer (`0` = unset), invoked from [`Self::downcast_mut`] with
    /// `(data_ptr, byte_len)` of the pre-mutation data before handing out `&mut`.
    ///
    /// # Safety
    ///
    /// If `update_fn != 0`, it must be a valid `extern "C" fn(*const c_void, usize)`. Same
    /// shared-`RefCountInner` caveat as [`Self::set_serialize_fn`]: concurrent calls on sibling
    /// clones are unsynchronized.
    pub fn set_update_fn(&mut self, update_fn: usize) {
        let inner = self.sharing_info.ptr.cast_mut();
        // SAFETY: `inner` came from `Box::into_raw` and is live (we hold `self`).
        unsafe {
            (*inner).update_fn = update_fn;
        }
    }

    /// Returns the registered on-update observer fn pointer (`0` = unset).
    #[must_use]
    pub fn get_update_fn(&self) -> usize {
        self.sharing_info.downcast().update_fn
    }

    /// Returns true if this `RefAny` supports JSON serialization.
    #[must_use]
    pub fn can_serialize(&self) -> bool {
        self.get_serialize_fn() != 0
    }

    /// Returns true if this `RefAny` type supports JSON deserialization.
    #[must_use]
    pub fn can_deserialize(&self) -> bool {
        self.get_deserialize_fn() != 0
    }

    /// Replaces the shared inner value across all clones of this `RefAny` with `new_value`.
    ///
    /// Acquires exclusive access atomically (`compare_exchange`), destroys and frees the old
    /// payload, copies `new_value`'s bytes and metadata into the shared `RefCountInner`, and
    /// releases the lock. Returns `false` if any borrow is active.
    ///
    /// # Panics
    ///
    /// Panics if a `Layout` for the replacement value overflows `isize::MAX`.
    #[allow(clippy::used_underscore_binding)] // `_`-prefixed fields are an intentional FFI/api.json
                                              // naming convention; internal access is required
    pub fn replace_contents(&mut self, new_value: Self) -> bool {
        use core::ptr;

        let inner = self.sharing_info.ptr.cast_mut();

        match self.sharing_info.try_borrow_mut() {
            BorrowAnswer::Taken => {}
            BorrowAnswer::InUse | BorrowAnswer::Gone => return false,
        }

        // We now have exclusive access - perform the replacement
        // SAFETY: we hold the exclusive lock (num_mutable_refs==1, num_refs==0),
        // so no live `Ref`/`RefMut` aliases the data; `inner` is the live
        // `RefCountInner` from `Box::into_raw`. Old data is destructed+freed with
        // its own stored layout before the pointer is overwritten, and the new
        // data is freshly allocated and byte-copied.
        unsafe {
            // Get old layout info before we overwrite it
            let old_ptr = (*inner)._internal_ptr;
            let old_len = (*inner)._internal_len;
            let old_layout_size = (*inner)._internal_layout_size;
            let old_layout_align = (*inner)._internal_layout_align;
            let old_destructor = (*inner).custom_destructor;

            // Step 1: Call destructor on old value (if non-ZST)
            if old_len > 0 && !old_ptr.is_null() {
                old_destructor(old_ptr.cast_mut());
            }

            // Step 2: Deallocate old memory (if non-ZST) using the validated stored layout.
            if old_layout_size > 0 && !old_ptr.is_null() {
                let old_layout = Layout::from_size_align(old_layout_size, old_layout_align)
                    .expect("replace_contents: stored old layout was invalid");
                alloc::alloc::dealloc(old_ptr as *mut u8, old_layout);
            }

            // Get new value's metadata
            let new_inner = new_value.sharing_info.downcast();
            let new_ptr = new_inner._internal_ptr;
            let new_len = new_inner._internal_len;
            let new_layout_size = new_inner._internal_layout_size;
            let new_layout_align = new_inner._internal_layout_align;

            // Step 3: Allocate new memory and copy data
            let allocated_ptr = if new_len == 0 {
                ptr::null_mut()
            } else {
                let new_layout = Layout::from_size_align(new_len, new_layout_align)
                    .expect("Failed to create layout");
                let heap_ptr = alloc::alloc::alloc(new_layout);
                if heap_ptr.is_null() {
                    alloc::alloc::handle_alloc_error(new_layout);
                }
                // Copy data from new_value
                ptr::copy_nonoverlapping(new_ptr as *const u8, heap_ptr, new_len);
                heap_ptr
            };

            // Step 4: Update the shared internal pointer in RefCountInner
            // All clones will see this new pointer!
            (*inner)._internal_ptr = allocated_ptr as *const c_void;

            // Step 5: Update metadata in RefCountInner
            (*inner)._internal_len = new_len;
            (*inner)._internal_layout_size = new_layout_size;
            (*inner)._internal_layout_align = new_layout_align;
            (*inner).type_id = new_inner.type_id;
            (*inner).type_name = new_inner.type_name.clone();
            (*inner).custom_destructor = new_inner.custom_destructor;
            (*inner).serialize_fn = new_inner.serialize_fn;
            (*inner).deserialize_fn = new_inner.deserialize_fn;
            (*inner).update_fn = new_inner.update_fn;
        }

        // Release the mutable lock
        self.sharing_info
            .downcast()
            .num_mutable_refs
            .store(0, AtomicOrdering::SeqCst);

        // Replace `new_value`'s destructor with a no-op so normal refcount teardown frees its
        // `RefCountInner` and data allocation without double-dropping the moved `T`.
        #[allow(clippy::items_after_statements)]
        const extern "C" fn noop_destructor(_: *mut c_void) {}
        let new_inner = new_value.sharing_info.ptr.cast_mut();
        if !new_inner.is_null() {
            // SAFETY: `new_inner` came from `Box::into_raw` in `RefCount::new`
            // and is still alive (we hold `new_value`).
            unsafe {
                (*new_inner).custom_destructor = noop_destructor;
            }
        }
        drop(new_value);

        true
    }
}

impl Clone for RefAny {
    /// Creates a clone sharing the same `RefCountInner`, atomically incrementing `num_copies`
    /// (`SeqCst`) and assigning a distinct debug `instance_id`.
    fn clone(&self) -> Self {
        // Atomically increment the reference count
        let inner = self.sharing_info.downcast();
        let prev = inner.num_copies.fetch_add(1, AtomicOrdering::SeqCst);

        let new_instance_id = (prev + 1) as u64;

        Self {
            // Data pointer is now in RefCountInner, shared automatically
            sharing_info: RefCount {
                ptr: self.sharing_info.ptr, // Share the same metadata (and data pointer)
                run_destructor: true,       // This clone should decrement num_copies on drop
            },
            // Give this clone a unique ID based on the updated count
            instance_id: new_instance_id,
        }
    }
}

impl Drop for RefAny {
    /// Cleanup runs automatically when `self.sharing_info` (`RefCount`) drops so `Ref`/`RefMut`
    /// guards keep the payload alive even after the original `RefAny` is dropped.
    fn drop(&mut self) {
        // RefCount::drop handles everything automatically.
        // The sharing_info field is dropped by Rust, triggering RefCount::drop.
    }
}

/// Trait for structures holding `RefAny` clones that must be repointed after a DOM dataset
/// merge ([`Repointing`]) so callbacks and sub-views do not write into dropped copies.
pub trait RefAnyHolder {
    /// Hands every `RefAny` it holds to `visit`, those of the holders in it
    /// included.
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny));
}

impl RefAnyHolder for RefAny {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(self);
    }
}

impl RefAnyHolder for OptionRefAny {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        if let Self::Some(refany) = self {
            visit(refany);
        }
    }
}

/// The allocations a rebuild's dataset merges dropped, each with the dataset
/// that took its place.
///
/// It keeps a clone of every dropped one: an allocation freed while the walk
/// still compares against it could come back as the address of another
/// `RefAny`, which would then be taken for a clone of it.
#[derive(Debug, Default, Clone)]
pub struct Repointing {
    replaced: Vec<(RefAny, RefAny)>,
    /// Maps dropped `RefCountInner` pointer addresses to their index in `replaced`.
    by_address: alloc::collections::BTreeMap<usize, usize>,
    /// How many entries its lookups looked at: what a test reads to say that a lookup does not
    /// search the merges.
    pub(crate) probes: crate::work_count::WorkCount,
    /// How many nodes the walks that pointed holders at what replaced the dropped allocations
    /// visited (`crate::diff::transfer_states`): what a test reads to say the merges of a
    /// rebuild are linear in its nodes.
    pub(crate) visits: crate::work_count::WorkCount,
}

impl Repointing {
    /// Registers `dropped` to repoint to `kept`, skipping if they already share an allocation.
    pub fn replace(&mut self, dropped: &RefAny, kept: &RefAny) {
        let at = dropped.sharing_info.ptr;
        if at == kept.sharing_info.ptr || self.dropped_at(at).is_some() {
            return;
        }
        self.by_address.insert(at as usize, self.replaced.len());
        self.replaced.push((dropped.clone(), kept.clone()));
    }

    /// Whether no merge dropped an allocation.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.replaced.is_empty()
    }

    /// Adds the allocations `other` replaced, and the work it did.
    pub fn extend(&mut self, other: Self) {
        self.visits.add(other.visits.get());
        for (dropped, kept) in other.replaced {
            self.replace(&dropped, &kept);
        }
    }

    /// Points every `RefAny` `holder` holds that is a clone of a dropped
    /// allocation at the dataset that took its place.
    pub fn repoint<H: RefAnyHolder + ?Sized>(&self, holder: &mut H) {
        if self.replaced.is_empty() {
            return;
        }
        holder.for_each_refany(&mut |refany| {
            if let Some(kept) = self.kept_for(refany.sharing_info.ptr) {
                *refany = kept.clone();
            }
        });
    }

    /// What replaced the dropped allocation at `at`, if one was.
    fn dropped_at(&self, at: *const RefCountInner) -> Option<&RefAny> {
        self.probes.bump();
        let index = *self.by_address.get(&(at as usize))?;
        self.replaced.get(index).map(|(_, kept)| kept)
    }

    /// What finally replaced the allocation at `at`: a dataset a later merge
    /// of the same rebuild dropped in turn leads on to the one that replaced
    /// it.
    fn kept_for(&self, at: *const RefCountInner) -> Option<&RefAny> {
        let mut kept = self.dropped_at(at)?;
        // At most one step per merge, so merges that drop each other's
        // datasets in a circle cannot loop.
        for _ in 0..self.replaced.len() {
            let Some(next) = self.dropped_at(kept.sharing_info.ptr) else {
                break;
            };
            kept = next;
        }
        Some(kept)
    }
}

#[cfg(test)]
#[path = "refany_test.rs"]
mod refany_test;
