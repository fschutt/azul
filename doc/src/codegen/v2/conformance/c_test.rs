//! What the C program compares a variant's payload with: the value that went in, never a second
//! value made the same way.

use super::*;
use crate::codegen::v2::{
    build_ir_from_api,
    ir::{CodegenIR, FunctionKind},
};

/// The IR of api.json, its conformance plan, and the C program rendered from it.
fn rendered() -> (CodegenIR, ConformancePlan, String) {
    let api = crate::api::ApiData::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../api.json")).unwrap(),
    )
    .unwrap();
    let ir = build_ir_from_api(&api).unwrap();
    let plan = ConformancePlan::build(&ir);
    let program = render(&plan);
    (ir, plan, program)
}

/// The text of the function `check_variant_<n>` of the program.
fn case_body(program: &str, n: usize) -> &str {
    let start = program
        .find(&format!("static void check_variant_{n}(void)"))
        .expect("every variant case is rendered");
    let body = &program[start..];
    &body[..body.find("\n}\n").unwrap_or(body.len())]
}

/// `OptionTimer::Some(Timer)` read back through the union failed in the first CI run that reached
/// the conformance step (2026-11-25): the program compared the payload with a SECOND `Timer` made
/// by `AzTimer_createDefault()`. A `Timer` holds a `RefAny`, and a `RefAny` is equal to another
/// only when both are the same handle (`sharing_info`): two separately made `Timer`s are never
/// equal, whatever the offset the union reads the payload at. The check asked a question with the
/// answer "no" by construction. What went in is compared with a clone of what went in.
#[test]
fn the_payload_of_optiontimer_some_is_compared_with_a_clone_of_the_timer_that_went_in() {
    let (ir, plan, program) = rendered();
    let function = |class: &str, kind: FunctionKind| {
        ir.functions
            .iter()
            .find(|f| f.class_name == class && f.kind == kind)
            .map(|f| f.c_name.clone())
    };
    let clone = function("Timer", FunctionKind::DeepCopy).expect("a Timer can be cloned");
    let make = function("Timer", FunctionKind::Default).expect("a Timer has a Default");
    let n = plan
        .variants
        .iter()
        .position(|v| v.ty == "OptionTimer" && v.variant == "Some")
        .expect("OptionTimer::Some is in the plan");
    let body = case_body(&program, n);
    assert!(
        body.contains(&format!("{clone}(&arg)")),
        "the payload is not compared with a clone of the Timer that went in:\n{body}"
    );
    assert_eq!(
        body.matches(&format!("{make}()")).count(),
        1,
        "one Timer is made, and a clone of it is the expected value:\n{body}"
    );
}

/// The same for every variant that reads a payload back with `Az<Payload>_partialEq`: when the
/// payload type can be cloned (`Az<Payload>_clone`), the expected value is a clone of the one that
/// went into the constructor, not a fresh one.
#[test]
fn every_payload_that_can_be_cloned_is_compared_with_a_clone_of_what_went_in() {
    let (ir, plan, program) = rendered();
    let mut checked = 0usize;
    let mut fresh = Vec::new();
    for (n, v) in plan.variants.iter().enumerate() {
        let Some(PayloadCheck::PartialEq { .. }) = &v.payload_check else {
            continue;
        };
        let [payload] = v.args.as_slice() else {
            continue;
        };
        let Some(clone) = ir
            .functions
            .iter()
            .find(|f| f.class_name == payload.ty() && f.kind == FunctionKind::DeepCopy)
            .map(|f| f.c_name.clone())
        else {
            continue;
        };
        checked += 1;
        if !case_body(&program, n).contains(&format!("expected = {clone}(&arg);")) {
            fresh.push(format!("{}::{}", v.ty, v.variant));
        }
    }
    assert!(checked > 0, "no variant reads a clonable payload back");
    assert!(
        fresh.is_empty(),
        "{} of {checked} variant cases compare their payload with a fresh value, not with a clone \
         of the one that went in: {}",
        fresh.len(),
        fresh.iter().take(12).cloned().collect::<Vec<_>>().join(", ")
    );
}

