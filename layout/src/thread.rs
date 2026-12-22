//! Thread callback information and utilities for azul-layout
//!
//! This module provides thread-related callback structures for background tasks
//! that need to interact with the UI thread and query layout information.

#[cfg(feature = "std")]
use alloc::sync::Arc;
#[cfg(feature = "std")]
use std::sync::{
    mpsc::{channel, Receiver, Sender},
    Mutex,
};
#[cfg(feature = "std")]
use std::thread::{self, JoinHandle};

use azul_core::{
    callbacks::Update,
    refany::{OptionRefAny, RefAny},
    task::{
        CheckThreadFinishedCallback, CheckThreadFinishedCallbackType, LibrarySendThreadMsgCallback,
        LibrarySendThreadMsgCallbackType, OptionThreadSendMsg, ThreadId, ThreadReceiver,
        ThreadReceiverDestructorCallback, ThreadReceiverInner, ThreadRecvCallback, ThreadSendMsg,
    },
};

use azul_css::impl_option;

use crate::callbacks::CallbackInfo;

macro_rules! impl_callback_traits {
    ($name:ident) => {
        impl core::fmt::Debug for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                write!(
                    f,
                    concat!(stringify!($name), " {{ cb: {:p} }}"),
                    self.cb as *const ()
                )
            }
        }
        // generated for both Copy and non-Copy callback structs; the explicit field
        // copy works uniformly (a derive can't be emitted for an externally-defined struct).
        #[allow(clippy::expl_impl_clone_on_copy, clippy::non_canonical_clone_impl)]
        impl Clone for $name {
            fn clone(&self) -> Self {
                Self { cb: self.cb }
            }
        }
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.cb as *const () as usize == other.cb as *const () as usize
            }
        }
        impl Eq for $name {}
        impl PartialOrd for $name {
            fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
        impl Ord for $name {
            fn cmp(&self, other: &Self) -> core::cmp::Ordering {
                (self.cb as *const () as usize).cmp(&(other.cb as *const () as usize))
            }
        }
        impl core::hash::Hash for $name {
            fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
                (self.cb as *const () as usize).hash(state);
            }
        }
    };
}

// Types that need to be defined locally (not in azul-core)
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Message that is sent back from the running thread to the main thread
#[derive(Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C, u8)]
pub enum ThreadReceiveMsg {
    /// Requests execution of a `WriteBackCallback` on the UI thread.
    WriteBack(ThreadWriteBackMsg),
    /// Signals the UI thread to perform the specified `Update` without running a write-back callback.
    Update(Update),
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
#[derive(Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C, u8)]
pub enum OptionThreadReceiveMsg {
    None,
    Some(ThreadReceiveMsg),
}

impl From<Option<ThreadReceiveMsg>> for OptionThreadReceiveMsg {
    fn from(inner: Option<ThreadReceiveMsg>) -> Self {
        inner.map_or_else(|| Self::None, Self::Some)
    }
}

impl OptionThreadReceiveMsg {
    #[must_use]
    pub fn into_option(self) -> Option<ThreadReceiveMsg> {
        match self {
            Self::None => None,
            Self::Some(v) => Some(v),
        }
    }

    #[must_use]
    pub const fn as_ref(&self) -> Option<&ThreadReceiveMsg> {
        match self {
            Self::None => None,
            Self::Some(v) => Some(v),
        }
    }
}

/// Message containing writeback data and callback
#[derive(Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C)]
pub struct ThreadWriteBackMsg {
    /// Payload state forwarded to the main-thread `WriteBackCallback`.
    pub refany: RefAny,
    /// Callback invoked on the UI thread to merge the background thread's data into application state.
    pub callback: WriteBackCallback,
}

impl ThreadWriteBackMsg {
    /// Creates a new `ThreadWriteBackMsg` with the given callback and data
    ///
    /// # Arguments
    ///
    /// * `callback` - Callback of type `WriteBackCallback` invoked by `ThreadWriteBackMsg::create` (`WriteBackCallback` callback wrapper).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ThreadWriteBackMsg` instance ready for configuration or use.
    pub fn new<C: Into<WriteBackCallback>>(callback: C, data: RefAny) -> Self {
        Self {
            refany: data,
            callback: callback.into(),
        }
    }
}

/// `ThreadSender` allows sending messages from the background thread to the main thread
#[derive(Debug)]
#[repr(C)]
pub struct ThreadSender {
    /// Opaque pointer to the underlying `ThreadSender` state.
    #[cfg(feature = "std")]
    pub ptr: Box<Arc<Mutex<ThreadSenderInner>>>,
    #[cfg(not(feature = "std"))]
    pub ptr: *const core::ffi::c_void,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    pub ctx: OptionRefAny,
}

impl Clone for ThreadSender {
    fn clone(&self) -> Self {
        Self {
            ptr: self.ptr.clone(),
            run_destructor: true,
            ctx: self.ctx.clone(),
        }
    }
}

impl Drop for ThreadSender {
    fn drop(&mut self) {
        self.run_destructor = false;
    }
}

impl ThreadSender {
    #[cfg(not(feature = "std"))]
    pub fn new(_t: ThreadSenderInner) -> Self {
        Self {
            ptr: core::ptr::null(),
            run_destructor: false,
            ctx: OptionRefAny::None,
        }
    }

    #[cfg(feature = "std")]
    #[must_use]
    pub fn new(t: ThreadSenderInner) -> Self {
        Self {
            ptr: Box::new(Arc::new(Mutex::new(t))),
            run_destructor: true,
            ctx: OptionRefAny::None,
        }
    }

    /// Get the FFI context (e.g., Python callable)
    #[must_use]
    pub fn get_ctx(&self) -> OptionRefAny {
        self.ctx.clone()
    }

    /// Sends a message from the background thread to the main thread
    ///
    /// # Arguments
    ///
    /// * `msg` - Msg parameter (`ThreadReceiveMsg`, passed as `ThreadReceiveMsg`).
    ///
    /// # Returns
    ///
    /// `true` if `send` succeeded or matched, or `false` otherwise.
    #[cfg(not(feature = "std"))]
    pub fn send(&mut self, _msg: ThreadReceiveMsg) -> bool {
        false
    }

    #[cfg(feature = "std")]
    pub fn send(&mut self, msg: ThreadReceiveMsg) -> bool {
        let Some(ts) = self.ptr.lock().ok() else {
            return false;
        };
        // direct-cb-call: the thread channel's send function, not a callback wrapper.
        (ts.send_fn.cb)(
            std::ptr::from_ref(ts.ptr.as_ref()).cast::<core::ffi::c_void>(),
            msg,
        )
    }
}

/// Inner state of a `ThreadSender`, holding the channel sender and associated callbacks
#[derive(Debug)]
#[cfg_attr(not(feature = "std"), derive(PartialEq, PartialOrd, Eq, Ord))]
#[repr(C)]
pub struct ThreadSenderInner {
    #[cfg(feature = "std")]
    pub ptr: Box<Sender<ThreadReceiveMsg>>,
    #[cfg(not(feature = "std"))]
    pub ptr: *const core::ffi::c_void,
    pub send_fn: ThreadSendCallback,
    pub destructor: ThreadSenderDestructorCallback,
}

#[cfg(not(feature = "std"))]
unsafe impl Send for ThreadSenderInner {}

#[cfg(feature = "std")]
impl core::hash::Hash for ThreadSenderInner {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        (std::ptr::from_ref(self.ptr.as_ref()) as usize).hash(state);
    }
}

#[cfg(feature = "std")]
impl PartialEq for ThreadSenderInner {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.ptr.as_ref(), other.ptr.as_ref())
    }
}

#[cfg(feature = "std")]
impl Eq for ThreadSenderInner {}

#[cfg(feature = "std")]
impl PartialOrd for ThreadSenderInner {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(feature = "std")]
impl Ord for ThreadSenderInner {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        (std::ptr::from_ref(self.ptr.as_ref()) as usize)
            .cmp(&(std::ptr::from_ref(other.ptr.as_ref()) as usize))
    }
}

impl Drop for ThreadSenderInner {
    fn drop(&mut self) {
        (self.destructor.cb)(self);
    }
}

/// Callback for sending messages from thread to main thread
pub type ThreadSendCallbackType = extern "C" fn(*const core::ffi::c_void, ThreadReceiveMsg) -> bool;

#[allow(missing_copy_implementations)]
// C-ABI fn-ptr wrapper; Clone is macro-generated (impl_callback_traits!), so Copy would trip
// expl_impl_clone_on_copy
#[repr(C)]
pub struct ThreadSendCallback {
    pub cb: ThreadSendCallbackType,
}

impl_callback_traits!(ThreadSendCallback);

/// Destructor callback for `ThreadSender`
pub type ThreadSenderDestructorCallbackType = extern "C" fn(*mut ThreadSenderInner);

#[allow(missing_copy_implementations)]
// C-ABI fn-ptr wrapper; Clone is macro-generated (impl_callback_traits!), so Copy would trip
// expl_impl_clone_on_copy
#[repr(C)]
pub struct ThreadSenderDestructorCallback {
    pub cb: ThreadSenderDestructorCallbackType,
}

impl_callback_traits!(ThreadSenderDestructorCallback);

/// Callback that runs when a thread receives a `WriteBack` message.
///
/// This callback runs on the main UI thread and has access to:
/// - The thread's original data
/// - Data sent back from the background thread
/// - Full `CallbackInfo` for DOM queries and UI updates
///
/// # Arguments
///
/// * Original background thread user data wrapped in a `RefAny` (for example `RefAny::new(WorkerState::default())`).
/// * Payload sent back from the background worker thread via `ThreadSender::send` in a `RefAny`.
/// * Window `CallbackInfo` on the main UI thread for inspecting or updating window state.
///
/// # Returns
///
/// `Update` signal telling the runtime whether the DOM should be rebuilt (`Update::RefreshDom`) or left as-is (`Update::DoNothing`).
pub type WriteBackCallbackType = extern "C" fn(
    /* original thread data */ RefAny,
    /* data to write back */ RefAny,
    /* callback info */ CallbackInfo,
) -> Update;

