//! The two entry points of the request queue that the web build lifts with the app (B3 R4).
//!
//! The queue of `azul_layout::request` is a static of the app image. In the web build that image
//! is lifted, and its statics live in the linear memory every lifted module shares. `azul-mini.wasm`
//! is a lift of its own with its own statics, so it must not call `request::answer` or
//! `request::take_completed` itself: it calls these two functions, which are lifted like callback
//! wrappers (`signature_for_callback_kind("RequestHostAnswer" / "RequestPump")`), through the
//! shared table:
//!
//! - [`AzRequest_hostAnswer`]: the page's answer to a request it got from `__az_host_request`.
//! - [`AzRequest_pump`]: delivers every completed request: its `ResumeCallback` runs once, as a fresh
//!   activation, and the strongest `Update` comes back in the encoding of a dispatch.
//!
//! Both are plain native functions as well, which is what the tests call.
//!
//! ## The `CallbackInfo` of a resume
//!
//! The desktop builds the resume's `CallbackInfo` from the window that pumps
//! (`LayoutWindow::run_completed_requests`). The web has no window in the lifted image: a DOM
//! callback today gets the event buffer where its `CallbackInfo` goes. The pump does the closest
//! thing: mini passes a zeroed buffer, read here as the `CallbackInfo` (no window, no hit node, no
//! cursor). A resume on the web may change its own data and return `RefreshDom`; a `CallbackInfo`
//! method that reads the window reads nothing meaningful.

use core::ffi::c_void;

use azul_core::{callbacks::Update, refany::RefAny};
use azul_layout::{
    callbacks::{CallbackInfo, ResumeCallback, ResumeCallbackType},
    request::{self, CompletedRequest},
};

/// Set in the return of [`AzRequest_pump`] when a resume returned no valid `Update`: on the web,
/// its function is not among the pump module's indirect targets, and the unmatched dispatch came
/// back with whatever was in the return register. The low bits still carry the strongest valid
/// `Update`.
pub const REQUEST_PUMP_FAILED: u32 = 0x8000_0000;

/// The most rounds one [`AzRequest_pump`] drains. A resume that completes the next request at once
/// is delivered in the next round (FIFO, never inside the resume); the cap ends a chain that never
/// stops completing, and the rest waits for the next pump.
pub const MAX_PUMP_ROUNDS: usize = 64;

/// The bytes of an answer as mini hands them to [`AzRequest_hostAnswer`] through the table:
/// `__az_call_indirect` carries two `i64` and one `i32`, so the pointer and the length share one
/// `i64` (pointer low, length high). The wrapper (`Pcs::SplitI64`) splits it into the two argument
/// registers again.
#[must_use]
pub const fn pack_answer_bytes(ptr: u32, len: u32) -> u64 {
    ((len as u64) << 32) | ptr as u64
}

/// The inverse of [`pack_answer_bytes`]: `(ptr, len)`.
#[must_use]
pub const fn unpack_answer_bytes(packed: u64) -> (u32, u32) {
    (packed as u32, (packed >> 32) as u32)
}

/// The host's answer to the request `request_id`: `len` bytes at `message` (null for none), `ok = 0`
/// when the host had no handler or its work failed. Completes the request with its own decoder;
/// the next [`AzRequest_pump`] delivers it.
///
/// Returns `1` when the request was waiting, `0` for an id that is not (answered already, or never
/// handed to the host).
///
/// # Safety
///
/// `message` must point to `len` readable bytes, or be null.
#[no_mangle]
#[inline(never)]
pub unsafe extern "C" fn AzRequest_hostAnswer(
    request_id: u64,
    message: *const u8,
    len: usize,
    ok: u32,
) -> u32 {
    let bytes: &[u8] = if message.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: the caller passes `len` readable bytes at `message`.
        unsafe { core::slice::from_raw_parts(message, len) }
    };
    u32::from(request::answer(request_id, bytes, ok != 0))
}

