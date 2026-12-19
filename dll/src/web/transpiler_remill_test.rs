//! The wrapper shapes of the request entries (B3 R4) and of a resume (R5), and the mini exports
//! that forward to them.
//!
//! Paths go through `crate::web`, so the file also runs from `dll/tests/web_request_lift.rs`.

use crate::web::{
    transpiler_remill::{
        signature_for_callback_kind, signature_for_eventloop_fn, wrapper_wasm_params, Pcs,
    },
    EVENTLOOP_SYMBOLS, REQUEST_ENTRIES,
};

/// The table type of `__az_call_indirect`, through which mini calls a DOM callback and the two
/// request entries.
const CALL_INDIRECT_TYPE: [&str; 3] = ["i64", "i64", "i32"];

#[test]
fn the_request_entries_have_kinds_of_their_own_and_the_table_type_of_a_callback() {
    for (_, kind) in REQUEST_ENTRIES {
        let sig = signature_for_callback_kind(kind);
        assert_eq!(sig.kind, kind, "{kind} must not fall back to the Callback shape");
        assert_eq!(wrapper_wasm_params(&sig), CALL_INDIRECT_TYPE, "{kind}");
        assert!(matches!(sig.ret, Some(Pcs::Wreg { .. })), "{kind} returns a u32");
    }
    // the same type as a widget callback's wrapper, which is what the table slots hold
    assert_eq!(wrapper_wasm_params(&signature_for_callback_kind("Callback")), CALL_INDIRECT_TYPE);
}

#[test]
fn the_answer_entry_splits_pointer_and_length_and_the_pump_reads_only_the_info() {
    let answer = signature_for_callback_kind("RequestHostAnswer");
    assert!(matches!(answer.args[0], Pcs::GprI64 { .. }), "the request id, 64 bits");
    assert!(matches!(answer.args[1], Pcs::SplitI64 { .. }), "pointer and length in one i64");
    assert!(matches!(answer.args[2], Pcs::Wreg { .. }), "ok");
    if let Pcs::SplitI64 { lo_offset, hi_offset } = answer.args[1] {
        assert_ne!(lo_offset, hi_offset, "two registers");
    }

    let pump = signature_for_callback_kind("RequestPump");
    assert!(matches!(pump.args[0], Pcs::Ignored64));
    assert!(matches!(pump.args[1], Pcs::Ignored64));
    assert!(matches!(pump.args[2], Pcs::GprPtr32 { .. }), "the CallbackInfo buffer");
}

#[test]
fn a_resume_wrapper_takes_data_info_and_result() {
    let sig = signature_for_callback_kind("ResumeCallback");
    assert_eq!(sig.kind, "ResumeCallback");
    assert_eq!(wrapper_wasm_params(&sig), ["i64", "i64", "i32", "i64", "i64"]);
}

#[test]
fn mini_exports_the_request_forwarders_with_their_signatures() {
    for name in [
        "AzStartup_setRequestEntries",
        "AzStartup_answer",
        "AzStartup_pump",
        "AzStartup_getRequestStatus",
    ] {
        assert!(EVENTLOOP_SYMBOLS.contains(&name), "{name} is lifted into mini");
        assert!(signature_for_eventloop_fn(name).is_some(), "{name} has a wrapper signature");
    }
    let answer = signature_for_eventloop_fn("AzStartup_answer").expect("a signature");
    assert_eq!(
        wrapper_wasm_params(&answer),
        ["i32", "i64", "i32", "i32", "i32", "i32"],
        "(state, id, ptr, len, ok, out_len_ptr): the id is a BigInt in JS"
    );
    let pump = signature_for_eventloop_fn("AzStartup_pump").expect("a signature");
    assert_eq!(wrapper_wasm_params(&pump), ["i32", "i32"]);
}