/// Callback that can run when a thread receives a `WriteBack` message
#[repr(C)]
pub struct WriteBackCallback {
    /// C function pointer executed on the main thread for `ThreadWriteBackMsg` thread results.
    pub cb: WriteBackCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

impl WriteBackCallback {
    /// Create a new `WriteBackCallback`
    pub fn new(cb: WriteBackCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

// Host-invoker plumbing (see azul_core::host_invoker): the data written back
// comes BEFORE the `CallbackInfo`, whose context the thunk reads.
azul_core::impl_managed_callback! {
    wrapper:        WriteBackCallback,
    pre_args:       [writeback_data: RefAny],
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: WRITE_BACK_INVOKER,
    invoker_ty:     AzWriteBackCallbackInvoker,
    thunk_fn:       az_write_back_callback_thunk,
    setter_fn:      AzApp_setWriteBackCallbackInvoker,
    from_handle_fn: AzWriteBackCallback_createFromHostHandle,
    from_handle_byref_fn: AzWriteBackCallback_createFromHostHandleByref,
    extra_args:     [],
}

impl core::fmt::Debug for WriteBackCallback {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "WriteBackCallback {{ cb: {:p} }}", self.cb as *const ())
    }
}

impl Clone for WriteBackCallback {
    fn clone(&self) -> Self {
        Self {
            cb: self.cb,
            ctx: self.ctx.clone(),
        }
    }
}

impl From<WriteBackCallbackType> for WriteBackCallback {
    fn from(cb: WriteBackCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

impl PartialEq for WriteBackCallback {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.cb as *const (), other.cb as *const ())
    }
}

impl Eq for WriteBackCallback {}

impl PartialOrd for WriteBackCallback {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for WriteBackCallback {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        (self.cb as *const () as usize).cmp(&(other.cb as *const () as usize))
    }
}

impl core::hash::Hash for WriteBackCallback {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        (self.cb as *const () as usize).hash(state);
    }
}

/// Callback type for the function that runs in the background thread
///
/// # Arguments
///
/// * Initial state moved into the worker thread wrapped in a `RefAny` (for example `RefAny::new(JobInput { url })`).
/// * Channel sender (`ThreadSender`) used to push write-back `RefAny` messages to the main thread.
/// * Channel receiver (`ThreadReceiver`) used to poll incoming commands or shutdown signals from the main thread.
pub type ThreadCallbackType = extern "C" fn(RefAny, ThreadSender, ThreadReceiver);

/// Wrapper around `ThreadCallbackType` defining the entry point executed on a background thread.
#[repr(C)]
pub struct ThreadCallback {
    /// C function pointer executed on the spawned background thread.
    pub cb: ThreadCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

impl ThreadCallback {
    /// Create a new `ThreadCallback`
    pub fn new(cb: ThreadCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

impl core::fmt::Debug for ThreadCallback {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ThreadCallback {{ cb: {:p} }}", self.cb as *const ())
    }
}

impl Clone for ThreadCallback {
    fn clone(&self) -> Self {
        Self {
            cb: self.cb,
            ctx: self.ctx.clone(),
        }
    }
}

impl From<ThreadCallbackType> for ThreadCallback {
    fn from(cb: ThreadCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

impl PartialEq for ThreadCallback {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.cb as *const (), other.cb as *const ())
    }
}

impl Eq for ThreadCallback {}

impl PartialOrd for ThreadCallback {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ThreadCallback {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        (self.cb as *const () as usize).cmp(&(other.cb as *const () as usize))
    }
}

impl core::hash::Hash for ThreadCallback {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        (self.cb as *const () as usize).hash(state);
    }
}

// Host-invoker plumbing for ThreadCallback. NOTE: this callback fires
// on a worker thread (spawned by `Thread::create`), not the main
// `App.run` thread. The per-language host-invoker thunk MUST acquire
// the host VM lock before dispatching to user code:
//   * CPython: PyGILState_Ensure / _Release
//   * MRI Ruby: rb_thread_call_with_gvl
//   * OpenJDK: AttachCurrentThread / DetachCurrentThread
//   * CLR / .NET: nothing ([UnmanagedCallersOnly] auto-trampolines)
//   * OCaml: caml_acquire_runtime_system / _release
//   * Lua / Perl / PHP / Pharo: cannot be called from worker thread (single-threaded interpreter) —
//     fall back to writeback-only pattern (Rust extern "C" cb on worker, host fn on main via
//     WriteBackCallback).
// Each VM has its own lock-acquire call: PyGILState_Ensure,
// rb_thread_call_with_gvl, AttachCurrentThread, and so on.
azul_core::impl_managed_callback! {
    wrapper:        ThreadCallback,
    info_ty:        ThreadSender,
    return_ty:      (),
    // unit default-return; written via Default::default() so clippy's unused_unit
    // doesn't fire on a bare `()` in this macro-argument position.
    default_ret:    Default::default(),
    invoker_static: THREAD_CALLBACK_INVOKER,
    invoker_ty:     AzThreadCallbackInvoker,
    thunk_fn:       az_thread_callback_thunk,
    setter_fn:      AzApp_setThreadCallbackInvoker,
    from_handle_fn: AzThreadCallback_createFromHostHandle,
    from_handle_byref_fn: AzThreadCallback_createFromHostHandleByref,
    extra_args:     [receiver: ThreadReceiver],
}

/// Callback type for receiving messages from a background thread
pub type LibraryReceiveThreadMsgCallbackType =
    extern "C" fn(*const core::ffi::c_void) -> OptionThreadReceiveMsg;

#[allow(missing_copy_implementations)]
// C-ABI fn-ptr wrapper; Clone is macro-generated (impl_callback_traits!), so Copy would trip
// expl_impl_clone_on_copy
#[repr(C)]
pub struct LibraryReceiveThreadMsgCallback {
    pub cb: LibraryReceiveThreadMsgCallbackType,
}

impl_callback_traits!(LibraryReceiveThreadMsgCallback);

/// Callback type for the destructor that cleans up a `ThreadInner`
pub type ThreadDestructorCallbackType = extern "C" fn(*mut ThreadInner);

#[allow(missing_copy_implementations)]
// C-ABI fn-ptr wrapper; Clone is macro-generated (impl_callback_traits!), so Copy would trip
// expl_impl_clone_on_copy
#[repr(C)]
pub struct ThreadDestructorCallback {
    pub cb: ThreadDestructorCallbackType,
}

impl_callback_traits!(ThreadDestructorCallback);

/// Wrapper around Thread because Thread needs to be clone-able
#[derive(Debug)]
#[repr(C)]
pub struct Thread {
    /// Opaque pointer to the underlying `Thread` state.
    #[cfg(feature = "std")]
    pub ptr: Box<Arc<Mutex<ThreadInner>>>,
    #[cfg(not(feature = "std"))]
    pub ptr: *const core::ffi::c_void,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

impl Clone for Thread {
    fn clone(&self) -> Self {
        Self {
            ptr: self.ptr.clone(),
            run_destructor: true,
        }
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        self.run_destructor = false;
    }
}

/// A thread started from a node's handler writes its results back into that
/// handler's data, often a clone of the node's dataset. The worker's own
/// data went into the thread and is out of reach.
impl azul_core::refany::RefAnyHolder for Thread {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        #[cfg(feature = "std")]
        {
            let mut inner = self
                .ptr
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            visit(&mut inner.writeback_data);
        }
        #[cfg(not(feature = "std"))]
        let _ = visit;
    }
}

impl azul_core::refany::RefAnyHolder for ThreadInner {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(&mut self.writeback_data);
    }
}

impl Thread {
    #[cfg(feature = "std")]
    #[must_use]
    pub fn new(ti: ThreadInner) -> Self {
        Self {
            ptr: Box::new(Arc::new(Mutex::new(ti))),
            run_destructor: true,
        }
    }

    #[cfg(not(feature = "std"))]
    pub fn new(_ti: ThreadInner) -> Self {
        Self {
            ptr: core::ptr::null(),
            run_destructor: false,
        }
    }

    /// Creates a background worker thread executing `callback` with initial data and writeback state.
    ///
    /// # Arguments
    ///
    /// * `thread_initialize_data` - Thread initialize data parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    /// * `writeback_data` - Writeback data parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ThreadCallback` invoked by `Thread::create` (`ThreadCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// A newly constructed `Thread` instance ready for configuration or use.
    pub fn create<C: Into<ThreadCallback>>(
        thread_initialize_data: RefAny,
        writeback_data: RefAny,
        callback: C,
    ) -> Self {
        create_thread_libstd(thread_initialize_data, writeback_data, callback.into())
    }

