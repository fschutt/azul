//! The request entries the web build lifts, called natively: an answer completes the request, the
//! pump runs its resume once and returns its `Update`, an unknown id is refused, and a resume whose
//! return is no `Update` is reported instead of trusted.
//!
//! Paths go through `crate::web`, so the file also runs from `dll/tests/web_request_entry.rs`.

use azul_core::{callbacks::Update, refany::RefAny, task::RequestId};
use azul_layout::{
    callbacks::{CallbackInfo, ResumeCallback, ResumeCallbackType},
    request::{self, CompletedRequest},
};

use crate::web::request_entry::{
    merge_pump_results, pack_answer_bytes, run_resumes, unpack_answer_bytes, AzRequest_hostAnswer,
    AzRequest_pump, MAX_PUMP_ROUNDS, REQUEST_PUMP_FAILED,
};

/// What the echo host answered, as the decoder hands it to the resume.
struct Echoed {
    ok: bool,
    bytes: Vec<u8>,
}

/// The app's data: how often the resume ran and what it got.
#[derive(Default)]
struct Seen {
    runs: u32,
    last: Vec<u8>,
    last_ok: bool,
}

fn decode_echo(answer: &[u8], ok: bool) -> RefAny {
    RefAny::new(Echoed { ok, bytes: answer.to_vec() })
}

extern "C" fn on_echo(mut data: RefAny, _info: CallbackInfo, mut result: RefAny) -> Update {
    let (ok, bytes) = match result.downcast_ref::<Echoed>() {
        Some(echoed) => (echoed.ok, echoed.bytes.clone()),
        None => return Update::DoNothing,
    };
    if let Some(mut seen) = data.downcast_mut::<Seen>() {
        seen.runs += 1;
        seen.last = bytes;
        seen.last_ok = ok;
    }
    Update::RefreshDom
}

extern "C" fn says_nothing(_: RefAny, _: CallbackInfo, _: RefAny) -> Update {
    Update::DoNothing
}

extern "C" fn says_all_windows(_: RefAny, _: CallbackInfo, _: RefAny) -> Update {
    Update::RefreshDomAllWindows
}

/// A resume whose return word is no `Update`: what an unmatched indirect dispatch looks like.
extern "C" fn returns_garbage(_: RefAny, _: CallbackInfo, _: RefAny) -> u32 {
    0x5eed
}

fn garbage_resume() -> ResumeCallback {
    type Raw = extern "C" fn(RefAny, CallbackInfo, RefAny) -> u32;
    // SAFETY: the same ABI; the pump reads the return as a `u32`, which is the point of the test.
    ResumeCallback::create(unsafe { core::mem::transmute::<Raw, ResumeCallbackType>(returns_garbage) })
}

fn completed(callback: ResumeCallback) -> CompletedRequest {
    CompletedRequest {
        request_id: RequestId::unique(),
        data: RefAny::new(0u8),
        callback,
        result: RefAny::new(0u8),
    }
}