/// Delivers every completed request, oldest first, in rounds until none is left (at most
/// [`MAX_PUMP_ROUNDS`]). Each resume gets the `CallbackInfo` read from `info` (zeroed when null; see
/// the module doc).
///
/// Returns the strongest `Update` as a dispatch encodes it (`0` nothing, `1` `RefreshDom`, `2`
/// `RefreshDomAllWindows`), with [`REQUEST_PUMP_FAILED`] set when a resume returned no valid
/// `Update`.
///
/// # Safety
///
/// `info` must be null or point to at least `size_of::<CallbackInfo>()` readable bytes that are a
/// valid `CallbackInfo` (all zero is one).
#[no_mangle]
#[inline(never)]
pub unsafe extern "C" fn AzRequest_pump(info: *const c_void) -> u32 {
    let mut out = 0u32;
    for _ in 0..MAX_PUMP_ROUNDS {
        let completed = request::take_completed();
        if completed.is_empty() {
            break;
        }
        // SAFETY: forwarded from the caller.
        out = merge_pump_results(out, unsafe { run_resumes(completed, info.cast::<u8>()) });
    }
    out
}

/// Two pump results as one: the stronger `Update`, and [`REQUEST_PUMP_FAILED`] when either has it.
#[must_use]
pub const fn merge_pump_results(a: u32, b: u32) -> u32 {
    let ua = a & !REQUEST_PUMP_FAILED;
    let ub = b & !REQUEST_PUMP_FAILED;
    let update = if ua > ub { ua } else { ub };
    update | ((a | b) & REQUEST_PUMP_FAILED)
}

/// Runs the resumes of `completed` in order and returns what [`AzRequest_pump`] returns for them.
///
/// # Safety
///
/// As [`AzRequest_pump`] for `info`.
pub unsafe fn run_resumes(completed: Vec<CompletedRequest>, info: *const u8) -> u32 {
    let mut update = Update::DoNothing;
    let mut failed = false;
    for completion in completed {
        let CompletedRequest {
            request_id: _,
            data,
            callback,
            result,
        } = completion;
        // SAFETY: forwarded from the caller.
        let info = unsafe { resume_info(info) };
        match invoke_resume(&callback, data, info, result) {
            0 => {}
            1 => update.max_self(Update::RefreshDom),
            2 => update.max_self(Update::RefreshDomAllWindows),
            _ => failed = true,
        }
    }
    let mut out = update as u32;
    if failed {
        out |= REQUEST_PUMP_FAILED;
    }
    out
}

/// The `CallbackInfo` a resume gets: read from `info`, or all zero for null.
unsafe fn resume_info(info: *const u8) -> CallbackInfo {
    if info.is_null() {
        // SAFETY: every field of `CallbackInfo` is valid all zero (raw pointers, ids, `None`).
        unsafe { core::mem::zeroed() }
    } else {
        // SAFETY: the caller passes a readable, valid `CallbackInfo` at `info`.
        unsafe { core::ptr::read_unaligned(info.cast::<CallbackInfo>()) }
    }
}

/// The resume's return word. A managed-language resume (a `ctx`) goes through `invoke`, which hands
/// it its context. A native one is called with its return read as the raw `u32` it is (`Update` is
/// a `repr(C)` enum): through the `Update` type a garbage word would be trusted as a valid variant,
/// and an unmatched indirect dispatch in the lifted pump returns exactly that.
fn invoke_resume(callback: &ResumeCallback, data: RefAny, info: CallbackInfo, result: RefAny) -> u32 {
    if callback.ctx.is_some() {
        return callback.invoke(data, info, result) as u32;
    }
    type RawResume = extern "C" fn(RefAny, CallbackInfo, RefAny) -> u32;
    // SAFETY: the same function with its `repr(C)` enum return read as the `u32` it is passed in.
    let raw = unsafe { core::mem::transmute::<ResumeCallbackType, RawResume>(callback.cb) };
    raw(data, info, result)
}

#[cfg(test)]
#[path = "request_entry_test.rs"]
mod request_entry_test;