    /// Controls whether this worker receives a `ThreadSendMsg::Tick` message on each rendered frame (disabled by default).
    ///
    /// # Arguments
    ///
    /// * `ticks` - Boolean flag controlling `ticks` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `Thread` with `frame ticks` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_frame_ticks(mut self, ticks: bool) -> Self {
        self.set_frame_ticks(ticks);
        self
    }

    /// `with_frame_ticks` on a thread that exists.
    ///
    /// # Arguments
    ///
    /// * `ticks` - Boolean flag controlling `ticks` (`true` or `false`).
    pub fn set_frame_ticks(&mut self, ticks: bool) {
        #[cfg(feature = "std")]
        if let Ok(mut inner) = self.ptr.lock() {
            inner.wants_frame_ticks = ticks;
        }
        #[cfg(not(feature = "std"))]
        let _ = ticks;
    }

    /// Whether this worker asked for a `Tick` every frame (`with_frame_ticks`).
    ///
    /// # Returns
    ///
    /// `true` if `wants_frame_ticks` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn wants_frame_ticks(&self) -> bool {
        #[cfg(feature = "std")]
        {
            self.ptr.lock().is_ok_and(|inner| inner.wants_frame_ticks)
        }
        #[cfg(not(feature = "std"))]
        {
            false
        }
    }

    /// Whether the worker has ended: its body returned. The window retires an ended worker once it has taken
    /// the answers still in its queue.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        #[cfg(feature = "std")]
        {
            self.ptr.lock().is_ok_and(|inner| inner.is_finished())
        }
        #[cfg(not(feature = "std"))]
        {
            true
        }
    }

    /// Whether the worker has read its receiver, that is, listens for messages (it can be told to stop). A
    /// long-lived worker does that between its jobs; a worker that never reads its receiver is one job that
    /// runs to its end. The scripted `wait_settled` of the end-to-end runner waits for the second kind. Once
    /// raised the answer stays `true`: a worker that reads its receiver, even only to look for a stop message
    /// while it works, is a listener from its first read, because a worker that idles between its jobs reads it
    /// in just the same way and the two cannot be told apart by how often they read.
    #[must_use]
    pub fn listens(&self) -> bool {
        #[cfg(feature = "std")]
        {
            self.ptr.lock().is_ok_and(|inner| inner.worker_listening.is_raised())
        }
        #[cfg(not(feature = "std"))]
        {
            false
        }
    }

    /// Send a control message to the running worker. Interior-mutable (the worker
    /// state is behind a `Mutex`), so this takes `&self` and is callable from a
    /// callback that only holds `&Thread` via `CallbackInfo::get_thread`. Used to push
    /// resize / seek / source-change messages to a persistent worker. Returns false
    /// if the channel is closed (or always, on `no_std`).
    #[cfg(feature = "std")]
    #[must_use]
    pub fn send_message(&self, msg: ThreadSendMsg) -> bool {
        self.ptr
            .lock()
            .is_ok_and(|inner| inner.sender.send(msg).is_ok())
    }
    #[cfg(not(feature = "std"))]
    pub fn send_message(&self, _msg: ThreadSendMsg) -> bool {
        false
    }

    /// Clone the main→worker `Sender` so a holder without a `CallbackInfo` (e.g. a
    /// dataset-merge callback) can message the running worker later — used for the
    /// scrub/seek path, where the merge callback compares the old/new `VideoConfig`
    /// and pushes a seek to the worker. `None` on `no_std`.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn clone_sender(&self) -> Option<Sender<ThreadSendMsg>> {
        self.ptr.lock().ok().map(|inner| (*inner.sender).clone())
    }
    #[cfg(not(feature = "std"))]
    pub fn clone_sender(&self) -> Option<Sender<ThreadSendMsg>> {
        None
    }
}

/// A `Thread` is a separate thread that is owned by the framework.
///
/// In difference to a regular thread, you don't have to `await()` the result,
/// you can just hand the Thread to the framework and it will automatically
/// update the UI when the Thread is finished.
#[derive(Debug)]
#[repr(C)]
pub struct ThreadInner {
    #[cfg(feature = "std")]
    pub thread_handle: Box<Option<JoinHandle<()>>>,
    #[cfg(not(feature = "std"))]
    pub thread_handle: *const core::ffi::c_void,

    #[cfg(feature = "std")]
    pub sender: Box<Sender<ThreadSendMsg>>,
    #[cfg(not(feature = "std"))]
    pub sender: *const core::ffi::c_void,

    #[cfg(feature = "std")]
    pub receiver: Box<Receiver<ThreadReceiveMsg>>,
    #[cfg(not(feature = "std"))]
    pub receiver: *const core::ffi::c_void,

    #[cfg(feature = "std")]
    pub dropcheck: Box<alloc::sync::Weak<()>>,
    #[cfg(not(feature = "std"))]
    pub dropcheck: *const core::ffi::c_void,

    pub writeback_data: RefAny,
    pub check_thread_finished_fn: CheckThreadFinishedCallback,
    pub send_thread_msg_fn: LibrarySendThreadMsgCallback,
    pub receive_thread_msg_fn: LibraryReceiveThreadMsgCallback,
    pub thread_destructor_fn: ThreadDestructorCallback,
    /// Whether the worker reads a `ThreadSendMsg::Tick` each frame
    /// ([`Thread::with_frame_ticks`]). Off by default: a worker says what it has
    /// by sending (which wakes the UI thread), and a window polls each frame only
    /// for the workers that asked for the pulse (`LayoutWindow::thread_poll_needed`).
    pub wants_frame_ticks: bool,
    /// Raised when the worker reads its receiver for the first time. A worker that reads it listens for
    /// messages, which is what a long-lived worker does between its jobs; a worker that never reads it is
    /// one job that runs to its end (see [`Thread::listens`]).
    #[cfg(feature = "std")]
    pub worker_listening: azul_core::task::ListenMark,
}

#[cfg(feature = "std")]
impl ThreadInner {
    /// Returns true if the Thread has been finished, false otherwise
    #[must_use]
    pub fn is_finished(&self) -> bool {
        // direct-cb-call: the thread's own bookkeeping function, not a callback wrapper.
        (self.check_thread_finished_fn.cb)(
            std::ptr::from_ref(self.dropcheck.as_ref()).cast::<core::ffi::c_void>(),
        )
    }

    /// Send a message to the thread
    pub fn sender_send(&mut self, msg: ThreadSendMsg) -> bool {
        // direct-cb-call: the thread's own bookkeeping function, not a callback wrapper.
        (self.send_thread_msg_fn.cb)(
            std::ptr::from_ref(self.sender.as_ref()).cast::<core::ffi::c_void>(),
            msg,
        )
    }

    /// Try to receive a message from the thread (non-blocking)
    pub fn receiver_try_recv(&mut self) -> OptionThreadReceiveMsg {
        // direct-cb-call: the thread's own bookkeeping function, not a callback wrapper.
        (self.receive_thread_msg_fn.cb)(
            std::ptr::from_ref(self.receiver.as_ref()).cast::<core::ffi::c_void>(),
        )
    }
}

#[cfg(not(feature = "std"))]
impl ThreadInner {
    /// Returns true if the Thread has been finished, false otherwise
    pub fn is_finished(&self) -> bool {
        true
    }

    /// Send a message to the thread (no-op in no_std)
    pub fn sender_send(&mut self, _msg: ThreadSendMsg) -> bool {
        false
    }

    /// Try to receive a message from the thread (always returns None in no_std)
    pub fn receiver_try_recv(&mut self) -> OptionThreadReceiveMsg {
        None.into()
    }
}

impl Drop for ThreadInner {
    fn drop(&mut self) {
        // direct-cb-call: the thread's destructor, not a callback wrapper.
        (self.thread_destructor_fn.cb)(self);
    }
}

/// The shell's wake for its event loop (`set_thread_wake`). Called from the worker's
/// thread after it sent the UI thread a message or ended, so the write-back runs at
/// once instead of at the next poll.
///
/// KEPT process-wide: a worker is created by user code through the C API
/// (`Thread::create`) before any window sees it, so nothing on its thread holds a
/// handle to a window or an app; the loop it wakes is the process's one, and the
/// wake itself is a context-free `extern "C" fn()` (a main-queue dispatch, a posted
/// message, a pipe write).
#[cfg(feature = "std")]
static THREAD_WAKE: Mutex<Option<extern "C" fn()>> = Mutex::new(None);

/// Set while a wake is on its way to the UI thread and its poll has not run yet:
/// a worker that sends a thousand messages in a burst wakes the loop once. KEPT
/// process-wide with [`THREAD_WAKE`], whose coalescing it is.
#[cfg(feature = "std")]
static THREAD_WAKE_PENDING: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// Installs the function that wakes the shell's event loop when a worker sent the UI
/// thread something or ended (`None` removes it). The function is called on the
/// worker's thread and must only post to the UI thread (a main-queue dispatch, a
/// posted message, a pipe write); there the shell polls its windows' threads and
/// then calls [`take_thread_wake`]. While one is installed a window needs no frame
/// poll for its workers (`LayoutWindow::thread_poll_needed`).
#[cfg(feature = "std")]
pub fn set_thread_wake(wake: Option<extern "C" fn()>) {
    if let Ok(mut slot) = THREAD_WAKE.lock() {
        *slot = wake;
    }
}

/// The installed thread wake, if any ([`set_thread_wake`]).
#[cfg(feature = "std")]
fn installed_thread_wake() -> Option<extern "C" fn()> {
    THREAD_WAKE.lock().ok().and_then(|slot| *slot)
}

/// Whether a shell installed a thread wake ([`set_thread_wake`]).
#[cfg(feature = "std")]
#[must_use]
pub fn thread_wake_installed() -> bool {
    installed_thread_wake().is_some()
}

/// Without std no worker runs, so nothing ever needs waking.
#[cfg(not(feature = "std"))]
#[must_use]
pub const fn thread_wake_installed() -> bool {
    false
}

/// The UI thread's side of a wake: call it before polling the threads. Returns
/// whether a wake was pending; the next send after this wakes the loop again.
#[cfg(feature = "std")]
#[must_use]
pub fn take_thread_wake() -> bool {
    THREAD_WAKE_PENDING.swap(false, core::sync::atomic::Ordering::SeqCst)
}

/// Called on a worker's thread after it sent the UI thread a message, answered a request
/// (`request::defer`) or ended: calls the installed wake, once per poll the UI thread has
/// not run yet.
#[cfg(feature = "std")]
pub(crate) fn wake_ui_thread() {
    let Some(wake) = installed_thread_wake() else {
        return;
    };
    if THREAD_WAKE_PENDING.swap(true, core::sync::atomic::Ordering::SeqCst) {
        return;
    }
    wake();
}

/// How long `default_thread_destructor_fn` waits for a worker to acknowledge
/// `TerminateThread` before detaching it: 200 steps x 10ms = 2s.
///
/// Module scope rather than inside the function because clippy's
/// `items_after_statements` is denied here — an item declared mid-body reads as
/// if it were scoped to that point when it is not.
#[cfg(feature = "std")]
const THREAD_TERMINATE_GRACE_STEPS: u32 = 200;

