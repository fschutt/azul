//! Requests the host answers: parked with their decoder, handed over as one message, completed once by the
//! host's answer, delivered by the pump like every other request.

use azul_core::callbacks::Update;

use super::*;
use crate::callbacks::CallbackInfo;

extern "C" fn noop(_: RefAny, _: CallbackInfo, _: RefAny) -> Update {
    Update::DoNothing
}

/// The decoder of the tests: the answer's length when the host helped, `u32::MAX` when it could not.
fn length(answer: &[u8], ok: bool) -> RefAny {
    RefAny::new(if ok { u32::try_from(answer.len()).unwrap_or(u32::MAX - 1) } else { u32::MAX })
}

/// Empties what an earlier test on this harness thread left (the queue is per thread under tests).
fn fresh() {
    let _ = take_completed();
    let _ = take_host_posts();
    while let Some(id) = queue::with_queue(|q| q.host_pending.first().map(|p| p.request_id.id)) {
        let _ = answer(id, &[], false);
    }
    let _ = take_completed();
}

fn delivered_value(mut request: CompletedRequest) -> u32 {
    request.result.downcast_ref::<u32>().map(|r| *r).expect("a u32 result")
}

#[test]
fn a_host_request_is_handed_over_as_kind_and_args_and_waits_for_its_answer() {
    fresh();
    let id = host("echo", br#"{"text":"hi"}"#, RefAny::new(1u8), ResumeCallback::create(noop), length);
    assert!(id.is_valid());
    assert_eq!(
        take_host_posts(),
        vec![HostPost { request_id: id.id, kind: "echo".to_string(), args: br#"{"text":"hi"}"#.to_vec() }]
    );
    assert_eq!(host_pending_count(), 1);
    assert!(take_completed().is_empty(), "nothing is delivered before the host answers");
    assert!(answer(id.id, b"12345", true));
    assert_eq!(host_pending_count(), 0);
    let delivered = take_completed();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].request_id, id);
    assert_eq!(delivered_value(delivered.into_iter().next().expect("one")), 5);
}

#[test]
fn an_answer_is_delivered_once_and_an_unknown_id_is_refused() {
    fresh();
    let id = host("echo", b"", RefAny::new(1u8), ResumeCallback::create(noop), length);
    assert!(answer(id.id, b"x", true));
    assert!(!answer(id.id, b"x", true), "a second answer finds nothing waiting");
    assert!(!answer(RequestId::unique().id, b"x", true), "an id never handed over");
    assert_eq!(take_completed().len(), 1);
}

#[test]
fn a_host_that_could_not_help_still_completes_the_request_through_the_decoder() {
    fresh();
    let id = host("passkey.prf", b"{}", RefAny::new(1u8), ResumeCallback::create(noop), length);
    assert!(answer(id.id, b"ignored", false));
    assert_eq!(delivered_value(take_completed().into_iter().next().expect("one")), u32::MAX);
}

#[test]
fn answers_complete_in_the_order_they_arrive_behind_earlier_completions() {
    fresh();
    let cb = ResumeCallback::create(noop);
    let first = host("echo", b"", RefAny::new(1u8), cb.clone(), length);
    let second = host("echo", b"", RefAny::new(2u8), cb.clone(), length);
    let done = complete(RefAny::new(3u8), cb, 7u32);
    assert!(answer(second.id, b"22", true));
    assert!(answer(first.id, b"1", true));
    let order: Vec<RequestId> = take_completed().into_iter().map(|c| c.request_id).collect();
    assert_eq!(order, vec![done, second, first]);
}

#[test]
fn a_kind_the_host_cannot_name_is_answered_at_once_as_not_helped() {
    fresh();
    for kind in ["", "has space", "x".repeat(HOST_KIND_MAX + 1).as_str(), "zero\0byte"] {
        let id = host(kind, b"", RefAny::new(1u8), ResumeCallback::create(noop), length);
        assert!(id.is_valid());
        assert!(take_host_posts().is_empty(), "{kind:?} never reaches the host");
        assert_eq!(delivered_value(take_completed().into_iter().next().expect("one")), u32::MAX, "{kind:?}");
    }
    assert_eq!(host_pending_count(), 0);
}

#[test]
fn a_null_message_is_ignored_by_the_native_boundary() {
    fresh();
    __az_host_post(1, core::ptr::null(), 4);
    assert!(take_host_posts().is_empty());
}