#[test]
fn an_answer_completes_the_request_and_the_pump_runs_its_resume_once() {
    // ONE test touches the process-wide queue: the pump drains everything, so a second one beside
    // it would take this one's completion.
    let data = RefAny::new(Seen::default());
    let id = request::host("echo", b"ping", data.clone(), ResumeCallback::create(on_echo), decode_echo);
    let posts = request::take_host_posts();
    assert!(
        posts.iter().any(|p| p.request_id == id.id && p.kind == "echo" && p.args == b"ping"),
        "the request reached the host: {posts:?}"
    );

    // nothing to deliver before the answer
    // SAFETY: null info is the zeroed `CallbackInfo`.
    assert_eq!(unsafe { AzRequest_pump(core::ptr::null()) }, 0);

    let answer = b"pong";
    // SAFETY: four readable bytes.
    let accepted = unsafe { AzRequest_hostAnswer(id.id, answer.as_ptr(), answer.len(), 1) };
    assert_eq!(accepted, 1, "the request was waiting");
    // SAFETY: as above.
    assert_eq!(
        unsafe { AzRequest_hostAnswer(id.id, answer.as_ptr(), answer.len(), 1) },
        0,
        "an answer is delivered once"
    );

    let info = [0u8; 256];
    // SAFETY: 256 zero bytes are a valid `CallbackInfo`.
    let update = unsafe { AzRequest_pump(info.as_ptr().cast()) };
    assert_eq!(update, Update::RefreshDom as u32, "the resume's Update in the dispatch encoding");
    let mut data = data;
    {
        let seen = data.downcast_ref::<Seen>().expect("the app's data");
        assert_eq!(seen.runs, 1, "the resume ran once");
        assert_eq!(seen.last, b"pong");
        assert!(seen.last_ok);
    }
    // SAFETY: as above.
    assert_eq!(unsafe { AzRequest_pump(core::ptr::null()) }, 0, "delivered once");
    assert_eq!(data.downcast_ref::<Seen>().expect("the app's data").runs, 1);

    // a failed host: ok = 0 reaches the decoder, which the resume sees
    let id = request::host("echo", b"", data.clone(), ResumeCallback::create(on_echo), decode_echo);
    let _ = request::take_host_posts();
    // SAFETY: null message, zero length.
    assert_eq!(unsafe { AzRequest_hostAnswer(id.id, core::ptr::null(), 0, 0) }, 1);
    // SAFETY: as above.
    assert_eq!(unsafe { AzRequest_pump(core::ptr::null()) }, Update::RefreshDom as u32);
    let seen = data.downcast_ref::<Seen>().expect("the app's data");
    assert_eq!(seen.runs, 2);
    assert!(!seen.last_ok && seen.last.is_empty());
}

#[test]
fn an_unknown_id_is_refused() {
    let never_handed_over = RequestId::unique().id;
    // SAFETY: two readable bytes.
    assert_eq!(unsafe { AzRequest_hostAnswer(never_handed_over, b"hi".as_ptr(), 2, 1) }, 0);
}

#[test]
fn the_pump_returns_the_strongest_update_of_its_resumes() {
    let resumes = vec![
        completed(ResumeCallback::create(says_nothing)),
        completed(ResumeCallback::create(says_all_windows)),
        completed(ResumeCallback::create(says_nothing)),
    ];
    // SAFETY: null info.
    assert_eq!(unsafe { run_resumes(resumes, core::ptr::null()) }, Update::RefreshDomAllWindows as u32);
    // SAFETY: as above.
    assert_eq!(unsafe { run_resumes(Vec::new(), core::ptr::null()) }, 0);
}

#[test]
fn a_resume_that_returns_no_update_is_reported_not_trusted() {
    let resumes = vec![
        completed(garbage_resume()),
        completed(ResumeCallback::create(says_all_windows)),
    ];
    // SAFETY: null info.
    let out = unsafe { run_resumes(resumes, core::ptr::null()) };
    assert_ne!(out & REQUEST_PUMP_FAILED, 0, "the garbage word is flagged");
    assert_eq!(out & !REQUEST_PUMP_FAILED, Update::RefreshDomAllWindows as u32, "the valid ones still count");
}

#[test]
fn pump_results_merge_to_the_stronger_update_and_keep_a_failure() {
    assert_eq!(merge_pump_results(0, 1), 1);
    assert_eq!(merge_pump_results(2, 1), 2);
    assert_eq!(merge_pump_results(REQUEST_PUMP_FAILED, 1), REQUEST_PUMP_FAILED | 1);
    assert_eq!(merge_pump_results(1, REQUEST_PUMP_FAILED | 2), REQUEST_PUMP_FAILED | 2);
    assert!(MAX_PUMP_ROUNDS >= 1);
}

#[test]
fn the_answer_bytes_travel_as_pointer_low_and_length_high() {
    let packed = pack_answer_bytes(0x0012_3456, 0x0000_0789);
    assert_eq!(packed, 0x0000_0789_0012_3456);
    assert_eq!(unpack_answer_bytes(packed), (0x0012_3456, 0x0000_0789));
    assert_eq!(unpack_answer_bytes(pack_answer_bytes(u32::MAX, u32::MAX)), (u32::MAX, u32::MAX));
}