// Default callback implementations for std
#[cfg(feature = "std")]
extern "C" fn default_thread_destructor_fn(thread: *mut ThreadInner) {
    let thread = unsafe { &mut *thread };

    // Sent to every worker, including a job on a `ThreadPool` worker that has
    // not started yet: it can then skip its work entirely.
    drop(thread.sender.send(ThreadSendMsg::TerminateThread));

    // A job on a `ThreadPool` worker has no handle: the OS thread is shared, so
    // there is nothing to join.
    if let Some(thread_handle) = thread.thread_handle.take() {
        // BOUNDED wait, then DETACH. This was an unconditional
        // `thread_handle.join()`, which hangs forever whenever the worker does
        // not observe `TerminateThread` — and a worker blocked in a device read
        // (v4l2, ALSA) or on a different channel never does.
        //
        // Measured on the published 0.2.0 azul-self-test-linux: after the
        // window closed and the Wayland display was disconnected, the main
        // thread sat in `pthread_join` on an unnamed worker while 22 other
        // threads idled. `App::run()` never returned, so the process never
        // reached `std::process::exit()` in main and had to be killed. The demo
        // advertises "exits on its own (~4s)".
        //
        // `dropcheck` already tells us what we need: the worker holds an Arc
        // whose Weak lives here, so `strong_count() == 0` means it has actually
        // finished and the join will return immediately. If it has not finished
        // within the grace period we DROP the handle instead, which detaches the
        // thread. A detached thread cannot block `process::exit`, and shutting
        // down is precisely when refusing to wait is correct: the alternative on
        // display is a hang, which users read as a crash.
        //
        // Spin on a sleep rather than `Instant`: this file is compiled for wasm
        // and the clockless targets, where the strict `Instant` gate is 0.
        let mut finished = thread.dropcheck.strong_count() == 0;
        let mut waited = 0_u32;
        while !finished && waited < THREAD_TERMINATE_GRACE_STEPS {
            thread::sleep(core::time::Duration::from_millis(10));
            waited += 1;
            finished = thread.dropcheck.strong_count() == 0;
        }

        if finished {
            drop(thread_handle.join()); // returns immediately; ignore the result
        } else {
            // Detached. Say so — a silently leaked worker is how a "why is this
            // slow to exit" question becomes unanswerable.
            eprintln!(
                "[azul][thread] a background thread did not acknowledge TerminateThread within \
                 {}ms and was DETACHED rather than joined. It will be torn down by process exit. \
                 If this recurs, that worker is blocking on something it cannot be interrupted \
                 from (a device read, or a channel other than its terminate channel).",
                THREAD_TERMINATE_GRACE_STEPS * 10,
            );
            drop(thread_handle);
        }
    }
}

#[cfg(not(feature = "std"))]
extern "C" fn default_thread_destructor_fn(_thread: *mut ThreadInner) {}

#[cfg(feature = "std")]
extern "C" fn library_send_thread_msg_fn(
    sender: *const core::ffi::c_void,
    msg: ThreadSendMsg,
) -> bool {
    unsafe { &*sender.cast::<Sender<ThreadSendMsg>>() }
        .send(msg)
        .is_ok()
}

#[cfg(not(feature = "std"))]
extern "C" fn library_send_thread_msg_fn(
    _sender: *const core::ffi::c_void,
    _msg: ThreadSendMsg,
) -> bool {
    false
}

#[cfg(feature = "std")]
extern "C" fn library_receive_thread_msg_fn(
    receiver: *const core::ffi::c_void,
) -> OptionThreadReceiveMsg {
    unsafe { &*receiver.cast::<Receiver<ThreadReceiveMsg>>() }
        .try_recv()
        .ok()
        .into()
}

#[cfg(not(feature = "std"))]
extern "C" fn library_receive_thread_msg_fn(
    _receiver: *const core::ffi::c_void,
) -> OptionThreadReceiveMsg {
    None.into()
}

#[cfg(feature = "std")]
extern "C" fn default_send_thread_msg_fn(
    sender: *const core::ffi::c_void,
    msg: ThreadReceiveMsg,
) -> bool {
    let sent = unsafe { &*sender.cast::<Sender<ThreadReceiveMsg>>() }
        .send(msg)
        .is_ok();
    if sent {
        wake_ui_thread();
    }
    sent
}

#[cfg(not(feature = "std"))]
extern "C" fn default_send_thread_msg_fn(
    _sender: *const core::ffi::c_void,
    _msg: ThreadReceiveMsg,
) -> bool {
    false
}

#[cfg(feature = "std")]
extern "C" fn default_receive_thread_msg_fn(
    receiver: *const core::ffi::c_void,
) -> OptionThreadSendMsg {
    unsafe { &*receiver.cast::<Receiver<ThreadSendMsg>>() }
        .try_recv()
        .ok()
        .into()
}

#[cfg(not(feature = "std"))]
extern "C" fn default_receive_thread_msg_fn(
    _receiver: *const core::ffi::c_void,
) -> OptionThreadSendMsg {
    None.into()
}

#[cfg(feature = "std")]
extern "C" fn default_check_thread_finished(dropcheck: *const core::ffi::c_void) -> bool {
    let weak = unsafe { &*dropcheck.cast::<alloc::sync::Weak<()>>() };
    weak.upgrade().is_none()
}

#[cfg(not(feature = "std"))]
extern "C" fn default_check_thread_finished(_dropcheck: *const core::ffi::c_void) -> bool {
    true
}

#[cfg(feature = "std")]
const extern "C" fn thread_sender_drop(_: *mut ThreadSenderInner) {}

#[cfg(not(feature = "std"))]
extern "C" fn thread_sender_drop(_: *mut ThreadSenderInner) {}

#[cfg(feature = "std")]
const extern "C" fn thread_receiver_drop(_: *mut ThreadReceiverInner) {}

#[cfg(not(feature = "std"))]
extern "C" fn thread_receiver_drop(_: *mut ThreadReceiverInner) {}

/// Function that creates a new Thread object
pub type CreateThreadCallbackType = extern "C" fn(RefAny, RefAny, ThreadCallback) -> Thread;

#[repr(C)]
pub struct CreateThreadCallback {
    pub cb: CreateThreadCallbackType,
}

impl_callback_traits!(CreateThreadCallback);
impl Copy for CreateThreadCallback {}

/// Create a new thread using the standard library
#[cfg(feature = "std")]
#[must_use]
pub extern "C" fn create_thread_libstd(
    thread_initialize_data: RefAny,
    writeback_data: RefAny,
    callback: ThreadCallback,
) -> Thread {
    // The OS thread carries the address of its callback in its name, so a diagnostic about a
    // worker that did not stop (`StoppingWorkers::join_all_within`), a debugger and `ps` say which
    // worker it is.
    let name = alloc::format!("azul-worker-{:x}", callback.cb as usize);
    build_thread(thread_initialize_data, writeback_data, callback, |job| {
        Some(
            thread::Builder::new()
                .name(name)
                .spawn(job)
                .expect("the OS refused a thread for the worker"),
        )
    })
}

/// A job handed to [`build_thread`]'s spawner: the worker body, ready to run on
/// whichever OS thread the spawner picks.
#[cfg(feature = "std")]
type ThreadJob = Box<dyn FnOnce() + Send + 'static>;

/// The channels, finish check and destructor every `Thread` needs, around a
/// body that `spawn` starts. `spawn` returns the `JoinHandle` when the body got
/// an OS thread of its own, `None` when it runs on a thread it does not own (a
/// [`ThreadPool`] worker).
#[cfg(feature = "std")]
fn build_thread(
    thread_initialize_data: RefAny,
    writeback_data: RefAny,
    callback: ThreadCallback,
    spawn: impl FnOnce(ThreadJob) -> Option<JoinHandle<()>>,
) -> Thread {
    let (sender_receiver, receiver_receiver) = channel::<ThreadReceiveMsg>();
    let mut sender_receiver = ThreadSender::new(ThreadSenderInner {
        ptr: Box::new(sender_receiver),
        send_fn: ThreadSendCallback {
            cb: default_send_thread_msg_fn,
        },
        destructor: ThreadSenderDestructorCallback {
            cb: thread_sender_drop,
        },
    });
    // Set the ctx from the callback for FFI
    sender_receiver.ctx = callback.ctx.clone();

    let (sender_sender, receiver_sender) = channel::<ThreadSendMsg>();
    let worker_listening = azul_core::task::ListenMark::default();
    let mut receiver_sender = ThreadReceiver::new(ThreadReceiverInner {
        ptr: Box::new(receiver_sender),
        recv_fn: ThreadRecvCallback {
            cb: default_receive_thread_msg_fn,
        },
        destructor: ThreadReceiverDestructorCallback {
            cb: thread_receiver_drop,
        },
        listening: worker_listening.clone(),
    });
    // Set the ctx from the callback for FFI
    receiver_sender.ctx = callback.ctx.clone();

    let thread_check = Arc::new(());
    let dropcheck = Arc::downgrade(&thread_check);

    let thread_handle = spawn(Box::new(move || {
        // `thread_check` is captured BY MOVE, so it stays alive for the whole
        // body; dropping it here is what makes `dropcheck.upgrade()` start
        // returning `None`, i.e. signals that the thread has finished.
        callback.invoke(thread_initialize_data, sender_receiver, receiver_sender);
        drop(thread_check);
        // The UI thread retires a finished worker on its next poll: wake it for that.
        wake_ui_thread();
    }));

    let thread_handle: Box<Option<JoinHandle<()>>> = Box::new(thread_handle);
    let sender: Box<Sender<ThreadSendMsg>> = Box::new(sender_sender);
    let receiver: Box<Receiver<ThreadReceiveMsg>> = Box::new(receiver_receiver);
    let dropcheck: Box<alloc::sync::Weak<()>> = Box::new(dropcheck);

    Thread::new(ThreadInner {
        thread_handle,
        sender,
        receiver,
        writeback_data,
        dropcheck,
        thread_destructor_fn: ThreadDestructorCallback {
            cb: default_thread_destructor_fn,
        },
        check_thread_finished_fn: CheckThreadFinishedCallback {
            cb: default_check_thread_finished,
        },
        send_thread_msg_fn: LibrarySendThreadMsgCallback {
            cb: library_send_thread_msg_fn,
        },
        receive_thread_msg_fn: LibraryReceiveThreadMsgCallback {
            cb: library_receive_thread_msg_fn,
        },
        wants_frame_ticks: false,
        worker_listening,
    })
}