/// The leak check reads libazul's process-wide byte count when this thread's count does not
/// balance (a case whose memory another thread frees), once the background threads are quiet. An
/// `App` starts a font scan that goes on after the App is gone, and the thread that saves its
/// result (`azul-font-cache-persist`) looks every 50 ms whether the scan is done. A quiet of 50 ms
/// - the first version - took a pause of the scan for its end, and the scan's memory, finished a
/// moment later, was a leak of 2 MB in "App derives" (seen in the first run of the program on a
/// machine with no font cache on disk yet). The quiet has to be longer than a few polls of that
/// thread.
#[test]
fn the_process_wide_byte_count_is_read_after_a_quiet_longer_than_the_font_savers_poll() {
    let (_ir, _plan, program) = rendered();
    let start = program
        .find("static int64_t settled_live_bytes(void)")
        .expect("the process-wide fallback of the leak check is rendered");
    let body = &program[start..];
    let body = &body[..body.find("\n}\n").expect("its end")];
    let number_after = |marker: &str| -> u64 {
        let at = body.find(marker).unwrap_or_else(|| panic!("no `{marker}` in:\n{body}")) + marker.len();
        body[at..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .expect("a number")
    };
    assert!(body.contains("az_sleep_ms(5)"), "a round is 5 ms:\n{body}");
    let quiet_ms = number_after("stable < ") * 5;
    assert!(
        quiet_ms >= 250,
        "the count must stay unchanged for 250 ms (five polls of the font saver), it is {quiet_ms} ms:\n{body}"
    );
}

/// The host-invoker declarations must use azul.h's `DLLIMPORT` macro. A bare
/// `dllimport` is a Windows-only storage class; on Linux and macOS it is an
/// unknown type name, and the conformance program did not compile there
/// (AZ_E2E c-cpp, 2026-12-04).
#[test]
fn the_host_invoker_declarations_use_the_cross_platform_import_macro() {
    let (_ir, plan, program) = rendered();
    assert!(
        !program.contains("extern dllimport "),
        "a bare `dllimport` does not compile off Windows:\n{}",
        program
            .lines()
            .filter(|line| line.contains("dllimport"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        !plan.callbacks.is_empty(),
        "the plan has no callbacks to declare"
    );
    for c in &plan.callbacks {
        let decl = format!(
            "extern DLLIMPORT {} {}(uint64_t handle);",
            c_type(&c.wrapper),
            c.from_handle
        );
        assert!(program.contains(&decl), "missing declaration: {decl}");
    }
}

/// Every case calls `check(cond, what)`. It is a real function, not a macro:
/// a macro named `CHECK` and calls named `check` are not the same symbol, and
/// the c-cpp board failed on all three OSes (run 47303454653).
#[test]
fn the_program_defines_the_check_it_calls() {
    let (_ir, _plan, program) = rendered();
    assert!(
        program.contains("static void check(int cond, const char* what)"),
        "the program calls `check` but does not define it"
    );
    assert!(
        !program.contains("#define CHECK(") && !program.contains("#define check("),
        "`check` must be the function, not a macro"
    );
    assert!(
        program.contains("    check("),
        "no `check` call was rendered to test the function against"
    );
}

/// `strtol`'s second argument is C's `NULL`. `null` is not a C identifier,
/// and the generated program did not compile on Ubuntu (run 47303454653).
#[test]
fn the_repetition_parser_uses_the_c_null_pointer() {
    let (_ir, _plan, program) = rendered();
    assert!(
        program.contains("strtol(n_env, NULL, 10)"),
        "the repetition parser does not pass C's NULL"
    );
    assert!(
        !program.contains("strtol(n_env, null, 10)"),
        "`null` is not a C identifier"
    );
}