#[cfg(not(feature = "std"))]
pub extern "C" fn create_thread_libstd(
    _thread_initialize_data: RefAny,
    _writeback_data: RefAny,
    _callback: ThreadCallback,
) -> Thread {
    Thread {
        ptr: core::ptr::null(),
        run_destructor: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn test_writeback_callback(
        _thread_data: RefAny,
        _writeback_data: RefAny,
        _callback_info: CallbackInfo,
    ) -> Update {
        Update::DoNothing
    }

    #[test]
    fn test_writeback_callback_creation() {
        let callback = WriteBackCallback::new(test_writeback_callback);
        assert_eq!(
            callback.cb as *const () as usize,
            test_writeback_callback as *const () as usize
        );
    }

    #[test]
    fn test_writeback_callback_clone() {
        let callback = WriteBackCallback::new(test_writeback_callback);
        let cloned = callback.clone();
        assert_eq!(callback, cloned);
    }
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Optional Thread type for API compatibility
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum OptionThread {
    None,
    Some(Thread),
}

impl From<Option<Thread>> for OptionThread {
    fn from(o: Option<Thread>) -> Self {
        o.map_or_else(|| Self::None, Self::Some)
    }
}

impl OptionThread {
    #[must_use]
    pub fn into_option(self) -> Option<Thread> {
        match self {
            Self::None => None,
            Self::Some(t) => Some(t),
        }
    }
}

/// Reference-counted worker thread pool for bounding concurrent background tasks.
/// Workers stop automatically once the queue is empty and all clones are dropped.
#[derive(Debug)]
#[repr(C)]
pub struct ThreadPool {
    /// Opaque pointer to the underlying `ThreadPool` state.
    #[cfg(feature = "std")]
    pub ptr: Box<Arc<ThreadPoolInner>>,
    #[cfg(not(feature = "std"))]
    pub ptr: *const core::ffi::c_void,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

/// The shared state behind a [`ThreadPool`] handle.
#[cfg(feature = "std")]
#[derive(Debug)]
pub struct ThreadPoolInner {
    /// Queue into the workers. `None` where no worker could be started (a
    /// target without threads): jobs then get a thread of their own.
    queue: Option<Mutex<Sender<ThreadJob>>>,
    threads: usize,
}

impl Clone for ThreadPool {
    fn clone(&self) -> Self {
        Self {
            #[cfg(feature = "std")]
            ptr: self.ptr.clone(),
            #[cfg(not(feature = "std"))]
            ptr: self.ptr,
            run_destructor: true,
        }
    }
}

impl Drop for ThreadPool {
    fn drop(&mut self) {
        self.run_destructor = false;
    }
}

/// Two handles are equal when they share the same workers.
impl PartialEq for ThreadPool {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(feature = "std")]
        {
            Arc::ptr_eq(&self.ptr, &other.ptr)
        }
        #[cfg(not(feature = "std"))]
        {
            core::ptr::eq(self.ptr, other.ptr)
        }
    }
}

impl ThreadPool {
    /// Start a pool of `threads` workers (at least one).
    ///
    /// # Arguments
    ///
    /// * `threads` - Threads value as `usize` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ThreadPool` instance ready for configuration or use.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn create(threads: usize) -> Self {
        let threads = threads.max(1);
        let (sender, receiver) = channel::<ThreadJob>();
        let receiver = Arc::new(Mutex::new(receiver));
        let mut started = 0;
        for i in 0..threads {
            let receiver = Arc::clone(&receiver);
            let worker = thread::Builder::new()
                .name(alloc::format!("azul-pool-{i}"))
                .spawn(move || loop {
                    // Hold the lock only while waiting, never while running a job.
                    let job = match receiver.lock() {
                        Ok(queue) => queue.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else {
                        return; // every handle dropped and the queue drained
                    };
                    // A panicking job must not take the worker down with it.
                    drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)));
                });
            if worker.is_ok() {
                started += 1;
            }
        }
        Self {
            ptr: Box::new(Arc::new(ThreadPoolInner {
                queue: (started > 0).then(|| Mutex::new(sender)),
                threads: started,
            })),
            run_destructor: true,
        }
    }

    #[cfg(not(feature = "std"))]
    pub fn create(_threads: usize) -> Self {
        Self {
            ptr: core::ptr::null(),
            run_destructor: false,
        }
    }

    /// How many workers are running (0 where the target cannot start threads).
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    #[must_use]
    pub fn thread_count(&self) -> usize {
        #[cfg(feature = "std")]
        {
            self.ptr.threads
        }
        #[cfg(not(feature = "std"))]
        {
            0
        }
    }

    /// Like `Thread::create`, but the body runs on one of this pool's workers
    /// instead of a new OS thread. Hand the result to `CallbackInfo::add_thread`
    /// exactly like any other `Thread`.
    ///
    /// # Arguments
    ///
    /// * `thread_initialize_data` - Thread initialize data parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    /// * `writeback_data` - Writeback data parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ThreadCallback` invoked by `ThreadPool::create_thread` (`ThreadCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `Thread` value from `ThreadPool::create_thread`.
    #[must_use]
    pub fn create_thread<C: Into<ThreadCallback>>(
        &self,
        thread_initialize_data: RefAny,
        writeback_data: RefAny,
        callback: C,
    ) -> Thread {
        #[cfg(feature = "std")]
        {
            let Some(queue) = self.ptr.queue.as_ref() else {
                return Thread::create(thread_initialize_data, writeback_data, callback);
            };
            build_thread(
                thread_initialize_data,
                writeback_data,
                callback.into(),
                |job| {
                    if let Ok(queue) = queue.lock() {
                        // The workers only stop once every handle is gone, and
                        // `self` is one, so the queue is still open here.
                        drop(queue.send(job));
                    }
                    None
                },
            )
        }
        #[cfg(not(feature = "std"))]
        {
            create_thread_libstd(thread_initialize_data, writeback_data, callback.into())
        }
    }
}

impl_option!(
    ThreadPool,
    OptionThreadPool,
    copy = false,
    [Debug, Clone, PartialEq]
);

// ============================================================================
// Generated adversarial tests
// ============================================================================

#[cfg(all(test, feature = "std"))]
#[allow(clippy::too_many_lines, clippy::unreadable_literal)]
mod autotest_generated {
    use core::{
        hash::{Hash, Hasher},
        sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrd},
    };
    use std::{
        collections::{hash_map::DefaultHasher, BTreeMap},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{DomId, DomNodeId},
        geom::OptionLogicalPosition,
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        resources::RendererResources,
        styled_dom::NodeHierarchyItemId,
        window::{MonitorVec, RawWindowHandle},
    };
    use azul_css::{corety::EmptyStruct, system::SystemStyle};
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        window::LayoutWindow,
        window_state::FullWindowState,
    };

    // ------------------------------------------------------------------
    // Harness
    // ------------------------------------------------------------------

    /// Upper bound on a worker's non-blocking poll loop: `ThreadReceiver::recv` is
    /// `try_recv` under the hood, so a worker that waits for `TerminateThread` MUST
    /// be bounded or a lost message would hang the whole test binary.
    const MAX_WORKER_POLLS: usize = 10_000;

    fn hash_of<T: Hash>(value: &T) -> u64 {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    /// A live `ThreadSender` plus the receiving end of its channel.
    fn make_sender() -> (Receiver<ThreadReceiveMsg>, ThreadSender) {
        let (tx, rx) = channel::<ThreadReceiveMsg>();
        let sender = ThreadSender::new(ThreadSenderInner {
            ptr: Box::new(tx),
            send_fn: ThreadSendCallback {
                cb: default_send_thread_msg_fn,
            },
            destructor: ThreadSenderDestructorCallback {
                cb: thread_sender_drop,
            },
        });
        (rx, sender)
    }

    /// Drain every message currently queued on the main->worker side.
    fn drain(inner: &mut ThreadInner) -> Vec<ThreadReceiveMsg> {
        let mut out = Vec::new();
        while let OptionThreadReceiveMsg::Some(msg) = inner.receiver_try_recv() {
            out.push(msg);
        }
        out
    }

    /// Runs the thread destructor by hand (terminate + join), so every assertion
    /// after it observes a *finished* worker instead of racing one.
    fn join_worker(t: &Thread) {
        let mut guard = t.ptr.lock().expect("thread mutex must not be poisoned");
        default_thread_destructor_fn(core::ptr::from_mut::<ThreadInner>(&mut guard));
    }

    /// Builds a real `CallbackInfo` (the only way to exercise `WriteBackCallback::invoke`)
    /// over an otherwise-empty `LayoutWindow`.
    fn with_callback_info<R>(f: impl FnOnce(CallbackInfo) -> R) -> R {
        let layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState::default();
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;
        let system_callbacks = ExternalSystemCallbacks::rust_internal();

        let ref_data = CallbackInfoRefData {
            layout_window: &layout_window,
            renderer_resources: &renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &current_window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &system_callbacks,
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };
        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let info = CallbackInfo::new(
            &ref_data,
            &changes,
            DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::NONE,
            },
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );
        f(info)
    }

    // ------------------------------------------------------------------
    // Callback fixtures
    // ------------------------------------------------------------------

    static WB_THREAD_DATA: AtomicUsize = AtomicUsize::new(0);
    static WB_WRITEBACK_DATA: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn wb_record(
        mut thread_data: RefAny,
        mut writeback_data: RefAny,
        _callback_info: CallbackInfo,
    ) -> Update {
        if let Some(v) = thread_data.downcast_ref::<usize>() {
            WB_THREAD_DATA.store(*v, AtomicOrd::SeqCst);
        }
        if let Some(v) = writeback_data.downcast_ref::<usize>() {
            WB_WRITEBACK_DATA.store(*v, AtomicOrd::SeqCst);
        }
        Update::RefreshDomAllWindows
    }

    extern "C" fn wb_do_nothing(
        _thread_data: RefAny,
        _writeback_data: RefAny,
        _callback_info: CallbackInfo,
    ) -> Update {
        Update::DoNothing
    }

    /// A worker that exits immediately without ever touching its channels.
    extern "C" fn worker_quiet(_d: RefAny, _s: ThreadSender, _r: ThreadReceiver) {}

    /// A worker that pushes exactly one `Update` back to the main thread, then exits.
    extern "C" fn worker_send_update(_d: RefAny, mut sender: ThreadSender, _r: ThreadReceiver) {
        let _sent = sender.send(ThreadReceiveMsg::Update(Update::RefreshDom));
    }

    /// A worker that pushes one `WriteBack` message (the RefAny-carrying variant).
    extern "C" fn worker_send_writeback(_d: RefAny, mut sender: ThreadSender, _r: ThreadReceiver) {
        let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::new(
            wb_do_nothing as WriteBackCallbackType,
            RefAny::new(77_usize),
        )));
    }

    /// Generates a worker that echoes `Tick`s back until it is told to terminate.
    /// Each instance gets its own statics so tests can run in parallel without racing.
    macro_rules! terminating_worker {
        ($fn_name:ident, $ticks:ident, $terminated:ident) => {
            static $ticks: AtomicUsize = AtomicUsize::new(0);
            static $terminated: AtomicBool = AtomicBool::new(false);

            extern "C" fn $fn_name(
                _d: RefAny,
                mut sender: ThreadSender,
                mut receiver: ThreadReceiver,
            ) {
                for _ in 0..MAX_WORKER_POLLS {
                    match receiver.recv() {
                        OptionThreadSendMsg::Some(ThreadSendMsg::TerminateThread) => {
                            $terminated.store(true, AtomicOrd::SeqCst);
                            break;
                        }
                        OptionThreadSendMsg::Some(ThreadSendMsg::Tick) => {
                            $ticks.fetch_add(1, AtomicOrd::SeqCst);
                            let _sent = sender.send(ThreadReceiveMsg::Update(Update::RefreshDom));
                        }
                        OptionThreadSendMsg::Some(ThreadSendMsg::Custom(_)) => {
                            $ticks.fetch_add(1, AtomicOrd::SeqCst);
                        }
                        OptionThreadSendMsg::None => {
                            thread::sleep(std::time::Duration::from_millis(1));
                        }
                    }
                }
            }
        };
    }

    terminating_worker!(worker_wait_a, WAIT_A_TICKS, WAIT_A_TERMINATED);
    terminating_worker!(worker_wait_b, WAIT_B_TICKS, WAIT_B_TERMINATED);
    terminating_worker!(worker_wait_c, WAIT_C_TICKS, WAIT_C_TERMINATED);
    terminating_worker!(worker_wait_d, WAIT_D_TICKS, WAIT_D_TERMINATED);
    terminating_worker!(worker_wait_e, WAIT_E_TICKS, WAIT_E_TERMINATED);

    // ==================================================================
    // OptionThreadReceiveMsg — getters / predicates
    // ==================================================================

    #[test]
    fn option_thread_receive_msg_none_into_option_is_none() {
        assert!(OptionThreadReceiveMsg::None.into_option().is_none());
        assert!(OptionThreadReceiveMsg::None.as_ref().is_none());
    }

    #[test]
    fn option_thread_receive_msg_round_trips_through_from_and_into_option() {
        // Round-trip: Option -> OptionThreadReceiveMsg -> Option must be the identity.
        for update in [
            Update::DoNothing,
            Update::RefreshDom,
            Update::RefreshDomAllWindows,
        ] {
            let msg = ThreadReceiveMsg::Update(update);
            let ffi: OptionThreadReceiveMsg = Some(msg.clone()).into();
            assert_eq!(ffi.into_option(), Some(msg));
        }
        let empty: OptionThreadReceiveMsg = None.into();
        assert_eq!(empty, OptionThreadReceiveMsg::None);
        assert!(empty.into_option().is_none());
    }

    #[test]
    fn option_thread_receive_msg_as_ref_does_not_consume() {
        let opt = OptionThreadReceiveMsg::Some(ThreadReceiveMsg::Update(Update::RefreshDom));
        // as_ref() borrows: calling it repeatedly must keep returning the same payload.
        for _ in 0..3 {
            assert_eq!(
                opt.as_ref(),
                Some(&ThreadReceiveMsg::Update(Update::RefreshDom))
            );
        }
        // ... and the value is still intact afterwards.
        assert_eq!(
            opt.into_option(),
            Some(ThreadReceiveMsg::Update(Update::RefreshDom))
        );
    }

    #[test]
    fn option_thread_receive_msg_as_ref_handles_writeback_variant() {
        let opt = OptionThreadReceiveMsg::Some(ThreadReceiveMsg::WriteBack(
            ThreadWriteBackMsg::new(wb_do_nothing as WriteBackCallbackType, RefAny::new(1_usize)),
        ));
        let Some(ThreadReceiveMsg::WriteBack(inner)) = opt.as_ref() else {
            panic!("as_ref() must expose the WriteBack payload");
        };
        assert_eq!(
            inner.callback.cb as *const () as usize,
            wb_do_nothing as *const () as usize
        );
        assert!(opt.into_option().is_some());
    }

    #[test]
    fn option_thread_receive_msg_ord_and_hash_are_consistent() {
        let none = OptionThreadReceiveMsg::None;
        let some = OptionThreadReceiveMsg::Some(ThreadReceiveMsg::Update(Update::DoNothing));
        // Declaration order: None < Some.
        assert!(none < some);
        assert_eq!(none.cmp(&none), core::cmp::Ordering::Equal);
        // Eq => equal hashes.
        assert_eq!(hash_of(&none), hash_of(&OptionThreadReceiveMsg::None));
        assert_eq!(
            hash_of(&some),
            hash_of(&OptionThreadReceiveMsg::Some(ThreadReceiveMsg::Update(
                Update::DoNothing
            )))
        );
    }

    #[test]
    fn thread_receive_msg_orders_writeback_before_update() {
        let wb = ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::new(
            wb_do_nothing as WriteBackCallbackType,
            RefAny::new(0_usize),
        ));
        let up = ThreadReceiveMsg::Update(Update::DoNothing);
        assert!(wb < up, "variant order (WriteBack=0, Update=1) must decide");
        assert!(
            ThreadReceiveMsg::Update(Update::DoNothing)
                < ThreadReceiveMsg::Update(Update::RefreshDom)
        );
    }

    // ==================================================================
    // ThreadWriteBackMsg — constructor invariants
    // ==================================================================

    #[test]
    fn thread_write_back_msg_new_stores_both_fields() {
        let mut msg = ThreadWriteBackMsg::new(
            wb_do_nothing as WriteBackCallbackType,
            RefAny::new(0xDEAD_BEEF_usize),
        );
        assert_eq!(
            msg.callback.cb as *const () as usize,
            wb_do_nothing as *const () as usize
        );
        assert_eq!(
            msg.refany
                .downcast_ref::<usize>()
                .map(|v| *v)
                .expect("payload type must survive construction"),
            0xDEAD_BEEF_usize
        );
        // A fn-ptr-built callback carries no FFI ctx.
        assert_eq!(msg.callback.ctx, OptionRefAny::None);
    }

    #[test]
    fn thread_write_back_msg_new_accepts_both_into_impls() {
        // `C: Into<WriteBackCallback>` must accept a bare fn pointer *and* an
        // already-built WriteBackCallback; both must land on the same cb.
        let from_fn =
            ThreadWriteBackMsg::new(wb_record as WriteBackCallbackType, RefAny::new(1_usize));
        let from_struct =
            ThreadWriteBackMsg::new(WriteBackCallback::new(wb_record), RefAny::new(1_usize));
        assert_eq!(from_fn.callback, from_struct.callback);
    }

    #[test]
    fn thread_write_back_msg_clone_shares_payload_and_compares_equal() {
        // FIXED (this test previously pinned the opposite). `RefAny`'s equality no
        // longer includes `instance_id` — it keys on `sharing_info` alone (see the
        // comment on `RefAny` in core/src/refany.rs). So every type that transitively
        // contains a `RefAny` and derives `PartialEq` (ThreadWriteBackMsg,
        // ThreadReceiveMsg, OptionThreadReceiveMsg, ThreadSendMsg) now honours the
        // `a.clone() == a` contract, matching the shared heap payload.
        let msg =
            ThreadWriteBackMsg::new(wb_do_nothing as WriteBackCallbackType, RefAny::new(5_usize));
        let mut cloned = msg.clone();

        // Same callback, same underlying data ...
        assert_eq!(msg.callback, cloned.callback);
        assert_eq!(
            cloned.refany.downcast_ref::<usize>().map(|v| *v),
            Some(5_usize)
        );
        // ... and therefore `==`.
        assert_eq!(msg, cloned);
        // Two clones of the same message are equal to each other as well.
        assert_eq!(msg.clone(), msg.clone());
    }

    // ==================================================================
    // WriteBackCallback / ThreadCallback — fn-pointer identity semantics
    // ==================================================================

    #[test]
    fn writeback_callback_new_has_no_ctx_and_matches_fn_ptr() {
        let cb = WriteBackCallback::new(wb_record);
        assert_eq!(cb.ctx, OptionRefAny::None);
        assert_eq!(cb.cb as *const () as usize, wb_record as *const () as usize);
        // The From<fn ptr> impl must be equivalent to ::new.
        assert_eq!(
            cb,
            WriteBackCallback::from(wb_record as WriteBackCallbackType)
        );
    }

    #[test]
    fn writeback_callback_eq_ord_hash_key_off_the_fn_pointer_only() {
        let a = WriteBackCallback::new(wb_record);
        let b = WriteBackCallback::new(wb_record);
        let c = WriteBackCallback::new(wb_do_nothing);

        assert_eq!(a, b);
        assert_eq!(hash_of(&a), hash_of(&b));
        assert_eq!(a.cmp(&b), core::cmp::Ordering::Equal);

        assert_ne!(a, c);
        // Ord must be a strict total order: exactly one direction holds.
        assert!((a < c) ^ (c < a));
        assert_eq!(a.partial_cmp(&c), Some(a.cmp(&c)));

        // Clone preserves identity (no RefAny in the compared fields).
        assert_eq!(a, a.clone());
        assert_eq!(hash_of(&a), hash_of(&a.clone()));
    }

    #[test]
    fn writeback_callback_debug_does_not_panic() {
        let s = format!("{:?}", WriteBackCallback::new(wb_record));
        assert!(s.starts_with("WriteBackCallback {"), "got {s}");
    }

    #[test]
    fn writeback_callback_invoke_forwards_args_and_returns_callback_update() {
        WB_THREAD_DATA.store(0, AtomicOrd::SeqCst);
        WB_WRITEBACK_DATA.store(0, AtomicOrd::SeqCst);

        let cb = WriteBackCallback::new(wb_record);
        let update = with_callback_info(|info| {
            cb.invoke(RefAny::new(11_usize), RefAny::new(22_usize), info)
        });

        // The return value must be whatever the callback returned, unmodified.
        assert_eq!(update, Update::RefreshDomAllWindows);
        // ... and the two RefAnys must arrive in the documented order (not swapped).
        assert_eq!(WB_THREAD_DATA.load(AtomicOrd::SeqCst), 11);
        assert_eq!(WB_WRITEBACK_DATA.load(AtomicOrd::SeqCst), 22);
    }

    #[test]
    fn writeback_callback_invoke_is_repeatable() {
        let cb = WriteBackCallback::new(wb_do_nothing);
        with_callback_info(|info| {
            // CallbackInfo is Copy, so the same info can back several invocations.
            for _ in 0..4 {
                assert_eq!(
                    cb.invoke(RefAny::new(0_usize), RefAny::new(0_usize), info),
                    Update::DoNothing
                );
            }
        });
    }

    #[test]
    fn thread_callback_new_has_no_ctx_and_orders_by_fn_ptr() {
        let a = ThreadCallback::new(worker_quiet);
        let b = ThreadCallback::from(worker_quiet as ThreadCallbackType);
        let c = ThreadCallback::new(worker_send_update);

        assert_eq!(a.ctx, OptionRefAny::None);
        assert_eq!(a, b);
        assert_eq!(hash_of(&a), hash_of(&b));
        assert_ne!(a, c);
        assert!((a < c) ^ (c < a));
        assert_eq!(a, a.clone());
        assert!(format!("{a:?}").starts_with("ThreadCallback {"));
    }

    #[test]
    fn thread_send_callback_wrapper_traits_are_consistent() {
        // impl_callback_traits! generated Clone/Eq/Ord/Hash for the FFI wrappers.
        let a = ThreadSendCallback {
            cb: default_send_thread_msg_fn,
        };
        let b = a.clone();
        assert_eq!(a, b);
        assert_eq!(hash_of(&a), hash_of(&b));
        assert_eq!(a.cmp(&b), core::cmp::Ordering::Equal);
        assert!(format!("{a:?}").starts_with("ThreadSendCallback {"));
    }

    // ==================================================================
    // ThreadSender
    // ==================================================================

    #[test]
    fn thread_sender_send_delivers_the_exact_message() {
        let (rx, mut sender) = make_sender();
        assert!(sender.send(ThreadReceiveMsg::Update(Update::RefreshDom)));
        assert_eq!(
            rx.try_recv().ok(),
            Some(ThreadReceiveMsg::Update(Update::RefreshDom))
        );
        assert!(rx.try_recv().is_err(), "channel must now be empty");
    }

    #[test]
    fn thread_sender_send_returns_false_when_receiver_is_gone() {
        let (rx, mut sender) = make_sender();
        drop(rx);
        // Disconnected channel: must report failure, not panic.
        assert!(!sender.send(ThreadReceiveMsg::Update(Update::RefreshDom)));
        assert!(
            !sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::new(
                wb_do_nothing as WriteBackCallbackType,
                RefAny::new(0_usize),
            )))
        );
    }

    #[test]
    fn thread_sender_send_survives_a_poisoned_mutex() {
        let (rx, mut sender) = make_sender();
        let arc = Arc::clone(&*sender.ptr);
        let handle = thread::spawn(move || {
            let _guard = arc.lock().expect("mutex is fresh here");
            panic!("intentional poison");
        });
        assert!(handle.join().is_err(), "helper thread must have panicked");

        // ThreadSender::send does `.lock().ok()` — a poisoned lock must degrade to
        // `false`, never to an unwrap panic.
        assert!(!sender.send(ThreadReceiveMsg::Update(Update::RefreshDom)));
        // ... and nothing was actually pushed onto the channel.
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn thread_sender_get_ctx_is_none_by_default_and_clones_the_payload() {
        let (_rx, mut sender) = make_sender();
        assert_eq!(sender.get_ctx(), OptionRefAny::None);

        sender.ctx = OptionRefAny::Some(RefAny::new(9_usize));
        let OptionRefAny::Some(mut ctx) = sender.get_ctx() else {
            panic!("get_ctx must hand back the ctx that was set");
        };
        assert_eq!(ctx.downcast_ref::<usize>().map(|v| *v), Some(9_usize));
        // get_ctx clones rather than moves: the sender still holds its ctx.
        assert!(matches!(sender.get_ctx(), OptionRefAny::Some(_)));
    }

    #[test]
    fn thread_sender_clone_shares_the_underlying_channel() {
        let (rx, mut sender) = make_sender();
        sender.ctx = OptionRefAny::Some(RefAny::new(3_usize));
        let mut cloned = sender.clone();

        assert!(sender.send(ThreadReceiveMsg::Update(Update::DoNothing)));
        assert!(cloned.send(ThreadReceiveMsg::Update(Update::RefreshDom)));

        // Both endpoints feed the same channel, in order.
        assert_eq!(
            rx.try_recv().ok(),
            Some(ThreadReceiveMsg::Update(Update::DoNothing))
        );
        assert_eq!(
            rx.try_recv().ok(),
            Some(ThreadReceiveMsg::Update(Update::RefreshDom))
        );
        // The FFI ctx survives the clone.
        assert!(matches!(cloned.get_ctx(), OptionRefAny::Some(_)));
    }

    // ==================================================================
    // Private FFI callbacks — the raw-pointer trampolines
    // ==================================================================

    #[test]
    fn default_send_thread_msg_fn_reports_disconnect_instead_of_panicking() {
        let (tx, rx) = channel::<ThreadReceiveMsg>();
        let tx_ptr =
            core::ptr::from_ref::<Sender<ThreadReceiveMsg>>(&tx).cast::<core::ffi::c_void>();

        assert!(default_send_thread_msg_fn(
            tx_ptr,
            ThreadReceiveMsg::Update(Update::RefreshDom)
        ));
        assert_eq!(
            rx.try_recv().ok(),
            Some(ThreadReceiveMsg::Update(Update::RefreshDom))
        );

        drop(rx);
        assert!(!default_send_thread_msg_fn(
            tx_ptr,
            ThreadReceiveMsg::Update(Update::RefreshDom)
        ));
    }

    #[test]
    fn library_send_thread_msg_fn_reports_disconnect_instead_of_panicking() {
        let (tx, rx) = channel::<ThreadSendMsg>();
        let tx_ptr = core::ptr::from_ref::<Sender<ThreadSendMsg>>(&tx).cast::<core::ffi::c_void>();

        assert!(library_send_thread_msg_fn(tx_ptr, ThreadSendMsg::Tick));
        assert!(library_send_thread_msg_fn(
            tx_ptr,
            ThreadSendMsg::Custom(RefAny::new(4_usize))
        ));
        assert_eq!(rx.try_recv().ok(), Some(ThreadSendMsg::Tick));
        assert!(matches!(rx.try_recv(), Ok(ThreadSendMsg::Custom(_))));

        drop(rx);
        assert!(!library_send_thread_msg_fn(
            tx_ptr,
            ThreadSendMsg::TerminateThread
        ));
    }

    #[test]
    fn library_receive_thread_msg_fn_is_non_blocking_on_empty_and_disconnected() {
        let (tx, rx) = channel::<ThreadReceiveMsg>();
        let rx_ptr =
            core::ptr::from_ref::<Receiver<ThreadReceiveMsg>>(&rx).cast::<core::ffi::c_void>();

        // Empty but connected: must return immediately with None (not block).
        assert_eq!(
            library_receive_thread_msg_fn(rx_ptr),
            OptionThreadReceiveMsg::None
        );

        tx.send(ThreadReceiveMsg::Update(Update::RefreshDomAllWindows))
            .expect("receiver is alive");
        assert_eq!(
            library_receive_thread_msg_fn(rx_ptr),
            OptionThreadReceiveMsg::Some(ThreadReceiveMsg::Update(Update::RefreshDomAllWindows))
        );

        // Disconnected: still None, still no panic, and it stays None.
        drop(tx);
        assert_eq!(
            library_receive_thread_msg_fn(rx_ptr),
            OptionThreadReceiveMsg::None
        );
        assert_eq!(
            library_receive_thread_msg_fn(rx_ptr),
            OptionThreadReceiveMsg::None
        );
    }

    #[test]
    fn default_receive_thread_msg_fn_is_non_blocking_on_empty_and_disconnected() {
        let (tx, rx) = channel::<ThreadSendMsg>();
        let rx_ptr =
            core::ptr::from_ref::<Receiver<ThreadSendMsg>>(&rx).cast::<core::ffi::c_void>();

        assert_eq!(
            default_receive_thread_msg_fn(rx_ptr),
            OptionThreadSendMsg::None
        );

        tx.send(ThreadSendMsg::TerminateThread)
            .expect("receiver is alive");
        assert_eq!(
            default_receive_thread_msg_fn(rx_ptr),
            OptionThreadSendMsg::Some(ThreadSendMsg::TerminateThread)
        );

        drop(tx);
        assert_eq!(
            default_receive_thread_msg_fn(rx_ptr),
            OptionThreadSendMsg::None
        );
    }

    #[test]
    fn default_check_thread_finished_tracks_the_dropcheck_arc() {
        let alive = Arc::new(());
        let weak = Arc::downgrade(&alive);
        let weak_ptr =
            core::ptr::from_ref::<alloc::sync::Weak<()>>(&weak).cast::<core::ffi::c_void>();

        // Strong ref still held by the (simulated) worker => not finished.
        assert!(!default_check_thread_finished(weak_ptr));
        drop(alive);
        // Worker gone => finished, and the answer is stable across calls.
        assert!(default_check_thread_finished(weak_ptr));
        assert!(default_check_thread_finished(weak_ptr));
    }

    #[test]
    fn sender_and_receiver_drop_stubs_ignore_their_argument() {
        // Both destructors are documented no-ops: they must never dereference the
        // pointer, so even a null one is safe to hand them.
        thread_sender_drop(core::ptr::null_mut::<ThreadSenderInner>());
        thread_receiver_drop(core::ptr::null_mut::<ThreadReceiverInner>());
    }

    // ==================================================================
    // Thread / create_thread_libstd — the live-worker paths
    // ==================================================================

    #[test]
    fn create_thread_libstd_runs_the_callback_and_delivers_its_message() {
        let t = create_thread_libstd(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            ThreadCallback::new(worker_send_update),
        );
        join_worker(&t);

        let mut guard = t.ptr.lock().expect("not poisoned");
        assert!(
            guard.is_finished(),
            "after join the dropcheck Arc must be gone"
        );
        assert_eq!(
            drain(&mut guard),
            vec![ThreadReceiveMsg::Update(Update::RefreshDom)]
        );
    }

    #[test]
    fn thread_create_delivers_a_writeback_message_intact() {
        let t = Thread::create(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            worker_send_writeback as ThreadCallbackType,
        );
        join_worker(&t);

        let mut guard = t.ptr.lock().expect("not poisoned");
        let msgs = drain(&mut guard);
        assert_eq!(msgs.len(), 1);
        let ThreadReceiveMsg::WriteBack(wb) = &msgs[0] else {
            panic!("expected a WriteBack message, got {:?}", msgs[0]);
        };
        assert_eq!(
            wb.callback.cb as *const () as usize,
            wb_do_nothing as *const () as usize
        );
        // The RefAny payload survived the channel hop between threads.
        let mut payload = wb.refany.clone();
        assert_eq!(payload.downcast_ref::<usize>().map(|v| *v), Some(77_usize));
    }

    #[test]
    fn quiet_worker_leaves_the_receive_queue_empty() {
        let t = Thread::create(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            worker_quiet as ThreadCallbackType,
        );
        join_worker(&t);

        let mut guard = t.ptr.lock().expect("not poisoned");
        // try_recv on a worker that sent nothing must be None, never a block/panic.
        assert!(drain(&mut guard).is_empty());
        assert_eq!(guard.receiver_try_recv(), OptionThreadReceiveMsg::None);
    }

    #[test]
    fn thread_destructor_is_idempotent() {
        let t = create_thread_libstd(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            ThreadCallback::new(worker_send_update),
        );
        // Running the destructor twice by hand must not double-join (which would
        // panic / abort); `thread_handle.take()` makes the second call a no-op.
        join_worker(&t);
        join_worker(&t);
        // ... and the real Drop impl will run it a third time when `t` goes away.
        drop(t);
    }

    #[test]
    fn thread_send_message_reaches_the_worker_in_order() {
        let t = Thread::create(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            worker_wait_a as ThreadCallbackType,
        );

        // The worker holds its ThreadReceiver alive, so every send must succeed.
        for _ in 0..3 {
            assert!(t.send_message(ThreadSendMsg::Tick));
        }
        assert!(t.send_message(ThreadSendMsg::Custom(RefAny::new(1_usize))));

        join_worker(&t); // queues TerminateThread behind the 4 messages, then joins

        assert!(WAIT_A_TERMINATED.load(AtomicOrd::SeqCst));
        assert_eq!(WAIT_A_TICKS.load(AtomicOrd::SeqCst), 4);

        let mut guard = t.ptr.lock().expect("not poisoned");
        assert!(guard.is_finished());
        // 3 Ticks echoed back; Custom is counted but not echoed.
        assert_eq!(drain(&mut guard).len(), 3);
    }

    #[test]
    fn thread_send_message_returns_false_once_the_worker_is_gone() {
        let t = Thread::create(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            worker_wait_b as ThreadCallbackType,
        );
        assert!(t.send_message(ThreadSendMsg::Tick));

        join_worker(&t); // worker exits, dropping its Receiver<ThreadSendMsg>

        assert!(WAIT_B_TERMINATED.load(AtomicOrd::SeqCst));
        // Disconnected channel: report false rather than panicking.
        assert!(!t.send_message(ThreadSendMsg::Tick));
        assert!(!t.send_message(ThreadSendMsg::TerminateThread));
    }

    #[test]
    fn thread_is_finished_is_false_while_the_worker_is_alive() {
        let t = Thread::create(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            worker_wait_c as ThreadCallbackType,
        );
        {
            // The dropcheck Arc is moved into the closure before spawn, so it is
            // alive from creation until the worker body returns: deterministic false.
            let guard = t.ptr.lock().expect("not poisoned");
            assert!(!guard.is_finished());
        }
        join_worker(&t);
        assert!(t.ptr.lock().expect("not poisoned").is_finished());
        assert!(WAIT_C_TERMINATED.load(AtomicOrd::SeqCst));
    }

    #[test]
    fn thread_clone_sender_shares_the_worker_channel() {
        let t = Thread::create(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            worker_wait_d as ThreadCallbackType,
        );
        let sender = t.clone_sender().expect("std build must hand back a Sender");
        // Same channel as `send_message`: both reach the worker's receiver, which
        // stays alive until it is told to terminate.
        assert!(sender.send(ThreadSendMsg::Tick).is_ok());
        assert!(t.send_message(ThreadSendMsg::Tick));
        drop(sender);

        join_worker(&t);
        assert!(WAIT_D_TERMINATED.load(AtomicOrd::SeqCst));
        assert_eq!(WAIT_D_TICKS.load(AtomicOrd::SeqCst), 2);
    }

    #[test]
    fn thread_send_message_and_clone_sender_survive_a_poisoned_mutex() {
        let t = Thread::create(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            worker_wait_e as ThreadCallbackType,
        );
        let arc = Arc::clone(&*t.ptr);
        let handle = thread::spawn(move || {
            let _guard = arc.lock().expect("mutex is fresh here");
            panic!("intentional poison");
        });
        assert!(handle.join().is_err(), "helper thread must have panicked");

        // Both accessors are `.lock()`-fallible by design; poison must degrade
        // gracefully, not unwind through the FFI boundary.
        assert!(!t.send_message(ThreadSendMsg::Tick));
        assert!(t.clone_sender().is_none());

        // Teardown still works: Mutex::drop hands out the inner value regardless of
        // poison, so the Drop impl can still terminate + join the worker.
        drop(t);
        assert!(WAIT_E_TERMINATED.load(AtomicOrd::SeqCst));
    }

    #[test]
    fn thread_clone_shares_the_same_inner_state() {
        let t = create_thread_libstd(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            ThreadCallback::new(worker_quiet),
        );
        let cloned = t.clone();
        assert_eq!(Arc::strong_count(&*t.ptr), 2, "clone must be shallow");
        assert!(cloned.run_destructor);

        join_worker(&t);
        // The clone sees the same (now finished) ThreadInner.
        assert!(cloned.ptr.lock().expect("not poisoned").is_finished());
        drop(cloned);
        drop(t);
    }

    #[test]
    fn option_thread_into_option_round_trips() {
        assert!(OptionThread::None.into_option().is_none());

        let t = create_thread_libstd(
            RefAny::new(0_usize),
            RefAny::new(0_usize),
            ThreadCallback::new(worker_quiet),
        );
        let opt: OptionThread = Some(t).into();
        let recovered = opt.into_option().expect("Some must round-trip to Some");
        join_worker(&recovered);
        assert!(recovered.ptr.lock().expect("not poisoned").is_finished());
    }
}

#[cfg(all(test, feature = "std"))]
mod thread_pool_tests {
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);
    static DONE: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn busy(_: RefAny, _: ThreadSender, _: ThreadReceiver) {
        let now = RUNNING.fetch_add(1, Ordering::SeqCst) + 1;
        PEAK.fetch_max(now, Ordering::SeqCst);
        thread::sleep(core::time::Duration::from_millis(20));
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        DONE.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn a_pool_runs_every_job_but_never_more_than_its_workers_at_once() {
        let pool = ThreadPool::create(2);
        assert_eq!(pool.thread_count(), 2);
        let threads: Vec<Thread> = (0..6)
            .map(|_| pool.create_thread(RefAny::new(()), RefAny::new(()), ThreadCallback::new(busy)))
            .collect();

        let finished = |t: &Thread| t.ptr.lock().is_ok_and(|inner| inner.is_finished());
        let mut waited = 0;
        while !threads.iter().all(finished) && waited < 500 {
            thread::sleep(core::time::Duration::from_millis(10));
            waited += 1;
        }

        assert!(threads.iter().all(finished), "every queued job must run");
        assert_eq!(DONE.load(Ordering::SeqCst), 6);
        let peak = PEAK.load(Ordering::SeqCst);
        assert!((1..=2).contains(&peak), "ran {peak} jobs at once on 2 workers");
    }

    #[test]
    fn clones_share_the_workers() {
        let pool = ThreadPool::create(3);
        assert_eq!(pool.clone(), pool);
        assert_ne!(ThreadPool::create(3), pool);
        assert_eq!(ThreadPool::create(0).thread_count(), 1, "at least one worker");
    }
}

impl azul_core::host_invoker::HostCtxCarrier for ThreadSender {
    fn install_host_ctx(&mut self, ctx: &OptionRefAny) {
        self.ctx = ctx.clone();
    }
}
