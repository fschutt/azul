//! Bug-class tests for the language bindings.
//!
//! Every test here states ONE invariant over the whole API - every type,
//! every function, every shipped binding - so it catches a CLASS of defect,
//! not one instance of it. They were written from the 2026-09-19 bindings
//! audit (`scripts/audits/BINDINGS_HACK_AUDIT_2026_09_19.md`, finding ids in
//! each test's doc), and a failing test lists every offender, not the first.
//!
//! Three layers:
//!
//! * **IR invariants** - the IR built from `api.json` in memory: how types
//!   are classified, which functions exist, what callbacks can carry.
//! * **Emitter lint** - the emitter source itself: behaviour must never be
//!   keyed on the literal name of one API type or function.
//! * **Generated output** - what `azul-doc codegen all` wrote to
//!   `target/codegen`, per shipped binding. CI generates it before running
//!   these tests; locally a missing or stale output is refused (it would be
//!   a verdict about a different program), never silently skipped.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use super::ir::*;
use super::lower_first;
use crate::api::{ApiData, ClassData, RefKind, VersionData};

// ============================================================================
// Shared fixtures
// ============================================================================

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn api() -> &'static ApiData {
    static API: OnceLock<ApiData> = OnceLock::new();
    API.get_or_init(|| {
        let src = std::fs::read_to_string(repo_root().join("api.json")).expect("api.json");
        ApiData::from_str(&src).expect("api.json parses")
    })
}

fn version() -> &'static VersionData {
    let a = api();
    a.get_version(a.get_latest_version_str().expect("a version"))
        .expect("latest version")
}

pub(super) fn ir() -> &'static CodegenIR {
    static IR: OnceLock<CodegenIR> = OnceLock::new();
    IR.get_or_init(|| super::build_ir_from_api(api()).expect("IR builds"))
}

/// Every api.json class, by name.
fn classes() -> BTreeMap<&'static str, &'static ClassData> {
    version()
        .api
        .values()
        .flat_map(|m| m.classes.iter())
        .map(|(n, c)| (n.as_str(), c))
        .collect()
}

/// `(field name, type, ref kind)` of an api.json struct, in order.
fn fields(c: &ClassData) -> Vec<(&str, &str, RefKind)> {
    c.struct_fields
        .iter()
        .flatten()
        .flat_map(|m| m.iter())
        .map(|(k, v)| (k.as_str(), v.r#type.as_str(), v.ref_kind))
        .collect()
}

fn is_ptr(k: RefKind) -> bool {
    matches!(k, RefKind::ConstPtr | RefKind::MutPtr)
}

/// Panics with every offender, one per line.
fn assert_none(class: &str, offenders: impl IntoIterator<Item = String>) {
    let offenders: Vec<String> = offenders.into_iter().collect();
    if !offenders.is_empty() {
        panic!(
            "{class}: {} offender(s)\n  {}",
            offenders.len(),
            offenders.join("\n  ")
        );
    }
}

/// The trait functions' C suffixes (`delete`, `clone`, ...): names every
/// binding recognizes a function by.
fn trait_suffixes() -> BTreeSet<&'static str> {
    [
        FunctionKind::Delete,
        FunctionKind::DeepCopy,
        FunctionKind::PartialEq,
        FunctionKind::PartialCmp,
        FunctionKind::Cmp,
        FunctionKind::Hash,
        FunctionKind::Default,
        FunctionKind::DebugToString,
    ]
    .iter()
    .map(|k| k.c_suffix().trim_start_matches('_'))
    .collect()
}

/// Callback typedefs that have a `{fn, OptionRefAny}` wrapper struct, keyed by
/// typedef, with the wrapper's name. Computed from api.json, not the IR.
fn wrapper_of_typedef() -> BTreeMap<String, String> {
    let cls = classes();
    let typedefs: BTreeSet<&str> = cls
        .iter()
        .filter(|(_, c)| c.callback_typedef.is_some())
        .map(|(n, _)| *n)
        .collect();
    let mut out = BTreeMap::new();
    for (name, c) in &cls {
        let f = fields(c);
        let cbs: Vec<_> = f
            .iter()
            .filter(|(_, t, k)| *k == RefKind::Value && typedefs.contains(t))
            .collect();
        let ctx: Vec<_> = f
            .iter()
            .filter(|(_, t, k)| *k == RefKind::Value && *t == "OptionRefAny")
            .collect();
        if let ([cb], [_]) = (cbs.as_slice(), ctx.as_slice()) {
            out.insert(cb.1.to_string(), name.to_string());
        }
    }
    out
}

// ============================================================================
// IR invariants
// ============================================================================

/// S1/S2: `TypeCategory::Vec` is exactly the set of structs with the C Vec
/// layout (`ptr` pointer, `len`, `cap`, `destructor`) - no name list, and no
/// non-Vec struct overloading the category as a "uses the C API directly"
/// marker.
#[test]
fn vec_category_is_exactly_the_vec_layout() {
    let layout: BTreeSet<&str> = classes()
        .iter()
        .filter(|(_, c)| {
            let f = fields(c);
            let has = |n: &str| f.iter().any(|(k, _, _)| *k == n);
            is_vec_field_count(f.iter().map(|(k, _, _)| *k))
                && f.iter().any(|(k, _, r)| *k == "ptr" && is_ptr(*r))
                && has("len")
                && has("cap")
                && has("destructor")
        })
        .map(|(n, _)| *n)
        .collect();
    let category: BTreeSet<&str> = ir()
        .structs
        .iter()
        .filter(|s| s.category == TypeCategory::Vec)
        .map(|s| s.name.as_str())
        .collect();
    assert_none(
        "TypeCategory::Vec != the ptr/len/cap/destructor layout",
        layout
            .difference(&category)
            .map(|n| format!("{n}: has the Vec layout but is not TypeCategory::Vec"))
            .chain(
                category
                    .difference(&layout)
                    .map(|n| format!("{n}: TypeCategory::Vec without the Vec layout")),
            ),
    );
}

/// S3: `TypeCategory::VecRef` is exactly the set of borrowed slices: a
/// `*VecRef` / `*VecRefMut` struct of a `ptr` pointer and a `len`.
/// The FFI Vec layout grew a fifth field, `flags: u8` (bit 0 marks an
/// `AzString` as a Fluent translation key; `impl_vec!` gives the byte to
/// every Vec type). Nine emitters recognised a Vec by `fields.len() != 4`,
/// while the IR builder, the C++ emitter, Lua and the conformance planner
/// were switched to `== 5` - so in every one of those places either the old
/// layout or the new one is no Vec, and a binding that does not recognise a
/// Vec silently loses its iterator, array and length helpers. Every emitter
/// asks ONE rule instead: `ir::is_vec_field_count`.
#[test]
fn emitters_recognise_a_vec_through_the_shared_field_count_rule() {
    let v2 = repo_root().join("doc/src/codegen/v2");
    let mut offenders = Vec::new();
    for entry in walkdir::WalkDir::new(&v2).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        if !path.extension().is_some_and(|x| x == "rs") || path.ends_with("bug_classes.rs") {
            continue;
        }
        let Ok(src) = std::fs::read_to_string(path) else {
            continue;
        };
        for (i, line) in src.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            let counts_fields = ["len() != 4", "len() == 4", "len() != 5", "len() == 5"]
                .iter()
                .any(|pattern| code.contains(pattern));
            if counts_fields && code.contains("fields") {
                let file = path.strip_prefix(&v2).unwrap_or(path).display();
                offenders.push(format!("{file}:{}: {code}", i + 1));
            }
        }
    }
    assert_none(
        "emitter counting Vec fields itself instead of `ir::is_vec_field_count`",
        offenders,
    );
}

#[test]
fn vecref_category_is_exactly_the_borrowed_slice_layout() {
    let layout: BTreeSet<&str> = classes()
        .iter()
        .filter(|(n, c)| {
            let f = fields(c);
            (n.ends_with("VecRef") || n.ends_with("VecRefMut"))
                && f.len() == 2
                && f.iter().any(|(k, _, r)| *k == "ptr" && is_ptr(*r))
                && f.iter().any(|(k, _, _)| *k == "len")
        })
        .map(|(n, _)| *n)
        .collect();
    let category: BTreeSet<&str> = ir()
        .structs
        .iter()
        .filter(|s| s.category == TypeCategory::VecRef)
        .map(|s| s.name.as_str())
        .collect();
    assert_none(
        "TypeCategory::VecRef != the *VecRef ptr/len layout",
        layout
            .difference(&category)
            .map(|n| format!("{n}: a borrowed slice that is not TypeCategory::VecRef"))
            .chain(
                category
                    .difference(&layout)
                    .map(|n| format!("{n}: TypeCategory::VecRef without the slice layout")),
            ),
    );
}

/// S4/S14: every variant of every (non-generic) enum has a constructor, and
/// no constructor takes a name the trait functions own (`_delete`, `_clone`,
/// `_hash`, ...) or `default`, the name the bindings give the `Default` impl.
#[test]
fn every_enum_variant_has_a_constructor_with_a_free_name() {
    let reserved = trait_suffixes();
    let ctors: BTreeSet<(&str, &str)> = ir()
        .functions
        .iter()
        .filter(|f| f.kind == FunctionKind::EnumVariantConstructor)
        .map(|f| (f.class_name.as_str(), f.method_name.as_str()))
        .collect();
    // A variant is constructible through its C symbol, whether the IR
    // generated it or api.json declares it by hand (`CssProperty.caret_color`
    // is `AzCssProperty_caretColor`, the name the generated one would take).
    let symbols: BTreeSet<&str> = ir().functions.iter().map(|f| f.c_name.as_str()).collect();
    let mut offenders = Vec::new();
    for e in ir().enums.iter().filter(|e| e.generic_params.is_empty()) {
        for v in &e.variants {
            let base = lower_first(&v.name);
            let found = symbols.contains(format!("Az{}_{base}", e.name).as_str())
                || symbols.contains(format!("Az{}_{base}Variant", e.name).as_str());
            if !found {
                offenders.push(format!("{}::{}: no variant constructor", e.name, v.name));
            }
        }
    }
    for (class, method) in &ctors {
        if reserved.contains(method) || *method == "default" {
            offenders.push(format!(
                "Az{class}_{method}: a variant constructor named like a trait function"
            ));
        }
    }
    assert_none("enum variant constructors", offenders);
}

/// S15: a generic alias (`CaretColorValue = CssPropertyValue<CaretColor>`)
/// without its own `derive` has exactly the traits its target has that every
/// type argument has too - `#[derive]` on a generic adds a `T: Trait` bound.
#[test]
fn generic_aliases_carry_their_targets_derives() {
    let cls = classes();
    let std_traits = |t: &str| -> Option<BTreeSet<&'static str>> {
        let ints = [
            "Debug", "Clone", "Copy", "PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Default",
        ];
        match t {
            "u8" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64" | "isize"
            | "bool" | "char" => Some(ints.into_iter().collect()),
            "f32" | "f64" => Some(
                ["Debug", "Clone", "Copy", "PartialEq", "PartialOrd", "Default"]
                    .into_iter()
                    .collect(),
            ),
            _ => None,
        }
    };
    let own = |c: &ClassData| -> BTreeSet<String> {
        c.derive
            .iter()
            .flatten()
            .chain(c.custom_impls.iter().flatten())
            .cloned()
            .collect()
    };
    let mut offenders = Vec::new();
    for a in ir().type_aliases.iter().filter(|a| !a.generic_args.is_empty()) {
        let Some(c) = cls.get(a.name.as_str()) else { continue };
        if c.derive.is_some() || c.custom_impls.is_some() {
            continue;
        }
        let Some(target) = cls.get(a.target.trim()) else { continue };
        let args_have = |tr: &str| {
            a.generic_args.iter().all(|arg| match std_traits(arg.trim()) {
                Some(s) => s.contains(tr),
                None => cls.get(arg.trim()).is_some_and(|ac| own(ac).contains(tr)),
            })
        };
        let expected: BTreeSet<String> = own(target)
            .into_iter()
            .filter(|t| t != "Drop" && args_have(t))
            .collect();
        let t = &a.traits;
        let have: BTreeSet<String> = [
            ("Debug", t.is_debug),
            ("Clone", t.is_clone),
            ("Copy", t.is_copy),
            ("PartialEq", t.is_partial_eq),
            ("Eq", t.is_eq),
            ("PartialOrd", t.is_partial_ord),
            ("Ord", t.is_ord),
            ("Hash", t.is_hash),
            ("Default", t.is_default),
        ]
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(n, _)| n.to_string())
        .collect();
        let checked = [
            "Debug", "Clone", "Copy", "PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Default",
        ];
        let expected: BTreeSet<String> = expected
            .into_iter()
            .filter(|t| checked.contains(&t.as_str()))
            .collect();
        if expected != have {
            let missing: Vec<_> = expected.difference(&have).cloned().collect();
            let extra: Vec<_> = have.difference(&expected).cloned().collect();
            offenders.push(format!(
                "{} = {}<{}>: missing {:?}, extra {:?}",
                a.name,
                a.target,
                a.generic_args.join(", "),
                missing,
                extra
            ));
        }
    }
    assert_none("generic alias derives", offenders);
}

/// S12: a callback wrapper is recognized by its shape - exactly one callback
/// typedef field and exactly one `OptionRefAny` field - whatever it is named.
#[test]
fn callback_wrappers_are_recognised_by_structure() {
    let oracle = wrapper_of_typedef();
    let wrappers: BTreeSet<&str> = oracle.values().map(String::as_str).collect();
    let mut offenders = Vec::new();
    for s in &ir().structs {
        let is = wrappers.contains(s.name.as_str());
        match (&s.callback_wrapper_info, is) {
            (None, true) => offenders.push(format!(
                "{}: has the {{callback, OptionRefAny}} shape but no callback_wrapper_info",
                s.name
            )),
            (Some(_), false) => offenders.push(format!(
                "{}: callback_wrapper_info without the {{callback, OptionRefAny}} shape",
                s.name
            )),
            _ => {}
        }
    }
    assert_none("callback wrapper recognition", offenders);
}

/// The callback typedefs an application hands to libazul: the type of an API
/// function argument, or the function of a callback wrapper. The rest are
/// libazul's own destructors/cloners (`*VecDestructorType`, ...).
fn user_facing_typedefs() -> BTreeSet<String> {
    let typedefs: BTreeSet<&str> = ir()
        .callback_typedefs
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    let mut out = BTreeSet::new();
    for f in &ir().functions {
        if f.kind.is_trait_function() || f.kind == FunctionKind::EnumVariantConstructor {
            continue;
        }
        for a in &f.args {
            let t = a.type_name.trim();
            if typedefs.contains(t) {
                out.insert(t.to_string());
            }
        }
    }
    // A wrapper's own typedef is user-facing by definition.
    out.extend(wrapper_of_typedef().into_keys());
    out
}

/// S7 (API side): every callback an application can register has a wrapper
/// struct with an `OptionRefAny` context, so a managed binding (whose
/// closures are host objects, not C function pointers) can carry one.
#[test]
fn every_user_facing_callback_typedef_has_a_ctx_carrying_wrapper() {
    let wrapped = wrapper_of_typedef();
    // A typedef whose own arguments carry the caller's context (the data
    // `RefAny`, an `OptionRefAny`, or a raw data pointer handed back
    // verbatim) needs no wrapper: the host handle travels in that argument.
    let carries_context = |t: &str| {
        ir().callback_typedefs.iter().find(|c| c.name == t).is_some_and(|c| {
            c.args.iter().any(|a| {
                let ty = a.type_name.trim();
                ty == "RefAny" || ty == "OptionRefAny" || ty.contains("c_void")
            })
        })
    };
    assert_none(
        "user-facing callback typedefs that cannot carry a host context",
        user_facing_typedefs()
            .into_iter()
            .filter(|t| !wrapped.contains_key(t) && !carries_context(t))
            .map(|t| format!("{t}: no wrapper struct and no context argument, so no managed binding can pass a closure")),
    );
}

/// Every `impl_managed_callback!` site in the engine, by wrapper name: the
/// callback kinds libazul has a host-invoker thunk (and
/// `Az<Kind>_createFromHostHandle`, `AzApp_set<Kind>Invoker`) for.
fn engine_thunk_kinds() -> BTreeSet<String> {
    let mut engine = BTreeSet::new();
    // The Sync SDK (the facade `azlin-storage-sdk`) has one callback kind, the custom drive's
    // `StorageDriveCallback`, with a thunk of its own in its own crate.
    for dir in ["core/src", "layout/src", "dll/src", "libs/storage-sdk/src"] {
        for entry in walkdir::WalkDir::new(repo_root().join(dir))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
        {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            // The macro definition and its own test fakes.
            if name == "host_invoker.rs" || name == "host_invoker_test.rs" {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(path) else { continue };
            let mut rest = src.as_str();
            while let Some(i) = rest.find("impl_managed_callback!") {
                rest = &rest[i + "impl_managed_callback!".len()..];
                // A macro site opens with `{` and names its wrapper first;
                // prose that merely mentions the macro does not.
                let body = rest.trim_start();
                let Some(body) = body.strip_prefix('{') else { continue };
                let Some(after) = body.trim_start().strip_prefix("wrapper:") else { continue };
                let ident: String = after
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !ident.is_empty() {
                    engine.insert(ident);
                }
            }
        }
    }
    engine
}

/// S5: libazul has a host-invoker thunk for exactly the callback wrappers
/// (by structure). A wrapper without one cannot carry a managed closure: its
/// kind silently returns the default in every managed binding. The kinds the
/// codegen emits registration for are the same set, derived from the IR.
#[test]
fn every_callback_wrapper_is_host_invokable() {
    let wrappers: BTreeSet<String> = wrapper_of_typedef().into_values().collect();
    let engine = engine_thunk_kinds();
    let codegen: BTreeSet<String> = super::managed_host_invoker::host_invoker_kinds(ir())
        .map(|cb| super::managed_host_invoker::wrapper_name(cb).to_string())
        .collect();
    assert_none(
        "callback wrappers vs host-invoker thunks",
        wrappers
            .difference(&engine)
            .map(|w| format!("{w}: no impl_managed_callback! site, managed bindings cannot register a closure for it"))
            .chain(
                engine
                    .difference(&wrappers)
                    .map(|w| format!("{w}: engine thunk for a type that is not a callback wrapper")),
            )
            .chain(
                wrappers
                    .symmetric_difference(&codegen)
                    .map(|w| format!("{w}: codegen's host-invoker kinds disagree with the wrapper structs")),
            ),
    );
}

/// S7 (IR side): an argument is a callback argument exactly when its type is
/// a callback wrapper (by structure) or the typedef one wraps - in both
/// directions, so a name that merely looks like a callback is not one - and
/// its `callback_info` names that wrapper and typedef.
#[test]
fn callback_arguments_are_recognised_by_type() {
    let wrapped = wrapper_of_typedef();
    let typedef_of: BTreeMap<&str, &str> =
        wrapped.iter().map(|(t, w)| (w.as_str(), t.as_str())).collect();
    let mut offenders = Vec::new();
    for f in &ir().functions {
        if f.kind.is_trait_function() || f.kind == FunctionKind::EnumVariantConstructor {
            continue;
        }
        for a in &f.args {
            let t = a.type_name.trim();
            if f.is_receiver_arg(a) || f.class_name == t {
                continue; // a method ON the wrapper, not a callback argument
            }
            let expect = match (wrapped.get(t), typedef_of.get(t)) {
                (Some(w), _) => Some((t, w.as_str())),
                (_, Some(td)) => Some((*td, t)),
                _ => None,
            };
            match (expect, &a.callback_info) {
                (Some(_), None) => offenders.push(format!(
                    "{}: argument `{}: {t}` has no callback_info",
                    f.c_name, a.name
                )),
                (None, Some(ci)) => offenders.push(format!(
                    "{}: argument `{}: {t}` is not a callback, but has callback_info ({} / {})",
                    f.c_name, a.name, ci.callback_typedef_name, ci.callback_wrapper_name
                )),
                (Some((td, w)), Some(ci))
                    if ci.callback_typedef_name != td || ci.callback_wrapper_name != w =>
                {
                    offenders.push(format!(
                        "{}: argument `{}: {t}` has callback_info {} / {}, the structure says {td} / {w}",
                        f.c_name, a.name, ci.callback_typedef_name, ci.callback_wrapper_name
                    ))
                }
                _ => {}
            }
        }
    }
    assert_none("callback arguments", offenders);
}

/// S5 (engine side): engine code calls a callback wrapper only through its
/// macro-generated `invoke`, which hands the callee the wrapper's context (the
/// info argument and the invocation slot). `(w.cb)(..)` on a wrapper skips
/// that: a managed-language callback returns its default without ever reaching
/// the host - VirtualView callbacks did, for every managed binding.
///
/// A direct `(<receiver>.cb)(..)` is fine when every api.json struct field and
/// function argument named like the receiver's last segment holds a type that
/// is NOT a callback wrapper (a clock function, a destructor). A receiver
/// api.json does not name needs a `direct-cb-call: <why>` comment on that line
/// or one of the three above.
#[test]
fn engine_calls_callback_wrappers_through_invoke() {
    // A wrapper, or a typedef one holds (the IR presents such an argument as
    // its wrapper, see `no_api_function_drops_a_callback_context`).
    let wrappers: BTreeSet<String> = wrapper_of_typedef()
        .into_iter()
        .flat_map(|(typedef, wrapper)| [typedef, wrapper])
        .collect();
    // name -> whether some api.json field or argument of that name is a wrapper
    let mut field_is_wrapper: BTreeMap<&str, bool> = BTreeMap::new();
    for c in classes().values() {
        for (name, ty, _) in fields(c) {
            *field_is_wrapper.entry(name).or_insert(false) |= wrappers.contains(ty);
        }
        for f in c.constructors.iter().chain(c.functions.iter()).flat_map(|m| m.values()) {
            for (name, ty) in f.fn_args.iter().flat_map(|m| m.iter()) {
                if name == "self" {
                    continue;
                }
                let ty = ty.trim_start_matches('&').trim_start_matches("mut ").trim();
                *field_is_wrapper.entry(name.as_str()).or_insert(false) |= wrappers.contains(ty);
            }
        }
    }
    let mut offenders = Vec::new();
    // The Sync SDK is a crate of its own (the facade `azlin-storage-sdk`). It calls the callback of
    // a custom drive, so the rule holds for it too.
    for dir in ["core/src", "layout/src", "dll/src", "libs/storage-sdk/src"] {
        for entry in walkdir::WalkDir::new(repo_root().join(dir))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
        {
            let path = entry.path();
            let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if file.ends_with("_test.rs") || path.components().any(|c| c.as_os_str() == "tests") {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(path) else { continue };
            // Unit tests call callbacks directly on purpose.
            let src = match src.find("\n#[cfg(test)]") {
                Some(i) => &src[..i],
                None => src.as_str(),
            };
            let lines: Vec<&str> = src.lines().collect();
            let mut at = 0;
            while let Some(i) = src[at..].find(".cb)(") {
                let pos = at + i;
                at = pos + 1;
                let line_no = src[..pos].matches('\n').count();
                if lines[line_no].trim_start().starts_with("//") {
                    continue;
                }
                let marked = (line_no.saturating_sub(3)..=line_no)
                    .any(|l| lines.get(l).is_some_and(|t| t.contains("direct-cb-call:")));
                if marked {
                    continue;
                }
                // The receiver's last segment, across line breaks: `x.field`
                // or a bare local `x`.
                let before = src[..pos].trim_end();
                let ident: String = before
                    .chars()
                    .rev()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let is_field = before[..before.len() - ident.len()].trim_end().ends_with('.');
                let verdict = if ident.is_empty() { None } else { field_is_wrapper.get(ident.as_str()).copied() };
                let _ = is_field;
                let rel = path.strip_prefix(repo_root()).unwrap_or(path).display().to_string();
                match verdict {
                    Some(false) => {}
                    Some(true) => offenders.push(format!(
                        "{rel}:{}: `.{ident}.cb` is a callback wrapper - call `.{ident}.invoke(..)`",
                        line_no + 1
                    )),
                    None => offenders.push(format!(
                        "{rel}:{}: `{ident}.cb` called directly - use `invoke` for a callback wrapper, \
                         or say why not in a `direct-cb-call:` comment",
                        line_no + 1
                    )),
                }
            }
        }
    }
    assert_none("direct callback-wrapper calls in engine code", offenders);
}

/// The API functions of `ir()` whose callback arguments the shadow C API
/// covers: every constructor/method except those of the wrapper itself
/// (`Callback::create(cb)` BUILDS the wrapper), with each such argument's
/// wrapper.
fn callback_taking_functions() -> Vec<(&'static FunctionDef, Vec<String>)> {
    let wrapped = wrapper_of_typedef();
    let wrappers: BTreeSet<&str> = wrapped.values().map(String::as_str).collect();
    let mut out = Vec::new();
    for f in &ir().functions {
        if !matches!(
            f.kind,
            FunctionKind::Constructor
                | FunctionKind::StaticMethod
                | FunctionKind::Method
                | FunctionKind::MethodMut
        ) {
            continue;
        }
        let cbs: Vec<String> = f
            .args
            .iter()
            .filter(|a| !f.is_receiver_arg(a))
            .filter_map(|a| {
                let t = a.type_name.trim();
                if wrappers.contains(t) {
                    Some(t.to_string())
                } else {
                    wrapped.get(t).cloned()
                }
            })
            .filter(|w| *w != f.class_name)
            .collect();
        if !cbs.is_empty() {
            out.push((f, cbs));
        }
    }
    out
}

/// S17 (generated side): every API function that takes a callback - typed as
/// its wrapper, or as the raw typedef api.json declares for a generic
/// `C: Into<Wrapper>` source argument - is exported with the shadow C API
/// beside it: `<fn>WithCtx` (function pointer + context) and `<fn>Struct` (the
/// whole wrapper), so every binding can hand libazul a closure's context.
#[test]
fn every_callback_argument_has_the_ctx_shadow_api() {
    let exports = exported_functions();
    let mut offenders = Vec::new();
    for (f, wrappers) in callback_taking_functions() {
        let missing: Vec<String> = ["WithCtx", "Struct"]
            .iter()
            .map(|s| format!("{}{s}", f.c_name))
            .filter(|n| !exports.contains(n))
            .collect();
        if !missing.is_empty() {
            offenders.push(format!(
                "{} (takes {}): azul.h lacks {}",
                f.c_name,
                wrappers.join(", "),
                missing.join(", ")
            ));
        }
    }
    assert_none("callback-taking functions without the ctx shadow API", offenders);
}

/// S17 (IR side): the IR presents every callback argument of an API function
/// as its WRAPPER, whatever api.json declares - a raw typedef there comes
/// from a generic `C: Into<Wrapper>` source argument, whose body accepts the
/// wrapper too - so every emitter's raw / `WithCtx` / `Struct` path applies
/// and no binding is left with only the context-free function pointer. The
/// wrapper's own constructor (`Callback::create(cb)`, which builds a
/// context-free wrapper from a C function) is the one exception.
#[test]
fn no_api_function_drops_a_callback_context() {
    let wrapped = wrapper_of_typedef();
    let mut offenders = Vec::new();
    for f in &ir().functions {
        if f.kind.is_trait_function() || f.kind == FunctionKind::EnumVariantConstructor {
            continue;
        }
        for a in &f.args {
            let t = a.type_name.trim();
            if let Some(w) = wrapped.get(t) {
                if &f.class_name != w {
                    offenders.push(format!(
                        "{}: `{}: {t}` - take `{w}` so the host context survives",
                        f.c_name, a.name
                    ));
                }
            }
        }
    }
    assert_none("raw callback typedef arguments", offenders);
}

/// S6: the size a managed binding copies back for a callback's return value
/// is the C size of that type, for every host-invoker kind.
#[test]
fn callback_return_sizes_are_the_c_layout() {
    let mut offenders = Vec::new();
    for cb in super::managed_host_invoker::host_invoker_kinds(ir()) {
        let Some(rt) = cb.return_type.as_deref().map(str::trim).filter(|r| *r != "void") else {
            continue;
        };
        let want = super::lang_fortran::layout::type_layout(rt, ir()).map(|l| l.size);
        let got = super::managed_host_invoker::return_c_size(cb, ir());
        if want != got {
            offenders.push(format!("{}: returns {rt}, C size {want:?}, return_c_size {got:?}", cb.name));
        }
    }
    assert_none("callback return sizes", offenders);
}

// ============================================================================
// Tagged-union layout
// ============================================================================

/// One tagged union of the IR as the layout tests see it: its api name,
/// whether its tag is a `uint8_t` (`repr(C, u8)`) or the int-sized C tag
/// enum (`repr(C)`), and per variant its name and payload members
/// `(C member name, api type, ref kind)` - empty for a unit variant.
struct TaggedUnion {
    name: String,
    u8_tag: bool,
    variants: Vec<(String, Vec<(String, String, FieldRefKind)>)>,
}

fn is_u8_repr(repr: Option<&str>) -> bool {
    repr.is_some_and(|r| r.contains("u8"))
}

/// Every tagged union the IR declares: each data-carrying enum and each
/// monomorphized generic alias (`CaretColorValue = CssPropertyValue<..>`).
/// Not a sample - the layout tests run over all of them.
fn every_tagged_union() -> Vec<TaggedUnion> {
    let mut out = Vec::new();
    for e in &ir().enums {
        if !e.is_union || !e.generic_params.is_empty() {
            continue;
        }
        let variants = e
            .variants
            .iter()
            .map(|v| {
                let members = match &v.kind {
                    EnumVariantKind::Unit => Vec::new(),
                    EnumVariantKind::Tuple(ts) if ts.len() == 1 => {
                        vec![("payload".to_string(), ts[0].0.clone(), ts[0].1)]
                    }
                    EnumVariantKind::Tuple(ts) => ts
                        .iter()
                        .enumerate()
                        .map(|(i, (t, rk))| (format!("payload_{i}"), t.clone(), *rk))
                        .collect(),
                    EnumVariantKind::Struct(fs) => fs
                        .iter()
                        .map(|f| {
                            (
                                super::lang_c::escape_cpp_keyword_for_c(&f.name),
                                f.type_name.clone(),
                                f.ref_kind,
                            )
                        })
                        .collect(),
                };
                (v.name.clone(), members)
            })
            .collect();
        out.push(TaggedUnion {
            name: e.name.clone(),
            u8_tag: is_u8_repr(e.repr.as_deref()),
            variants,
        });
    }
    for ta in &ir().type_aliases {
        let Some(MonomorphizedKind::TaggedUnion { repr, variants }) =
            ta.monomorphized_def.as_ref().map(|m| &m.kind)
        else {
            continue;
        };
        let variants = variants
            .iter()
            .map(|v| {
                let members = v
                    .payload_type
                    .iter()
                    .map(|t| ("payload".to_string(), t.clone(), v.payload_ref_kind))
                    .collect();
                (v.name.clone(), members)
            })
            .collect();
        out.push(TaggedUnion {
            name: ta.name.clone(),
            u8_tag: is_u8_repr(repr.as_deref()),
            variants,
        });
    }
    out
}

/// The C layout of one payload member: its type by value, or a pointer.
fn member_abi(ty: &str, rk: FieldRefKind) -> Option<super::c_layout::AbiLayout> {
    match rk {
        FieldRefKind::Owned => super::c_layout::type_layout(ty, ir()),
        _ => Some(super::c_layout::AbiLayout { size: 8, align: 8 }),
    }
}

fn round_up(off: usize, align: usize) -> usize {
    off.div_ceil(align.max(1)) * align.max(1)
}

/// Rust's layout of a `#[repr(C, u8)]` / `#[repr(C)]` enum (the Rust
/// reference, "Primitive representation of enums with fields" and
/// "`repr(C)`"): a `struct { tag; union { one repr(C) struct per variant } }`.
/// Returns `(payload offset, size, align)`: EVERY variant's payload starts
/// at the tag's size rounded up to the largest alignment of ANY variant -
/// not at its own alignment. Pinned against the real Rust layout by
/// `css/tests/a_union_payload_sits_after_the_largest_alignment.rs`.
fn rust_union_layout(u: &TaggedUnion) -> Option<(usize, usize, usize)> {
    let tag = if u.u8_tag { 1 } else { 4 };
    let mut union_align = 1;
    let mut union_size = 0;
    for (_, members) in &u.variants {
        let (mut off, mut align) = (0, 1);
        for (_, ty, rk) in members {
            let l = member_abi(ty, *rk)?;
            off = round_up(off, l.align) + l.size;
            align = align.max(l.align);
        }
        union_size = union_size.max(round_up(off, align));
        union_align = union_align.max(align);
    }
    let payload = round_up(tag, union_align);
    let align = union_align.max(tag);
    Some((payload, round_up(payload + union_size, align), align))
}

/// Every `struct Name { ... };` of a C header: name -> trimmed member lines.
fn c_struct_members(header: &str) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let mut current: Option<(String, Vec<String>)> = None;
    for line in header.lines() {
        let t = line.trim();
        if current.is_some() {
            if t.starts_with("};") {
                if let Some((name, members)) = current.take() {
                    out.insert(name, members);
                }
            } else if !t.is_empty() {
                if let Some((_, members)) = current.as_mut() {
                    members.push(t.to_string());
                }
            }
            continue;
        }
        if let Some(name) = t.strip_prefix("struct ").and_then(|r| r.strip_suffix(" {")) {
            current = Some((name.trim().to_string(), Vec::new()));
        }
    }
    out
}

/// Where a C compiler puts the member `first` of a variant struct the header
/// declares: every member before it must be the tag (`uint8_t` or the
/// int-sized `_Tag` enum) or `uint8_t` padding, laid out by C's rules, and
/// `first` is aligned to its own C alignment `first_align`.
fn header_member_offset(members: &[String], first: &str, first_align: usize) -> Result<usize, String> {
    let mut off = 0usize;
    for m in members {
        let decl = m.trim_end_matches(';').trim();
        let (decl, count) = match decl.strip_suffix(']').and_then(|d| d.rsplit_once('[')) {
            Some((d, n)) => (
                d.trim(),
                n.trim()
                    .parse::<usize>()
                    .map_err(|_| format!("unreadable array length in `{m}`"))?,
            ),
            None => (decl, 1),
        };
        let Some((ty, name)) = decl.rsplit_once(' ') else {
            return Err(format!("unreadable member `{m}`"));
        };
        if name == first {
            return Ok(round_up(off, first_align));
        }
        let (size, align) = match ty.trim() {
            "uint8_t" => (1, 1),
            t if t.ends_with("_Tag") => (4, 4),
            _ => return Err(format!("`{m}` before the payload is neither the tag nor padding")),
        };
        off = round_up(off, align) + size * count;
    }
    Err(format!("declares no member `{first}`"))
}

/// The C header, generated in memory from the same IR.
fn azul_h() -> &'static str {
    static H: OnceLock<String> = OnceLock::new();
    H.get_or_init(|| {
        super::CodeGenerator::generate(ir(), &super::CodegenConfig::c_header())
            .expect("azul.h generates")
    })
}

/// X3 (B2, 2026-09-29): every variant payload of every tagged union in
/// azul.h sits where Rust's `repr(C, u8)` / `repr(C)` puts it - after the
/// tag, aligned to the largest alignment of ANY variant. azul.h declared
/// each variant as `{ tag; payload; }`, which aligns the payload to its OWN
/// alignment: `StyleBackgroundContent::Color` (ColorU, align 1) sat at
/// offset 1 in C and at 8 in Rust, so every C reader, the `matchRef` /
/// `matchMut` helpers and every binding mirroring the header read the wrong
/// bytes. The union sizes agreed, so nothing crashed.
#[test]
fn a_union_variant_payload_starts_where_rust_puts_it() {
    let structs = c_struct_members(azul_h());
    let mut offenders = Vec::new();
    let mut unions = BTreeSet::new();
    for u in every_tagged_union() {
        let Some((want, _, _)) = rust_union_layout(&u) else {
            offenders.push(format!("Az{}: a payload type has no C layout", u.name));
            continue;
        };
        for (variant, members) in &u.variants {
            let Some((first, ty, rk)) = members.first() else {
                continue;
            };
            let s = format!("Az{}Variant_{}", u.name, variant);
            let Some(lines) = structs.get(&s) else {
                offenders.push(format!("{s}: not declared in azul.h"));
                continue;
            };
            let align = member_abi(ty, *rk).map_or(1, |l| l.align);
            match header_member_offset(lines, first, align) {
                Ok(got) if got == want => {}
                Ok(got) => {
                    unions.insert(format!("Az{}", u.name));
                    offenders.push(format!("{s}: azul.h puts `{first}` at {got}, Rust at {want}"));
                }
                Err(e) => offenders.push(format!("{s}: {e}")),
            }
        }
    }
    if !offenders.is_empty() {
        panic!(
            "{} tagged union(s) place a variant payload unlike Rust:\n  {}\n\n{} offender(s):\n  {}",
            unions.len(),
            unions.into_iter().collect::<Vec<_>>().join("\n  "),
            offenders.len(),
            offenders.join("\n  ")
        );
    }
}

/// Every variant whose payload a C compiler would NOT put where Rust does
/// on its own (the payload's alignment is smaller than the union's) is
/// pinned in azul.h by a compile-time `offsetof` check, so every C and C++
/// build that includes the header verifies the layout it declares.
#[test]
fn azul_h_checks_every_padded_variant_payload_at_compile_time() {
    let header = azul_h();
    let mut offenders = Vec::new();
    for u in every_tagged_union() {
        let Some((want, _, _)) = rust_union_layout(&u) else {
            continue; // reported by a_union_variant_payload_starts_where_rust_puts_it
        };
        let tag = if u.u8_tag { 1 } else { 4 };
        for (variant, members) in &u.variants {
            let Some((first, ty, rk)) = members.first() else {
                continue;
            };
            let Some(l) = member_abi(ty, *rk) else {
                continue;
            };
            if round_up(tag, l.align) == want {
                continue; // C's own alignment already puts it there
            }
            let check = format!("offsetof(Az{}Variant_{}, {}) == {}", u.name, variant, first, want);
            if !header.contains(&check) {
                offenders.push(format!("Az{}Variant_{variant}: no `{check}` check", u.name));
            }
        }
    }
    assert_none("padded union variants without a compile-time offset check", offenders);
}

/// The leading identifier of `s` (`AzFoo_bar(...` -> `AzFoo_bar`).
fn leading_ident(s: &str) -> &str {
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    &s[..end]
}

/// The name a C function declaration or definition line declares: the last
/// identifier before its first `(`. `None` for a variable whose initializer
/// calls something (`static AzString x = AzString_fromConstStr(..)`).
fn declared_fn_name(decl: &str) -> Option<&str> {
    let head = decl.split_once('(')?.0.trim_end();
    if head.contains('=') {
        return None;
    }
    let start = head
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    Some(&head[start..]).filter(|n| !n.is_empty())
}

/// azul.h compiles as C on its own: no name is both a macro and a function,
/// and no function is declared both `static` (a header-only helper) and
/// `extern` (a libazul export). The header defined `AzString_fromConstStr`
/// as a macro AND as a `static inline` function, and `AzString_tr` as a
/// `static inline` helper while api.json exports `AzString_tr` - four errors
/// in every C translation unit that included it (B3, 2026-09-29).
#[test]
fn azul_h_never_emits_one_name_as_macro_and_function_or_with_two_linkages() {
    let mut macros = BTreeMap::new();
    let mut statics = BTreeMap::new();
    let mut externs = BTreeMap::new();
    for (i, line) in azul_h().lines().enumerate() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('#') {
            if let Some(def) = rest.trim_start().strip_prefix("define") {
                let name = leading_ident(def.trim_start());
                if !name.is_empty() {
                    macros.entry(name.to_string()).or_insert(i + 1);
                }
            }
        } else if t.starts_with("static ") {
            if let Some(name) = declared_fn_name(t) {
                statics.entry(name.to_string()).or_insert(i + 1);
            }
        } else if t.starts_with("extern ") && !t.starts_with("extern \"C\"") {
            if let Some(name) = declared_fn_name(t) {
                externs.entry(name.to_string()).or_insert(i + 1);
            }
        }
    }
    let mut offenders = Vec::new();
    for (name, line) in &macros {
        for (what, fns) in [("static", &statics), ("extern", &externs)] {
            if let Some(fn_line) = fns.get(name) {
                offenders.push(format!(
                    "{name}: a macro (line {line}) and a {what} function (line {fn_line})"
                ));
            }
        }
    }
    for (name, line) in &statics {
        if let Some(extern_line) = externs.get(name) {
            offenders.push(format!(
                "{name}: static (line {line}) and extern (line {extern_line})"
            ));
        }
    }
    assert_none("azul.h names with two meanings", offenders);
}

/// The C89 port of `restrict` is a macro for the declarations of azul.h only. A program that
/// includes azul.h and then `<string>` or `<stdlib.h>` met `__declspec(__restrict)` in the Windows
/// SDK's corecrt_malloc.h: C2485, 42 times, in every C++17 route of the Windows tab (2026-12-09).
/// The macro is undefined again before the header ends, and the reflection macros, which expand
/// in the program after that, do not name it.
#[test]
fn azul_h_leaves_no_restrict_macro_to_the_program() {
    let h = azul_h();
    let defined_at = h
        .find("#    define restrict __restrict")
        .expect("azul.h ports `restrict` to C89 compilers");
    let undef_at = h.rfind("#    undef restrict").expect("and undefines the port again");
    assert!(defined_at < undef_at, "the macro is undefined after it is defined");
    assert!(
        h[..undef_at].rfind("#ifdef AZ_RESTRICT_MACRO_DEFINED").is_some(),
        "and only when the header defined it"
    );
    let start = h.find("#define AZ_REFLECT_FULL").expect("azul.h has the reflection macros");
    let len = h[start..].find("end of C-only reflection macro").expect("the macros end");
    let body = h[start..start + len].replace("AZ_RESTRICT", "");
    assert!(!body.contains("restrict"), "the reflection macros expand in the program: AZ_RESTRICT, not restrict");
}

/// Ada (GNAT): an `in` parameter of a Convention-C record type is passed BY
/// REFERENCE (RM B.3(69)), while libazul's C functions take records by
/// value - every by-value record argument of the Ada binding was a pointer
/// on the C side (B2, 2026-09-29). Every record type it declares, structs
/// and tagged unions alike, has Convention `C_Pass_By_Copy` (RM B.3(60.13)).
/// And a `repr(C, u8)` union's tag enumeration is one byte (`'Size use 8`),
/// not the int a Convention-C enumeration gets: with an int tag, every union
/// whose payloads are less than 4-aligned had them 3 bytes late.
#[test]
fn ada_records_cross_by_copy_and_u8_union_tags_are_one_byte() {
    let ada = super::lang_ada::generate(ir(), &super::CodegenConfig::c_header())
        .expect("the Ada binding generates");
    let mut offenders = Vec::new();
    let mut record: Option<String> = None;
    for line in ada.lines() {
        let t = line.trim();
        // `type Az_Foo is record` / `type Az_Foo (Tag : ..) is record`
        if let Some(rest) = t.strip_prefix("type ") {
            if t.ends_with("is record") {
                record = Some(leading_ident(rest).to_string());
            }
        }
        if let Some(rest) = t.strip_prefix("pragma Convention (C, ") {
            let name = rest.trim_end_matches(");");
            if record.as_deref() == Some(name) {
                offenders.push(format!("{name}: a Convention-C record crosses by reference"));
            }
        }
    }
    for u in every_tagged_union().iter().filter(|u| u.u8_tag) {
        let tag = format!("{}_Tag", super::lang_ada::ada_ffi_type_name(&u.name));
        if ada.contains(&format!("type {tag} is")) && !ada.contains(&format!("for {tag}'Size use 8;")) {
            offenders.push(format!("{tag}: a u8 union tag with no `'Size use 8`"));
        }
    }
    assert_none("Ada records and union tags unlike the C ABI", offenders);
}

/// FreeBASIC (B2: "azul.bi likely does not compile"). Its declarations must
/// be ones fbc accepts and lays out like C:
///
/// * only FreeBASIC integer types: `Long`/`ULong` are 32-bit and
///   `LongInt`/`ULongInt` 64-bit - the binding said `LongInt` for `i32`
///   (twice the C size) and `LongLong`/`ULongLong` (no such type) for 64-bit;
/// * a `Type` holds another `Az*` type by value only once that type is
///   declared - the binding emitted every union before every struct and the
///   monomorphized aliases (`LayoutWidthValue`, ...) and plain aliases never;
/// * a `repr(C, u8)` union's `tag` is one byte (`UByte`), not an `Enum`.
#[test]
fn freebasic_declares_every_type_before_use_with_c_sized_fields() {
    let bi = super::lang_freebasic::generate(ir(), &super::CodegenConfig::c_header())
        .expect("the FreeBASIC binding generates");
    let mut offenders = Vec::new();
    let mut declared: BTreeSet<String> = BTreeSet::new();
    let mut in_type: Option<String> = None;
    for (i, line) in bi.lines().enumerate() {
        let t = line.trim();
        if t.starts_with('\'') {
            continue;
        }
        for bad in ["LongLong", "ULongLong"] {
            if t.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == bad) {
                offenders.push(format!("line {}: `{bad}` is not a FreeBASIC type: {t}", i + 1));
            }
        }
        if t.starts_with("Declare ") {
            continue; // a method or an import, not a field
        }
        if let Some(name) = t.strip_prefix("Enum ") {
            declared.insert(leading_ident(name).to_string());
            continue;
        }
        if let Some(rest) = t.strip_prefix("Type ") {
            let name = leading_ident(rest).to_string();
            if rest[name.len()..].trim_start().starts_with("As ") {
                declared.insert(name); // an alias or a procedure pointer type
            } else {
                in_type = Some(name);
            }
            continue;
        }
        if t == "End Type" {
            if let Some(name) = in_type.take() {
                declared.insert(name);
            }
            continue;
        }
        let Some(owner) = &in_type else { continue };
        // A field: `name As T` or `name(0 To N) As T`; a pointer may name a
        // type declared later.
        let Some((_, ty)) = t.split_once(" As ") else { continue };
        let ty = ty.trim();
        if ty.ends_with(" Ptr") || !ty.starts_with("Az") {
            continue;
        }
        if !declared.contains(ty) {
            offenders.push(format!("line {}: {owner} holds {ty} by value before it is declared", i + 1));
        }
    }
    for u in every_tagged_union().iter().filter(|u| u.u8_tag) {
        let head = format!("Type Az{}\n", u.name);
        if let Some(start) = bi.find(&head) {
            let body = &bi[start + head.len()..];
            let first = body.lines().next().unwrap_or("").trim();
            if first != "tag As UByte" {
                offenders.push(format!("Az{}: a u8 union's tag is `{first}`, not `tag As UByte`", u.name));
            }
        }
    }
    let shown: Vec<String> = offenders.iter().take(40).cloned().collect();
    assert!(
        offenders.is_empty(),
        "{} FreeBASIC declaration(s) fbc rejects or lays out unlike C (first {}):\n  {}",
        offenders.len(),
        shown.len(),
        shown.join("\n  ")
    );
}

/// Red/System (B2: "every tagged union is an 8-byte opaque placeholder, so
/// no CSS property can cross the FFI"): every tagged union alias - regular
/// or monomorphized - is a blob of exactly its C size (`c_layout`), and every
/// `AzX! value` field names an alias declared before it (the monomorphized
/// aliases were never declared, and all unions followed all structs).
#[test]
fn red_declares_every_alias_before_use_and_sizes_unions_like_c() {
    let reds = super::lang_red::generate(ir(), &super::CodegenConfig::c_header())
        .expect("the Red/System binding generates");
    let mut offenders = Vec::new();
    let mut declared: BTreeSet<String> = BTreeSet::new();
    let mut current: Option<(String, usize)> = None; // (alias, blob bytes so far)
    let mut blob_bytes: BTreeMap<String, usize> = BTreeMap::new();
    for (i, line) in reds.lines().enumerate() {
        let t = line.trim();
        if let Some((name, _)) = t.split_once("!: alias struct! [") {
            current = Some((name.to_string(), 0));
            continue;
        }
        let Some((alias, bytes)) = current.as_mut() else { continue };
        if t == "]" {
            blob_bytes.insert(alias.clone(), *bytes);
            declared.insert(alias.clone());
            current = None;
            continue;
        }
        // `name [type]` - a blob cell or a field.
        let Some(ty) = t.split_once('[').map(|(_, r)| r.trim_end_matches(']').trim()) else {
            continue;
        };
        *bytes += match ty {
            "byte-ptr!" => 8,
            "integer!" | "float32!" => 4,
            "byte!" | "logic!" => 1,
            "float!" => 8,
            _ => 0,
        };
        if let Some(by_value) = ty.strip_suffix("! value") {
            if !declared.contains(by_value) {
                offenders.push(format!("line {}: {alias} holds {by_value}! before it is declared", i + 1));
            }
        }
    }
    for u in every_tagged_union() {
        let alias = format!("Az{}", u.name);
        let Some(bytes) = blob_bytes.get(&alias) else { continue };
        let want = super::c_layout::type_layout(&u.name, ir()).map(|l| l.size);
        if want != Some(*bytes) {
            offenders.push(format!("{alias}!: {bytes} bytes, C has {want:?}"));
        }
    }
    let shown: Vec<String> = offenders.iter().take(40).cloned().collect();
    assert!(
        offenders.is_empty(),
        "{} Red/System alias problem(s) (first {}):\n  {}",
        offenders.len(),
        shown.len(),
        shown.join("\n  ")
    );
}

/// VB6 (B2: "a `Declare` cannot pass or return a UDT by value; the binding
/// skips every CSS constructor and does not declare the `..Byref` twins").
/// A function that passes or returns an aggregate by value is declared and
/// called through the `<symbol>Byref` twin libazul exports for exactly this
/// (aggregates by pointer, the result through an out-pointer) - never as
/// its by-value symbol with the record silently passed ByRef, and never
/// left as a `SKIPPED` note.
#[test]
fn vb6_calls_every_aggregate_function_through_its_byref_twin() {
    let vb6 = super::lang_vb6::generate(ir(), &super::CodegenConfig::c_header())
        .expect("the VB6 binding generates");
    let aliases: BTreeSet<&str> = vb6
        .lines()
        .filter(|l| l.trim_start().starts_with("Public Declare "))
        .filter_map(|l| l.split("Alias \"").nth(1)?.split('"').next())
        .collect();
    let mut offenders: Vec<String> = vb6
        .lines()
        .filter(|l| l.contains("UDT ByVal") || l.contains("AzXxx ByVal"))
        .map(|l| format!("still a SKIPPED note: {}", l.trim()))
        .collect();
    let mut twins = 0usize;
    for f in &ir().functions {
        let aggregate = f
            .args
            .iter()
            .any(|a| a.ref_kind == ArgRefKind::Owned && ir().is_value_aggregate(&a.type_name))
            || f.return_type.as_deref().is_some_and(|r| ir().is_value_aggregate(r));
        if !aggregate {
            continue;
        }
        let symbol = super::managed_host_invoker::managed_c_symbol(f);
        if aliases.contains(symbol.as_str()) {
            offenders.push(format!("{symbol}: declared by value, VB6 cannot call it"));
        }
        if aliases.contains(format!("{symbol}Byref").as_str()) {
            twins += 1;
        }
    }
    assert!(twins > 1000, "only {twins} Byref twins declared");
    let shown: Vec<String> = offenders.iter().take(40).cloned().collect();
    assert!(
        offenders.is_empty(),
        "{} VB6 declaration(s) of an aggregate function (first {}):\n  {}",
        offenders.len(),
        shown.len(),
        shown.join("\n  ")
    );
}

/// c_layout (the Fortran union blobs, `return_c_size`) sizes and aligns
/// every tagged union exactly as Rust does.
#[test]
fn c_layout_sizes_every_tagged_union_like_rust() {
    let mut offenders = Vec::new();
    for u in every_tagged_union() {
        let want = rust_union_layout(&u).map(|(_, size, align)| (size, align));
        let got = super::c_layout::type_layout(&u.name, ir()).map(|l| (l.size, l.align));
        if want != got {
            offenders.push(format!("{}: Rust (size, align) {want:?}, c_layout {got:?}", u.name));
        }
    }
    assert_none("tagged unions c_layout sizes unlike Rust", offenders);
}

// ============================================================================
// Emitter lint
// ============================================================================

/// The emitter source files of the shipped bindings, plus the shared code
/// every emitter inherits. Driven by `docgen::SHIPPED_LANGUAGES`: a shipped
/// language without an entry here fails the lint.
fn emitter_sources() -> BTreeMap<String, Vec<PathBuf>> {
    let v2 = repo_root().join("doc/src/codegen/v2");
    let rs_files = |p: PathBuf| -> Vec<PathBuf> {
        if p.is_file() {
            return vec![p];
        }
        walkdir::WalkDir::new(p)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
            .map(|e| e.path().to_path_buf())
            .collect()
    };
    let mut out = BTreeMap::new();
    out.insert(
        "shared".to_string(),
        [
            "ir.rs",
            "ir_builder.rs",
            "managed_host_invoker.rs",
            "managed_lang_helpers.rs",
            "transmute_helpers.rs",
            "module_plan.rs",
            "config.rs",
            "generator.rs",
            "mod.rs",
        ]
        .iter()
        .flat_map(|f| rs_files(v2.join(f)))
        .collect(),
    );
    for lang in crate::docgen::SHIPPED_LANGUAGES {
        let paths: Vec<PathBuf> = match *lang {
            "c" => vec![v2.join("lang_c.rs")],
            "python" => vec![v2.join("lang_python.rs")],
            "rust" => vec![v2.join("lang_rust.rs"), v2.join("lang_reexports.rs"), v2.join("rust")],
            // Scala has no emitter of its own: it uses the Java binding.
            "scala" => continue,
            other => vec![v2.join(format!("lang_{other}"))],
        };
        let files: Vec<PathBuf> = paths.into_iter().flat_map(rs_files).collect();
        assert!(!files.is_empty(), "shipped language `{lang}` has no emitter sources");
        out.insert(lang.to_string(), files);
    }
    out
}

/// One ordinary string literal: its line, its text, and the source text on
/// the same line just before and just after it.
struct Literal {
    line: usize,
    text: String,
    before: String,
    after: String,
}

/// Every ordinary string literal in Rust source, skipping comments, raw
/// strings (the runtime templates an emitter writes out) and char literals.
fn string_literals(src: &str) -> Vec<Literal> {
    let b = src.as_bytes();
    let (mut i, mut line) = (0usize, 1usize);
    let mut out = Vec::new();
    while i < b.len() {
        match b[i] {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 2;
            }
            b'r' if (b.get(i + 1) == Some(&b'"') || b.get(i + 1) == Some(&b'#'))
                && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) =>
            {
                let mut j = i + 1;
                let mut hashes = 0;
                while b.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if b.get(j) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                j += 1;
                let close: Vec<u8> = std::iter::once(b'"')
                    .chain(std::iter::repeat_n(b'#', hashes))
                    .collect();
                while j < b.len() && !b[j..].starts_with(&close) {
                    if b[j] == b'\n' {
                        line += 1;
                    }
                    j += 1;
                }
                i = j + close.len();
            }
            b'\'' => {
                // A char literal ('x', '\n', '\'') or a lifetime ('a).
                if b.get(i + 1) == Some(&b'\\') {
                    i += 2;
                    while i < b.len() && b[i] != b'\'' {
                        i += 1;
                    }
                    i += 1;
                } else if b.get(i + 2) == Some(&b'\'') {
                    i += 3;
                } else {
                    i += 1;
                }
            }
            b'"' => {
                let start_line = line;
                let mut j = i + 1;
                let mut s = String::new();
                while j < b.len() && b[j] != b'"' {
                    if b[j] == b'\\' {
                        j += 1;
                    }
                    if b[j] == b'\n' {
                        line += 1;
                    }
                    s.push(b[j] as char);
                    j += 1;
                }
                let line_start = src[..i].rfind('\n').map_or(0, |p| p + 1);
                let line_end = src[j.min(src.len())..].find('\n').map_or(src.len(), |p| j + p);
                out.push(Literal {
                    line: start_line,
                    text: s,
                    before: src[line_start..i].to_string(),
                    after: src[(j + 1).min(line_end)..line_end].to_string(),
                });
                i = j + 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// Names that identify ONE API item: every class name, every `Az<Class>_*`
/// C symbol, and every method name fewer than 5 classes share (a name like
/// `create` or `default` is a convention every class follows, not one item).
fn specific_api_names() -> (BTreeSet<String>, BTreeSet<String>) {
    let class_names: BTreeSet<String> = classes().keys().map(|s| s.to_string()).collect();
    let mut method_classes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for f in &ir().functions {
        if f.kind.is_trait_function() || f.kind == FunctionKind::EnumVariantConstructor {
            continue;
        }
        method_classes
            .entry(f.method_name.as_str())
            .or_default()
            .insert(f.class_name.as_str());
    }
    // Words every language uses for its own types and keywords.
    const COMMON: &[&str] = &[
        "bool", "char", "str", "string", "int", "float", "double", "void", "auto", "long",
        "short", "byte", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64",
        "usize", "isize", "none", "some", "true", "false", "null", "nil", "self", "type",
        "object", "union", "struct", "enum", "class", "match", "new", "get", "set", "len",
        "ptr", "cap", "data", "value", "name", "size", "index", "item", "list", "map",
    ];
    let methods = method_classes
        .into_iter()
        .filter(|(m, c)| c.len() < 5 && m.len() > 2 && !COMMON.contains(m))
        .map(|(m, _)| m.to_string())
        .collect();
    (class_names, methods)
}

/// The emitters must never decide behaviour by the literal name of one API
/// type, function or C symbol (`== "Button"`, `["U8Vec", "StringVec"]`,
/// `"AzApp_run"`, `"with_child"`): that is how a binding ends up working for
/// the hello-world and nothing else, and how it silently breaks when api.json
/// renames or adds a type. Derive the decision from the IR (category, shape,
/// traits) instead.
///
/// The few places that must name an API item (the IR itself defining what
/// `String` and `RefAny` are) carry `allow-api-name: <reason>` on the line or
/// the line above, so every exception is visible and reviewed.
#[test]
fn emitters_never_key_behaviour_on_api_names() {
    let (class_names, methods) = specific_api_names();
    let symbol = |s: &str| {
        s.strip_prefix("Az").is_some_and(|rest| {
            rest.split_once('_').is_some_and(|(c, f)| {
                class_names.contains(c) && f.chars().next().is_some_and(|ch| ch.is_ascii_lowercase())
            })
        })
    };
    let mut offenders = Vec::new();
    for (lang, files) in emitter_sources() {
        for path in files {
            // A flat adjacent test file is a test module: it checks real
            // api.json data, so it names concrete items like an inline one.
            if path.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_test.rs")) {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&path) else { continue };
            let lines: Vec<&str> = src.lines().collect();
            // A marker covers the next line of CODE (comment lines in between
            // are part of the reason, which is usually more than one line),
            // and everything up to the matching close if that line opens a
            // block or a list: some exceptions are a whole table rather than
            // one decision - a prelude is a curated set of names by
            // definition, a C-type-to-native-type map names C types by nature
            // - and marking every line of one would bury the reason.
            // A comment never nests anything - counting the brackets in the
            // reason's own prose would end the block it is introducing.
            let depth_of = |line: &str| {
                if line.trim_start().starts_with("//") {
                    return 0;
                }
                line.chars().filter(|c| matches!(c, '[' | '(' | '{')).count() as i32
                    - line.chars().filter(|c| matches!(c, ']' | ')' | '}')).count() as i32
            };
            let mut block_allowed: BTreeSet<usize> = BTreeSet::new();
            for (i, line) in lines.iter().enumerate() {
                if !line.contains("allow-api-name") {
                    continue;
                }
                // Walk to the first line that is not a comment.
                let mut j = i;
                let mut depth = depth_of(line);
                while depth == 0 && j + 1 < lines.len() {
                    let next = lines[j + 1].trim_start();
                    if !(next.starts_with("//") || next.is_empty()) {
                        break;
                    }
                    j += 1;
                }
                if j + 1 < lines.len() {
                    block_allowed.insert(j + 2);
                    depth += depth_of(lines[j + 1]);
                }
                // Then to the close of whatever that line opened.
                let mut k = j + 1;
                while depth > 0 && k + 1 < lines.len() {
                    k += 1;
                    block_allowed.insert(k + 1);
                    depth += depth_of(lines[k]);
                }
            }
            let allowed = |line: usize| {
                let here = lines.get(line.wrapping_sub(1)).copied().unwrap_or("");
                let above = lines.get(line.wrapping_sub(2)).copied().unwrap_or("");
                here.contains("allow-api-name")
                    || above.contains("allow-api-name")
                    || block_allowed.contains(&line)
            };
            // Test modules may name concrete items: they check real api.json data.
            let test_start = src.find("#[cfg(test)]").map_or(usize::MAX, |p| src[..p].lines().count());
            for Literal { line, text: lit, before, after } in string_literals(&src) {
                if line > test_start || allowed(line) {
                    continue;
                }
                // A one-word method name (`dom`, `log`) is also an ordinary
                // word; it only keys behaviour when compared against.
                let compared = {
                    let b = before.trim_end();
                    let a = after.trim_start();
                    b.ends_with("==")
                        || b.ends_with("!=")
                        || b.ends_with("&")
                        || b.ends_with('|')
                        || before.contains("matches!(")
                        || a.starts_with("=>")
                        || a.starts_with("==")
                        || a.starts_with('|')
                };
                let why = if class_names.contains(&lit) {
                    "an API type name"
                } else if symbol(&lit) {
                    "an API C symbol"
                } else if methods.contains(&lit) && (lit.contains('_') || compared) {
                    "an API method name"
                } else {
                    continue;
                };
                let rel = path.strip_prefix(repo_root()).unwrap_or(&path).display().to_string();
                offenders.push(format!("[{lang}] {rel}:{line}: \"{lit}\" is {why}"));
            }
        }
    }
    assert_none("emitter behaviour keyed on API names", offenders);
}

// ============================================================================
// Generated output
// ============================================================================

fn codegen_dir() -> PathBuf {
    repo_root().join("target").join("codegen")
}

/// The newest modification time of any emitter source: a generated file older
/// than this was produced by a program that no longer exists.
fn newest_emitter_mtime() -> Option<std::time::SystemTime> {
    walkdir::WalkDir::new(repo_root().join("doc/src/codegen"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
        // These tests do not produce any output; editing them must not make
        // every generated file look stale.
        .filter(|e| {
            e.path()
                .file_name()
                .is_some_and(|n| n != "bug_classes.rs" && n != "native_optionals.rs")
        })
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .chain(std::fs::metadata(repo_root().join("api.json")).ok()?.modified().ok())
        .max()
}

/// A generated file's text. A missing file, or (outside CI, where the
/// checkout's mtimes are meaningless) one older than the emitter sources, is a
/// test failure with the command that fixes it - never a silent pass.
pub(super) fn generated(rel: &str) -> String {
    let path = codegen_dir().join(rel);
    let modified = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .unwrap_or_else(|_| {
            panic!(
                "{} is missing: run `cargo run -r -p azul-doc -- codegen all` first",
                path.display()
            )
        });
    if std::env::var_os("CI").is_none() && newest_emitter_mtime().is_some_and(|t| t > modified) {
        panic!(
            "{} is older than the codegen sources or api.json: run `cargo run -r -p azul-doc -- \
             codegen all` first (a verdict on a stale output is about a different program)",
            path.display()
        );
    }
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every file under `dir` (relative to target/codegen) with one of `exts`.
pub(super) fn generated_tree(dir: &str, exts: &[&str]) -> Vec<(String, String)> {
    let root = codegen_dir().join(dir);
    let mut out: Vec<(String, String)> = walkdir::WalkDir::new(&root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| exts.contains(&x))
        })
        .map(|e| {
            let rel = e.path().strip_prefix(codegen_dir()).unwrap().display().to_string();
            (rel.clone(), generated(&rel))
        })
        .collect();
    out.sort();
    assert!(!out.is_empty(), "no generated {exts:?} files under target/codegen/{dir}");
    out
}

/// The files that make up each shipped binding, from `docgen::SHIPPED_LANGUAGES`.
/// A shipped language this function does not know fails every output test.
fn shipped_outputs() -> BTreeMap<&'static str, Vec<(String, String)>> {
    let one = |rel: &str| vec![(rel.to_string(), generated(rel))];
    let mut out = BTreeMap::new();
    for lang in crate::docgen::SHIPPED_LANGUAGES {
        let files = match *lang {
            "c" => one("azul.h"),
            "cpp" => ["azul03.hpp", "azul11.hpp", "azul14.hpp", "azul17.hpp", "azul20.hpp", "azul23.hpp"]
                .iter()
                .flat_map(|f| one(f))
                .collect(),
            "rust" => one("dll_api_external.rs")
                .into_iter()
                .chain(one("reexports.rs"))
                .collect(),
            "python" => one("python_api.rs"),
            "csharp" => one("Azul.cs"),
            "java" | "scala" => generated_tree("java", &["java"]),
            "kotlin" => one("kotlin/Azul.kt"),
            "lua" => one("azul.lua"),
            "ruby" => one("azul.rb"),
            "node" => one("node/azul.js"),
            "ocaml" => generated_tree("ocaml", &["ml"]),
            "zig" => one("azul.zig"),
            "go" => generated_tree("go", &["go"]),
            "pascal" => one("azul.pas"),
            "fortran" => generated_tree("fortran", &["f90"]),
            "haskell" => generated_tree("haskell", &["hs", "c"]),
            "d" => one("azul.d"),
            "crystal" => one("azul.cr"),
            "swift" => one("azul.swift"),
            other => panic!("shipped language `{other}` has no entry in bug_classes::shipped_outputs"),
        };
        out.insert(*lang, files);
    }
    out
}

/// Every function libazul exports, from the generated C header.
fn exported_functions() -> BTreeSet<String> {
    let h = generated("azul.h");
    let mut out = BTreeSet::new();
    for line in h.lines().filter(|l| l.contains("DLLIMPORT")) {
        if let Some(open) = line.find('(') {
            let head = line[..open].trim_end();
            let name: String = head
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if name.starts_with("Az") {
                out.insert(name);
            }
        }
    }
    assert!(out.len() > 1000, "found only {} exports in azul.h", out.len());
    out
}

/// Everything libazul exports: the public C API (`azul.h`), every `extern "C"`
/// function the generated DLL body defines (the `Byref` / `Struct` /
/// `WithCtx` twins included), and the engine's own exports - the
/// host-invoker entry points each `impl_managed_callback!` site names
/// (`AzApp_set<X>Invoker`, `Az<X>_createFromHostHandle`) and every other
/// `extern "C" fn Az*` in core/, layout/ and the Sync SDK's facade.
fn all_exports() -> BTreeSet<String> {
    let mut out = exported_functions();
    // azul.h's own static inline helpers and macros (`AzString_fromConstStr`,
    // the `Az<Union>_is<Variant>` tag tests): available to anything that
    // includes the header.
    for line in generated("azul.h").lines() {
        let t = line.trim_start();
        let rest = t
            .strip_prefix("#define ")
            .or_else(|| t.starts_with("static inline").then(|| t.split_once('(').map_or(t, |(h, _)| h)));
        if let Some(rest) = rest {
            let name: String = rest
                .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .find(|w| w.starts_with("Az"))
                .unwrap_or("")
                .to_string();
            let name = if t.starts_with("#define ") {
                rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect()
            } else {
                name
            };
            if name.starts_with("Az") {
                out.insert(name);
            }
        }
    }
    let ident = |s: &str| -> String {
        s.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect()
    };
    for line in generated("dll_api_internal.rs").lines() {
        if let Some(p) = line.find("extern \"C\" fn Az") {
            out.insert(ident(&line[p + "extern \"C\" fn ".len()..]));
        }
    }
    // The Sync SDK is a crate of its own (the facade `azlin-storage-sdk`): the thunks of its
    // custom-drive callback are exported by libazul like those of core and layout.
    for dir in ["core/src", "layout/src", "libs/storage-sdk/src"] {
        for e in walkdir::WalkDir::new(repo_root().join(dir))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
            .filter(|e| !e.path().to_string_lossy().ends_with("_test.rs"))
        {
            let Ok(src) = std::fs::read_to_string(e.path()) else { continue };
            for line in src.lines() {
                let t = line.trim_start();
                for key in ["setter_fn:", "from_handle_fn:", "from_handle_byref_fn:"] {
                    if let Some(rest) = t.strip_prefix(key) {
                        out.insert(ident(rest.trim_start()));
                    }
                }
                if let Some(p) = t.find("extern \"C\" fn Az") {
                    out.insert(ident(&t[p + "extern \"C\" fn ".len()..]));
                }
            }
        }
    }
    out.retain(|s| s.starts_with("Az"));
    out
}

/// Every `Az<Type>_<function>` the text USES as a libazul symbol: quoted
/// (`"AzX_y"`, `'AzX_y'`, Ruby's `:AzX_y`) or called (`AzX_y(`) - a binding's
/// own identifiers that merely look like one (Haskell's `AzXType_inner`,
/// Fortran's `AzXType_default => null()`) are neither. Names the text defines
/// itself (a C shim's `static void AzX_trampoline(...) {`) are left out.
fn referenced_symbols(text: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut used = BTreeSet::new();
    let mut defined = BTreeSet::new();
    for line in text.lines() {
        let b = line.as_bytes();
        let mut i = 0;
        // `function AzImageRef_getRawimage_2(...); external name 'AzImageRef_getRawimage';`
        // BINDS a local name to an export. Pascal folds case, so two api.json
        // methods differing only in case need one renamed; the renamed side is
        // a declaration, not a reference to a symbol that does not exist. Only
        // a line that also quotes the real export counts as such a binding, so
        // a plain `extern` declaration still has to name something exported.
        let renames_an_export = line.contains("external")
            && line.matches(['"', '\'']).count() >= 2
            && line.contains("Az");
        while i + 2 < b.len() {
            let boundary = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
            if boundary && b[i] == b'A' && b[i + 1] == b'z' && b[i + 2].is_ascii_uppercase() {
                let mut j = i;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                let tok = &line[i..j];
                let is_fn = tok
                    .split_once('_')
                    .is_some_and(|(_, f)| f.chars().next().is_some_and(|c| c.is_ascii_lowercase()));
                if is_fn {
                    let before = if i > 0 { b[i - 1] } else { b' ' };
                    let quoted = matches!(before, b'"' | b'\'' | b':')
                        && !(before == b':' && i > 1 && b[i - 2] == b':');
                    let rest = line[j..].trim_start();
                    let called = rest.starts_with('(');
                    // `<type> AzX_y(...) {` / `... )` : a C definition, the
                    // text before the name ending in a type (or `*`).
                    let head = line[..i].trim_end();
                    let last_word = head
                        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .next()
                        .unwrap_or("");
                    let definition = called
                        && (head.ends_with('*')
                            || (!last_word.is_empty()
                                && head.ends_with(last_word)
                                && !matches!(last_word, "return" | "else" | "case" | "sizeof" | "call" | "do")))
                        && {
                            let t = line.trim_end();
                            t.ends_with('{') || t.ends_with(')') || t.ends_with('}')
                        };
                    // `void (__cdecl *AzX_y)(void) = ...;`: a function-pointer
                    // variable the binding defines itself (the ABI guard's MSVC
                    // load hook) - not an import.
                    let fn_pointer_variable = head.ends_with('*')
                        && rest
                            .strip_prefix(')')
                            .is_some_and(|r| r.trim_start().starts_with('('));
                    if definition || fn_pointer_variable || (renames_an_export && !quoted) {
                        defined.insert(tok.to_string());
                    } else if quoted || called {
                        used.insert(tok.to_string());
                    }
                }
                i = j;
            } else {
                i += 1;
            }
        }
    }
    (used, defined)
}

/// The ABI guard's MSVC load hook, `void (__cdecl *AzAbi_checkAtLoadEntry)(void)
/// = AzAbi_checkAtLoad;`, is a function-pointer VARIABLE the C header defines
/// itself; its `/include:` pragma quotes it. It was read as an import that
/// libazul does not export (2026-10-05).
#[test]
fn a_function_pointer_variable_the_binding_defines_is_not_an_import() {
    let (used, defined) = referenced_symbols(
        "void (__cdecl *AzAbi_checkAtLoadEntry)(void) = AzAbi_checkAtLoad;\n\
         #pragma comment(linker, \"/include:AzAbi_checkAtLoadEntry\")\n\
         AzDom_clone(x);",
    );
    assert!(defined.contains("AzAbi_checkAtLoadEntry"), "{defined:?}");
    let imports: BTreeSet<String> = used.difference(&defined).cloned().collect();
    assert_eq!(imports, BTreeSet::from(["AzDom_clone".to_string()]));
}

/// A failure that names thousands of items is only actionable in full, but a
/// panic message that long is unreadable. `AZ_BUG_CLASS_DUMP=<dir>` writes
/// every offender to `<dir>/<what>-<lang>.txt` while the message stays a
/// summary.
fn dump_full(lang: &str, what: &str, items: &[String]) {
    let Some(dir) = std::env::var_os("AZ_BUG_CLASS_DUMP") else {
        return;
    };
    let dir = PathBuf::from(dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let slug: String = what
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let _ = std::fs::write(dir.join(format!("{slug}-{lang}.txt")), items.join("\n"));
}

/// What each API function is: its kind, and the category of the type it sits
/// on, keyed by C name.
fn function_kinds() -> &'static BTreeMap<String, (FunctionKind, String)> {
    static KINDS: OnceLock<BTreeMap<String, (FunctionKind, String)>> = OnceLock::new();
    KINDS.get_or_init(|| {
        ir().functions
            .iter()
            .map(|f| {
                let category = ir()
                    .find_struct(&f.class_name)
                    .map(|s| s.category)
                    .or_else(|| ir().find_enum(&f.class_name).map(|e| e.category))
                    .map_or_else(|| "?".to_string(), |c| format!("{c:?}"));
                (f.c_name.clone(), (f.kind, category))
            })
            .collect()
    })
}

/// Summarizes missing C symbols by WHAT they are - `Delete on Vec x412`,
/// `EnumVariantConstructor on Enum x88` - so a coverage failure states the
/// shape of the gap (one emitter branch that never runs) instead of a wall of
/// names, then gives examples from the largest group.
fn summarize_symbols(lang: &str, what: &str, missing: &[String], total: usize) -> String {
    dump_full(lang, what, missing);
    let kinds = function_kinds();
    let mut groups: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for m in missing {
        let key = kinds
            .get(m)
            .map_or_else(|| "not an IR function".to_string(), |(k, c)| format!("{k:?} on {c}"));
        groups.entry(key).or_default().push(m.as_str());
    }
    let mut by_size: Vec<(&String, &Vec<&str>)> = groups.iter().collect();
    by_size.sort_by_key(|(k, v)| (std::cmp::Reverse(v.len()), (*k).clone()));
    let shape: Vec<String> = by_size.iter().map(|(k, v)| format!("{k} x{}", v.len())).collect();
    let examples: Vec<&str> = by_size
        .first()
        .map(|(_, v)| v.iter().take(3).copied().collect())
        .unwrap_or_default();
    format!(
        "[{lang}] {} of {total} {what}: {}; e.g. {}",
        missing.len(),
        shape.join(", "),
        examples.join(", ")
    )
}

/// Summarizes a per-language list of missing items for a failure message.
fn summarize(lang: &str, what: &str, missing: &[String], total: usize) -> String {
    dump_full(lang, what, missing);
    let shown: Vec<&str> = missing.iter().take(8).map(String::as_str).collect();
    format!(
        "[{lang}] {} of {total} {what}: {}{}",
        missing.len(),
        shown.join(", "),
        if missing.len() > shown.len() { ", ..." } else { "" }
    )
}

/// A binding may only call what libazul exports. A reference to anything
/// else (`AzDom_deepCopy` where the export is `AzDom_clone`, a `Byref` twin
/// the DLL never emitted) is a link error in a compiled binding and a runtime
/// crash in a dynamic one.
#[test]
fn bindings_only_reference_symbols_libazul_exports() {
    let exports = all_exports();
    let mut offenders = Vec::new();
    for (lang, files) in shipped_outputs() {
        // A name the binding defines itself (in any of its files - a C shim
        // defines what its Haskell/OCaml side imports) is not a libazul symbol.
        let mut used = BTreeSet::new();
        let mut defined = BTreeSet::new();
        for (_, text) in &files {
            let (u, d) = referenced_symbols(text);
            used.extend(u);
            defined.extend(d);
        }
        let total: BTreeSet<String> = used.difference(&defined).cloned().collect();
        let missing: BTreeSet<String> = total.iter().filter(|s| !exports.contains(*s)).cloned().collect();
        if !missing.is_empty() {
            let m: Vec<String> = missing.into_iter().collect();
            offenders.push(summarize(lang, "referenced symbols are not exported", &m, total.len()));
        }
    }
    assert_none("bindings referencing symbols libazul does not export", offenders);
}

/// The API every binding must reach: every IR function (methods, trait
/// functions, variant constructors), except those of libazul's own
/// destructor/cloner types (`*VecDestructor`, `InstantPtrCloneCallback`,
/// ...), which no binding wraps - they are memory-management plumbing - and
/// the two optional forms below.
fn api_functions() -> BTreeSet<String> {
    // A unit enum is a plain C enum value: a binding may expose it as its own
    // enum, with the language's equality, ordering and hashing of that value,
    // and never call `Az<Enum>_<variant>()` or its derives. And a type with a
    // total order may surface ordering through `_cmp` alone.
    let unit_enum = |class: &str| ir().find_enum(class).is_some_and(|e| !e.is_union);
    let has_cmp: BTreeSet<&str> = ir()
        .functions
        .iter()
        .filter(|f| f.kind == FunctionKind::Cmp)
        .map(|f| f.class_name.as_str())
        .collect();
    let optional = |f: &FunctionDef| {
        unit_enum(&f.class_name)
            || (f.kind == FunctionKind::PartialCmp && has_cmp.contains(f.class_name.as_str()))
    };
    let internal = |class: &str| {
        ir().find_struct(class)
            .is_some_and(|s| s.category == TypeCategory::DestructorOrClone)
            || ir()
                .find_enum(class)
                .is_some_and(|e| e.category == TypeCategory::DestructorOrClone)
    };
    ir().functions
        .iter()
        .filter(|f| !internal(&f.class_name) && !optional(f))
        .map(|f| f.c_name.clone())
        .collect()
}

/// A C symbol in the spelling-independent form every binding's name for it
/// shares: lowercase, no underscores, without a leading `c` (Haskell's
/// `c_AzX`) or a trailing ABI-twin suffix (`Byref`, `Struct`, `WithCtx`).
/// `AzHttpClient_partialEq`, Ruby's `az_http_client_partial_eq` and Crystal's
/// `azHttpClient_partialEq` are all `azhttpclientpartialeq`.
fn canonical_symbol(token: &str) -> Option<String> {
    let mut t: String = token.chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase();
    if t.starts_with("caz") {
        t.remove(0);
    }
    if !t.starts_with("az") {
        return None;
    }
    for suffix in ["structbyref", "withctxbyref", "byref", "struct", "withctx"] {
        if let Some(stem) = t.strip_suffix(suffix) {
            t = stem.to_string();
            break;
        }
    }
    Some(t)
}

/// For every canonical symbol, on how many lines of `files` it appears (a
/// line that names it twice - a declaration binding an alias to the C name -
/// counts once).
fn symbol_line_counts(files: &[(String, String)]) -> BTreeMap<String, usize> {
    // A comment naming a symbol is not a call. Counting one would mean a
    // binding scores green for the very functions it documents as skipped -
    // rewarding the note instead of the wrapper - so a line that is nothing
    // but a comment, in any of the shipped languages' syntaxes, is not
    // evidence of reach.
    const COMMENT: &[&str] = &[
        "//", "/*", "*/", "*", "#", "--", "(*", "*)", "{-", "-}", "!", ";", "%", "{ ", "}",
    ];
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for (_, text) in files {
        for line in text.lines() {
            if !line.contains("az") && !line.contains("Az") {
                continue;
            }
            let t = line.trim_start();
            if COMMENT.iter().any(|c| t.starts_with(c)) {
                continue;
            }
            let on_line: BTreeSet<String> = line
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|w| w.len() > 3)
                .filter_map(canonical_symbol)
                .collect();
            for c in on_line {
                *out.entry(c).or_default() += 1;
            }
        }
    }
    out
}

/// Every API function is declared by every binding with its own FFI layer
/// (C, C++ and Swift use azul.h itself; Python calls Rust). A missing
/// declaration is API the binding can never reach.
#[test]
fn every_api_function_is_declared_by_every_binding() {
    let api = api_functions();
    let mut offenders = Vec::new();
    for (lang, files) in shipped_outputs() {
        if matches!(lang, "c" | "cpp" | "swift" | "python") {
            continue;
        }
        let counts = symbol_line_counts(&files);
        let missing: Vec<String> = api
            .iter()
            .filter(|f| canonical_symbol(f).is_none_or(|c| !counts.contains_key(&c)))
            .cloned()
            .collect();
        if !missing.is_empty() {
            offenders.push(summarize_symbols(lang, "API functions are never declared", &missing, api.len()));
        }
    }
    assert_none("API functions missing from a binding's FFI layer", offenders);
}

/// The derives of the borrowed-slice types (`F32VecRef`, `GLuintVecRefMut`,
/// ...). A `VecRef` is `{ptr, len}` pointing at memory the CALLER owns: a
/// binding builds one at the call site from a native array and lets it die
/// there. Its `_delete` is a no-op `drop_in_place` and its `_clone` copies the
/// borrow, so surfacing either as idiomatic API hands user code a way to free
/// or duplicate someone else's buffer. No borrowed-slice type has an api.json
/// function of its own - every symbol on one is a derive - so they only have
/// to be DECLARED, which
/// `every_api_function_is_declared_by_every_binding` enforces.
///
/// `is_api_function` rather than `!is_trait_function`: the latter leaves out
/// `_clone` and `_createDefault`, which are exactly as unsafe to expose here.
fn borrowed_slice_plumbing() -> &'static BTreeSet<String> {
    static PLUMBING: OnceLock<BTreeSet<String>> = OnceLock::new();
    PLUMBING.get_or_init(|| {
        ir().functions
            .iter()
            .filter(|f| !f.kind.is_api_function())
            .filter(|f| {
                ir().find_struct(&f.class_name)
                    .is_some_and(|s| s.category == TypeCategory::VecRef)
            })
            .map(|f| f.c_name.clone())
            .collect()
    })
}

/// The declared capabilities (`_partialEq`, `_cmp`, `_hash`, `_clone`,
/// `_createDefault`, `_toDbgString`) of the API's string type.
///
/// A binding may map `String` to the language's own string, and then that
/// type's equality, ordering, hashing, copy, debug and default ARE those
/// capabilities - answered natively, without an FFI call. Surfacing the C
/// ones beside them is not extra API, it is a second, worse answer to the
/// same question: each allocates and copies the bytes to compare them, and
/// `_hash` returns Rust's `DefaultHasher` value, which is NOT the language's
/// own hash of the same string. Two hashes for one string is a silent-bug
/// generator. `api_functions()` already makes this exact call for unit enums.
///
/// The string's CONSTRUCTORS are not covered: `fromUtf16Be`, `fromCStr` and
/// friends are api.json functions with no native equivalent, and a binding
/// that cannot reach them is genuinely missing API.
fn native_string_capabilities() -> &'static BTreeSet<String> {
    static CAPS: OnceLock<BTreeSet<String>> = OnceLock::new();
    CAPS.get_or_init(|| {
        ir().functions
            .iter()
            .filter(|f| f.kind.is_declared_capability())
            .filter(|f| {
                ir().find_struct(&f.class_name)
                    .is_some_and(|s| s.category == TypeCategory::String)
            })
            .map(|f| f.c_name.clone())
            .collect()
    })
}

/// A variant constructor whose payload is an opaque pointer.
///
/// `OptionX11Visual::Some` carries an `X11Visual`, whose IR target is
/// `*const c_void` - an X server handle the caller got from Xlib. A binding whose idiomatic layer
/// refuses raw pointers on purpose (Crystal says so in its header, Python in
/// `python_unbridgeable`) cannot give it a safe form, and inventing one would
/// hand user code a pointer it cannot validate. The raw FFI layer still
/// declares it, so the capability is there for whoever holds a real Visual.
fn opaque_pointer_variant(c_name: &str) -> bool {
    ir().functions
        .iter()
        .filter(|f| f.kind == FunctionKind::EnumVariantConstructor)
        .filter(|f| f.c_name == c_name)
        .any(|f| {
            f.args.iter().any(|a| {
                ir().find_type_alias(a.type_name.trim()).is_some_and(|alias| {
                    let t = alias.target.trim_start();
                    t.starts_with("*const") || t.starts_with("*mut")
                })
            })
        })
}

/// Symbols no Fortran identifier can spell.
///
/// A Fortran identifier is at most 63 characters. The shortest lossless
/// rendering of `Az<Class>_<method>` drops the separator, so a C symbol of 65
/// characters or more has no legal Fortran name at all and the binding must
/// bind it under a hashed alias. The capability IS reachable that way - the
/// alias is a normal callable - but a probe that counts lines naming the C
/// symbol cannot see it, and papering over that with a comment mentioning the
/// symbol would make the test pass for a reason that is not reachability.
/// One symbol qualifies today:
/// `AzCssStylePerspectiveOriginParseErrorOwned_wrongNumberOfComponents`.
fn unspellable_in_fortran(c_name: &str) -> bool {
    const FORTRAN_IDENT_MAX: usize = 63;
    c_name.len().saturating_sub(1) > FORTRAN_IDENT_MAX
}

/// Go builds every tagged-union variant itself instead of calling the
/// exported constructor: `types.go` writes the discriminant and the payload
/// into a Go struct that mirrors the C layout, and a `const _ = uint(16 -
/// unsafe.Sizeof(...))` assertion next to it fails the build if that layout
/// ever stops matching. That is the whole design of the Go binding - it uses
/// purego and mirrors C types natively rather than paying an FFI call - so
/// `Az<Enum>_<variant>` is unreachable there ON PURPOSE, while every variant
/// remains constructible. The constructor is still DECLARED nowhere and
/// needs none: nothing links against it.
fn go_builds_variants_natively(kind: FunctionKind) -> bool {
    kind == FunctionKind::EnumVariantConstructor
}

/// The derives of an alias that shares its monomorphized type with another
/// alias, minus the one name that carries the impls. (`is_api_function`
/// again: `_clone` and `_createDefault` are impls on the same type too.)
///
/// api.json gives two names to one instantiation in four places
/// (`LayoutGridAutoColumnsValue` and `LayoutGridAutoRowsValue` are both
/// `CssPropertyValue<GridAutoTracks>`). Every other binding emits two distinct
/// C types, but a Rust `pub type` is transparent - the two names ARE one type -
/// so only one set of trait impls can exist; a second is E0119, conflicting
/// implementations. The twin's C symbols are therefore never called from Rust,
/// while the behaviour is fully reachable through the name that carries them.
fn rust_alias_twins() -> &'static BTreeMap<String, Vec<String>> {
    static TWINS: OnceLock<BTreeMap<String, Vec<String>>> = OnceLock::new();
    TWINS.get_or_init(|| {
        let mut by_instantiation: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for a in &ir().type_aliases {
            if a.generic_args.is_empty() {
                continue;
            }
            by_instantiation
                .entry(format!("{}<{}>", a.target, a.generic_args.join(",")))
                .or_default()
                .push(a.name.as_str());
        }
        // Which alias of a group carries the impls is the emitter's choice, so
        // map each symbol to the same method on ALL of its twins and let the
        // caller ask whether any of them is reached.
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for names in by_instantiation.values().filter(|n| n.len() > 1) {
            for f in ir().functions.iter().filter(|f| !f.kind.is_api_function()) {
                if !names.contains(&f.class_name.as_str()) {
                    continue;
                }
                let suffix = f.c_name.trim_start_matches(&format!("Az{}", f.class_name));
                let siblings = names.iter().map(|n| format!("Az{n}{suffix}")).collect();
                out.insert(f.c_name.clone(), siblings);
            }
        }
        out
    })
}

/// Every API function is reachable from each binding's idiomatic API, not
/// just declared: it appears on at least one line besides its declaration
/// (C++ and Swift declare nothing, so on one line). This is the silent-skip
/// class - a method, derive (`_hash`, `_partialCmp`, ...) or variant
/// constructor the binding declares and then never wraps.
///
/// KNOWN BLIND SPOT, read the numbers with it in mind: this counts LINES THAT
/// NAME THE SYMBOL, not calls. A binding whose FFI layer renames what it
/// imports - OCaml bound `AzApp_create` as `ffi_az_app_create`, which
/// `canonical_symbol` cannot map back - scores zero for its whole idiomatic
/// layer even where every function is wrapped, which is why OCaml once looked
/// like the worst binding of the 19. The probe cannot be made exact without a
/// per-language call graph; a binding that spells the C symbol it calls is
/// also the one whose link errors are traceable, so the proxy is the rule.
#[test]
fn every_api_function_is_reachable_from_the_idiomatic_api() {
    let api = api_functions();
    let mut offenders = Vec::new();
    for (lang, files) in shipped_outputs() {
        let needed = match lang {
            "c" | "python" => continue, // C is the FFI; Python has its own probe.
            "cpp" | "swift" => 1,
            _ => 2,
        };
        let counts = symbol_line_counts(&files);
        // Rust's drop glue drops a value's fields: only the types that own
        // memory directly carry a `Drop` calling their `_delete`, so an
        // uncalled `_delete` is not a leak there (it is in C++ or Zig).
        let delete_fns: BTreeSet<&str> = ir()
            .functions
            .iter()
            .filter(|f| f.kind == FunctionKind::Delete)
            .map(|f| f.c_name.as_str())
            .collect();
        let missing: Vec<String> = api
            .iter()
            .filter(|f| !(lang == "rust" && delete_fns.contains(f.as_str())))
            .filter(|f| {
                // An alias twin counts as reached when the name that carries
                // the shared impls is reached.
                lang != "rust"
                    || rust_alias_twins().get(f.as_str()).is_none_or(|twins| {
                        !twins.iter().any(|t| {
                            canonical_symbol(t).and_then(|c| counts.get(&c)).copied().unwrap_or(0)
                                >= needed
                        })
                    })
            })
            .filter(|f| {
                lang != "go"
                    || !function_kinds()
                        .get(f.as_str())
                        .is_some_and(|(k, _)| go_builds_variants_natively(*k))
            })
            .filter(|f| !(lang == "fortran" && unspellable_in_fortran(f)))
            .filter(|f| !native_string_capabilities().contains(f.as_str()))
            .filter(|f| !opaque_pointer_variant(f))
            .filter(|f| !borrowed_slice_plumbing().contains(f.as_str()))
            .filter(|f| {
                canonical_symbol(f)
                    .and_then(|c| counts.get(&c).copied())
                    .unwrap_or(0)
                    < needed
            })
            .cloned()
            .collect();
        if !missing.is_empty() {
            offenders.push(summarize_symbols(
                lang,
                "API functions are never called by the idiomatic API",
                &missing,
                api.len(),
            ));
        }
    }
    assert_none("API functions unreachable from a binding's idiomatic API", offenders);
}

/// Classes Python deliberately does not give a `#[pyclass]`, because the
/// value already IS a Python object.
///
/// * a borrowed slice (`VecRef`/`VecRefMut`) is `{ptr, len}` over memory the
///   caller owns - a pyclass over one is a dangling pointer with a `__del__`;
/// * an Option, a Vec, a slice and a Result are `None` or the value, a list
///   (`bytes` for `U8Vec`), and a raised exception: the emitter decides it
///   by the shape of the class, and so does this test;
/// * the rest map onto a builtin: `String` is `str`, `RefAny` is the Python
///   object itself, and their methods are the builtin's own;
/// * `InstantPtr` carries its own clone/destructor function pointers around
///   an opaque `*const c_void`, and `StringMenuItem` is the recursive knot of
///   the menu tree - neither has a Python shape at all.
fn python_has_no_class(class: &str) -> bool {
    if ir()
        .find_struct(class)
        .is_some_and(|s| s.category == TypeCategory::VecRef)
    {
        return true;
    }
    if super::lang_python::is_native_collection(class, ir()) {
        return true;
    }
    // allow-api-name: the classes whose Python form is a builtin. There is no
    // IR property for "this one is a `str`"; the emitter keeps the same list.
    matches!(class, "String" | "RefAny" | "InstantPtr" | "StringMenuItem")
}

/// Why Python cannot expose this function, or `None` if it must.
///
/// Each reason is a property of the SIGNATURE, not a list of names:
///
/// * a raw pointer argument or return - a Python object has no address the
///   callee may keep, and every `*Vec.copy_from_ptr` (124 of them) has
///   `create` / `from_item` / `with_capacity` beside it;
/// * a borrowed slice the callee writes through (`VecRefMut`) - a Python list
///   is not a contiguous typed buffer, so an honest bridge takes a length and
///   returns a list, which is a different method;
/// * a bare C function pointer with no wrapper to store a Python callable in;
/// * building or unwrapping a callback wrapper: the Python API takes the
///   callable itself everywhere, so a wrapper object has nowhere to go.
fn python_unbridgeable(f: &FunctionDef) -> Option<&'static str> {
    let is_borrowed_slice = |t: &str| {
        ir().find_struct(t.trim())
            .is_some_and(|s| s.category == TypeCategory::VecRef)
    };
    // An `OptionU8VecRef` is a borrow behind a tag: Python would have to keep
    // the buffer alive for a value that may not be there.
    let wraps_borrowed_slice = |t: &str| {
        ir().find_enum(t.trim()).is_some_and(|e| {
            e.variants.iter().any(|v| match &v.kind {
                EnumVariantKind::Tuple(types) => types.iter().any(|(ty, _)| is_borrowed_slice(ty)),
                _ => false,
            })
        })
    };
    let raw_pointer = |t: &str| t.contains("*const") || t.contains("*mut");
    let fn_pointer = |t: &str| ir().callback_typedefs.iter().any(|c| c.name == t.trim());

    // An Option, a Vec, a slice or a Result crosses as a plain value, which needs
    // everything it holds to have a Python value. A payload that has none (a raw
    // pointer, a bare callback) is a property of the signature, like a raw pointer.
    if let Some(reason) = super::lang_python::collection_blocks_signature(f, ir()) {
        return Some(reason);
    }
    for a in &f.args {
        if matches!(a.ref_kind, ArgRefKind::Ptr | ArgRefKind::PtrMut) || raw_pointer(&a.type_name) {
            return Some("takes a raw pointer");
        }
        if wraps_borrowed_slice(&a.type_name) {
            return Some("takes an optional borrowed slice");
        }
        if is_borrowed_slice(&a.type_name) {
            // A slice of primitives, or of a repr(transparent) class, is
            // bridged by lending a Python buffer for the call. One whose
            // element the IR cannot even name (`RefstrVecRef` - borrowed
            // strings inside a borrowed slice) is two levels of lent memory.
            if a.type_name.contains("Mut") {
                return Some("writes through a borrowed slice");
            }
            if ir().vecref_element(a.type_name.trim()).is_none() {
                return Some("takes a borrowed slice of borrowed values");
            }
        }
        if fn_pointer(&a.type_name) {
            return Some("takes a bare C function pointer");
        }
    }
    if let Some(ret) = &f.return_type {
        if raw_pointer(ret) {
            return Some("returns a raw pointer");
        }
        if is_borrowed_slice(ret) || wraps_borrowed_slice(ret) {
            return Some("returns a borrowed slice");
        }
    }
    // `Callback.create` / `.to_core`: a wrapper object Python has no use for.
    if ir()
        .find_struct(&f.class_name)
        .is_some_and(|s| s.callback_wrapper_info.is_some())
    {
        return Some("builds or unwraps a callback wrapper");
    }
    None
}

/// Python calls the Rust API directly, not the C symbols: every API class
/// with a Python class must expose every one of its API methods.
#[test]
fn python_exposes_every_method_of_every_class() {
    let py = generated("python_api.rs");
    let mut methods: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in py.lines() {
        if let Some(rest) = line.strip_prefix("impl Az") {
            current = rest.split(|c: char| !c.is_ascii_alphanumeric()).next().map(str::to_string);
        } else if line == "}" {
            current = None;
        } else if let (Some(c), Some(rest)) = (&current, line.trim_start().strip_prefix("fn ")) {
            let name: String = rest.chars().take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_').collect();
            methods.entry(c.clone()).or_default().insert(name);
        }
    }
    let mut missing_classes = Vec::new();
    let mut missing = Vec::new();
    let mut total = 0;
    for f in &ir().functions {
        if f.kind.is_trait_function() || f.kind == FunctionKind::EnumVariantConstructor {
            continue;
        }
        if python_has_no_class(&f.class_name) || python_unbridgeable(f).is_some() {
            continue;
        }
        total += 1;
        match methods.get(&f.class_name) {
            None => missing_classes.push(f.class_name.clone()),
            Some(m) if !m.contains(&f.method_name) => {
                missing.push(format!("{}.{}", f.class_name, f.method_name))
            }
            _ => {}
        }
    }
    missing_classes.sort();
    missing_classes.dedup();
    let mut offenders = Vec::new();
    if !missing_classes.is_empty() {
        let classes_total = ir().functions.iter().map(|f| f.class_name.as_str()).collect::<BTreeSet<_>>().len();
        offenders.push(summarize("python", "API classes have no Python class", &missing_classes, classes_total));
    }
    if !missing.is_empty() {
        offenders.push(summarize("python", "API methods are not exposed", &missing, total));
    }
    assert_none("Python binding coverage", offenders);
}

/// Every api.json constant reaches every binding (S18), spelled as the
/// language requires (Haskell identifiers must start lowercase).
#[test]
fn every_constant_reaches_every_binding() {
    let mut offenders = Vec::new();
    for (lang, files) in shipped_outputs() {
        let text: String = files.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
        let spelled: Vec<(String, String)> = ir()
            .constants
            .iter()
            .filter_map(|c| {
                let (class, name) = c.name.split_once('_')?;
                let spelled = match lang {
                    // An OCaml value name must start lowercase: `accum_alpha_bits`.
                    "ocaml" => name.to_ascii_lowercase(),
                    "haskell" => {
                        let camel: String = name
                            .split('_')
                            .map(|w| {
                                let w = w.to_ascii_lowercase();
                                let mut ch = w.chars();
                                ch.next().map(|f| f.to_ascii_uppercase().to_string() + ch.as_str()).unwrap_or_default()
                            })
                            .collect();
                        lower_first(&format!("{class}{camel}"))
                    }
                    _ => name.to_string(),
                };
                Some((c.name.clone(), spelled))
            })
            .collect();
        let wanted: BTreeSet<&str> = spelled.iter().map(|(_, s)| s.as_str()).collect();
        let found = words_found(&text, &wanted);
        // A name not found as a word (or a word's end) may still sit inside a longer one.
        let missing: Vec<String> = spelled
            .iter()
            .filter(|(_, s)| !found.contains(s.as_str()) && !text.contains(s.as_str()))
            .map(|(name, _)| name.clone())
            .collect();
        if !missing.is_empty() {
            offenders.push(summarize(lang, "constants are missing", &missing, ir().constants.len()));
        }
    }
    assert_none("api.json constants missing from bindings", offenders);
}

/// Which of `wanted` occur in `text` as a word or as the end of a word after an underscore
/// (`AzGlContext_ACCUM` holds `ACCUM`), in one pass over the text: a search per name reads
/// the whole output once per constant, some 1400 times 400 MB.
fn words_found<'a>(text: &str, wanted: &BTreeSet<&'a str>) -> BTreeSet<&'a str> {
    let wanted: std::collections::HashSet<&'a str> = wanted.iter().copied().collect();
    let mut found = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        // Word bounds are ASCII bytes, so the slice is whole characters.
        let mut rest = &text[start..i];
        loop {
            if let Some(w) = wanted.get(rest) {
                found.insert(*w);
            }
            match rest.find('_') {
                Some(at) => rest = &rest[at + 1..],
                None => break,
            }
        }
    }
    found
}

/// No generated binding carries a placeholder instead of API: a
/// `SKIPPED` marker is an item the emitter silently gave up on, an
/// "ABI-completeness stub" a callback trampoline that returns the default
/// instead of calling the application.
#[test]
fn generated_code_has_no_skipped_placeholders() {
    let mut offenders = Vec::new();
    for (lang, files) in shipped_outputs() {
        let hits: Vec<String> = files
            .iter()
            .flat_map(|(path, text)| {
                text.lines()
                    .enumerate()
                    .filter(|(_, l)| l.contains("SKIPPED") || l.contains("ABI-completeness stub"))
                    .map(move |(n, l)| format!("{path}:{}: {}", n + 1, l.trim()))
            })
            .collect();
        if !hits.is_empty() {
            offenders.push(summarize(lang, "SKIPPED placeholders", &hits, hits.len()));
        }
    }
    assert_none("SKIPPED placeholders in generated bindings", offenders);
}

/// Splits `text` at every line that opens a type definition matching `open`
/// (the returned name), so each chunk holds one class body.
fn class_chunks<'a>(text: &'a str, open: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = open(line) {
            out.push((name, String::new()));
        }
        if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

/// A class that defines value equality (its `equals` calls the C
/// `_partialEq`) also defines a hash that agrees with it: equal values must
/// hash equal, so the hash must be derived from the value - the C `_hash`, the
/// debug string, or a constant. Hashing the handle's address
/// (`ptr.hashCode()`, an identity hash) breaks every hash map and set.
#[test]
fn equality_is_always_paired_with_a_consistent_hash() {
    type Opener = fn(&str) -> Option<String>;
    let java: Opener = |l| {
        let t = l.trim_start();
        (t.starts_with("public ") && t.contains(" class ")).then(|| t.to_string())
    };
    let kotlin: Opener = |l| {
        let t = l.trim_start();
        let t2 = t.trim_start_matches("public ").trim_start_matches("open ").trim_start_matches("data ");
        (t2.starts_with("class ")).then(|| t.to_string())
    };
    let csharp: Opener = |l| {
        let t = l.trim_start();
        (t.starts_with("public ") && (t.contains(" class ") || t.contains(" struct "))).then(|| t.to_string())
    };
    let ruby: Opener = |l| l.trim_start().starts_with("class ").then(|| l.trim().to_string());
    // (language, class opener, equality marker, hash marker)
    let rules: [(&str, Opener, &str, &str); 4] = [
        ("java", java, "boolean equals(", "int hashCode()"),
        ("kotlin", kotlin, "override fun equals(", "override fun hashCode()"),
        ("csharp", csharp, "override bool Equals(", "override int GetHashCode()"),
        // `def hash\n`, not `def hash`: a field setter `def hash=(value)`
        // (MonitorId has a `hash` field) is not the hash method.
        ("ruby", ruby, "def ==(", "def hash\n"),
    ];
    // The hash body: from its marker to the first blank line (every generated
    // member is separated by one).
    let body_of = |text: &str, marker: &str| -> Option<String> {
        let p = text.find(marker)?;
        let rest = &text[p..];
        Some(rest.split("\n\n").next().unwrap_or(rest).to_string())
    };
    let lower = |x: &str| x.to_ascii_lowercase().replace('_', "");
    let value_based = |h: &str| {
        let l = lower(h);
        l.contains("hash(") && !l.contains("address.hash") && !l.contains("ptr.hashcode")
            || l.contains("todbgstring(")
            || h.lines().any(|l| {
                let t = l.trim().trim_end_matches(';').trim_end_matches('}').trim();
                // A constant: its own line, or an expression body
                // (`fun hashCode(): Int = 0`, `GetHashCode() => 0;`).
                matches!(t, "return 0" | "0" | "= 0" | "=> 0" | "return 1")
                    || t.ends_with(" = 0")
                    || t.ends_with("=> 0")
            })
    };
    let outputs = shipped_outputs();
    let mut offenders = Vec::new();
    for (lang, open, eq, hash) in rules {
        let Some(files) = outputs.get(lang) else { continue };
        let mut bad = Vec::new();
        let mut total = 0;
        for (path, text) in files {
            for (class, body) in class_chunks(text, &open) {
                let Some(eq_body) = body_of(&body, eq) else { continue };
                if !lower(&eq_body).contains("partialeq(") {
                    continue; // not value equality (not routed through the C `_partialEq`)
                }
                total += 1;
                match body_of(&body, hash) {
                    None => bad.push(format!("{path}: `{class}` has value equality but no hash")),
                    Some(h) if !value_based(&h) => bad.push(format!(
                        "{path}: `{class}` hashes the handle, not the value: {}",
                        h.lines().nth(1).unwrap_or("").trim()
                    )),
                    _ => {}
                }
            }
        }
        if !bad.is_empty() {
            offenders.push(summarize(lang, "classes break the equals/hash contract", &bad, total));
        }
    }
    assert_none("equality without a consistent hash", offenders);
}

/// The binding never frees a value twice on its own: C++ must not expose a raw
/// `delete_()` next to the destructor that frees the value too, and an owning
/// Fortran wrapper that is FINALIZED (`final ::`) needs a defined
/// `assignment(=)` - intrinsic assignment would copy the handle, and both
/// copies would be finalized. The Fortran binding finalizes nothing: a value
/// is freed by an explicit `%delete()`, which clears `owned` (so a second
/// `delete` of the same variable is a no-op).
#[test]
fn copies_of_owning_values_are_never_freed_twice() {
    let outputs = shipped_outputs();
    let mut offenders = Vec::new();
    if let Some(files) = outputs.get("cpp") {
        for (path, text) in files {
            let n = text.matches("void delete_()").count();
            if n > 0 {
                offenders.push(format!("[cpp] {path}: {n} public `delete_()` methods (the destructor frees the value too)"));
            }
        }
    }
    if let Some(files) = outputs.get("fortran") {
        // A finalized owning wrapper without a defined `assignment(=)`: `b = a`
        // copies the handle and the flag, and both are finalized.
        let mut bad = Vec::new();
        let mut total = 0;
        let mut bound_destructors = 0;
        for (path, text) in files {
            let lower = text.to_ascii_lowercase();
            for chunk in lower.split("\n  type ::").skip(1) {
                let body = chunk.split("end type").next().unwrap_or("");
                if body.contains(":: owned") && body.contains("final ::") {
                    total += 1;
                    if !body.contains("assignment(=)") {
                        bad.push(format!("{path}: {}", body.lines().next().unwrap_or("").trim()));
                    }
                }
            }
            // `delete` must clear the flag, or deleting a variable twice frees twice.
            // The destructors are the subroutines bound as `procedure :: delete
            // => <name>` - not every name ending in `_delete`
            // (`message_list_with_on_delete` sets an on-delete callback).
            let destructors: Vec<&str> = lower
                .lines()
                .filter_map(|l| l.trim().strip_prefix("procedure :: delete =>"))
                .map(str::trim)
                .collect();
            bound_destructors += destructors.len();
            for chunk in lower.split("\n  subroutine ").skip(1) {
                let body = chunk.split("end subroutine").next().unwrap_or("");
                let name = body.split('(').next().unwrap_or("").trim();
                if destructors.contains(&name) && body.contains("%owned") && !body.contains("%owned = .false.") {
                    bad.push(format!("{path}: {name} leaves `owned` set"));
                }
            }
        }
        // Not vacuous: the owning wrappers bind their destructors.
        assert!(
            total == 0 || bound_destructors > 0,
            "{total} owning Fortran wrappers but no `procedure :: delete =>` binding found - the \
             destructor check would prove nothing"
        );
        if !bad.is_empty() {
            offenders.push(summarize("fortran", "owning wrappers freed twice", &bad, total));
        }
    }
    assert_none("double frees through copies", offenders);
}

/// Every generated package manifest carries the API version (ir.rs: "MUST use
/// `api_version`"), never a hard-coded one.
#[test]
fn package_versions_are_the_api_version() {
    let v = &ir().api_version;
    assert!(!v.is_empty(), "IR has no api_version");
    let mut offenders = Vec::new();
    // (file, relative to target/codegen or - `examples/...` - the repo, field
    // start, field end). The Kotlin build script's own `version` is the
    // hello-world APP's; the binding it pins is `azul.version`.
    let checks: [(&str, &str, &str); 4] = [
        ("Azul.csproj", "<Version>", "</Version>"),
        ("kotlin/build.gradle.kts", "(findProperty(\"azul.version\") as String?) ?: \"", "\""),
        ("node/package.json", "\"version\": \"", "\""),
        ("examples/kotlin/pom.xml", "<azul.version>", "</azul.version>"),
    ];
    for (file, open, close) in checks {
        let text = match file.strip_prefix("examples/") {
            Some(_) => std::fs::read_to_string(repo_root().join(file))
                .unwrap_or_else(|e| panic!("{file}: {e}")),
            None => generated(file),
        };
        match text.find(open).map(|p| &text[p + open.len()..]).and_then(|r| r.find(close).map(|q| &r[..q])) {
            Some(found) if found == v => {}
            Some(found) => offenders.push(format!("{file}: version `{found}`, api.json says `{v}`")),
            None => offenders.push(format!("{file}: no `{open}` version field")),
        }
    }
    assert_none("package versions", offenders);
}

/// No two inherent methods of the same Rust type share a name in the
/// generated Rust API. Aliases of one monomorph (`LayoutGridAutoColumnsValue`
/// and `LayoutGridAutoRowsValue`, both `CssPropertyValue<GridAutoTracks>`) are
/// ONE Rust type, so their inherent `impl` blocks meet.
#[test]
fn generated_rust_has_no_colliding_inherent_methods() {
    let mut offenders = Vec::new();
    for file in ["dll_api_internal.rs", "dll_api_external.rs"] {
        let text = generated(file);
        let mut alias: BTreeMap<String, String> = BTreeMap::new();
        for line in text.lines() {
            if let Some(rest) = line.trim_start().strip_prefix("pub type ") {
                if let Some((name, rhs)) = rest.split_once(" = ") {
                    alias.insert(name.trim().to_string(), rhs.trim_end_matches(';').trim().to_string());
                }
            }
        }
        let canon = |mut t: String| {
            for _ in 0..8 {
                match alias.get(&t) {
                    Some(r) if r != &t => t = r.clone(),
                    _ => break,
                }
            }
            t
        };
        let mut methods: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
        let mut current: Option<String> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("impl ") {
                if !rest.contains(" for ") {
                    current = rest.strip_suffix(" {").map(|t| t.trim().to_string());
                }
            } else if line == "}" {
                current = None;
            } else if let (Some(ty), Some(rest)) = (&current, line.trim_start().strip_prefix("pub fn ")) {
                // `r#type` is a raw identifier, not `r`.
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '#')
                    .collect();
                methods.entry(canon(ty.clone())).or_default().entry(name).or_default().push(ty.clone());
            }
        }
        for (ty, by_name) in methods {
            for (name, owners) in by_name {
                if owners.len() > 1 {
                    offenders.push(format!("{file}: `{ty}::{name}` defined {} times (via {})", owners.len(), owners.join(", ")));
                }
            }
        }
    }
    assert_none("colliding inherent methods in generated Rust", offenders);
}

/// Every public Vec, Option or Result field of a wrapped struct that can cross is reachable from
/// Python: a getter when the value can go out, a setter when it can come in.
///
/// `generate_field_accessors` once gated non-primitive fields on `!is_direct_ffi_type`, so each Vec
/// field fell through to no accessor at all and was silently absent from the Python class
/// (`ComponentLibrary.components`, `Dom.children`, ~115 more). The collections now cross as plain
/// values, and this test keeps that fix: a field the generator can hand over has its accessor.
///
/// A Result field has no setter: nothing comes back in as a Result.
#[test]
fn every_collection_field_that_can_cross_has_a_python_accessor() {
    let py = generated("python_api.rs");
    let ir = ir();

    // The classes the generator actually emitted, so a type skipped for an
    // unrelated reason cannot fail this test.
    let emitted: BTreeSet<String> = py
        .lines()
        .filter_map(|l| l.trim().strip_prefix("#[pyclass(name = \""))
        .filter_map(|l| l.split('"').next())
        .map(str::to_string)
        .collect();

    let mut missing = Vec::new();
    let mut checked = 0;
    for s in &ir.structs {
        if !emitted.contains(&s.name) {
            continue;
        }
        // The accessors of ONE class: everything between its `impl` line and
        // the closing brace at column 0.
        let Some(start) = py.find(&format!("\nimpl Az{} {{\n", s.name)) else {
            continue;
        };
        let body = &py[start..];
        let end = body.find("\n}\n").unwrap_or(body.len());
        let body = &body[..end];

        for f in &s.fields {
            if !f.is_public || f.ref_kind != crate::codegen::v2::ir::FieldRefKind::Owned {
                continue;
            }
            let t = f.type_name.as_str();
            if !super::lang_python::is_native_collection(t, ir) {
                continue;
            }
            let (out, back) = super::lang_python::collection_crossing(t, ir);
            // A field named like a method keeps the method; the accessor is skipped on purpose.
            if body.contains(&format!("fn {}(", f.name)) {
                continue;
            }
            checked += 1;
            let clone = ir.find_struct(t).map(|d| d.traits.is_clone)
                .or_else(|| ir.find_enum(t).map(|d| d.traits.is_clone))
                .unwrap_or(false);
            if out && clone && !body.contains(&format!("#[getter({})]", f.name)) {
                missing.push(format!("{}.{}: {} (getter)", s.name, f.name, t));
            }
            if back && !body.contains(&format!("#[setter({})]", f.name)) {
                missing.push(format!("{}.{}: {} (setter)", s.name, f.name, t));
            }
        }
    }

    assert!(checked > 100, "only {checked} collection fields were checked");
    assert!(
        missing.is_empty(),
        "{} collection field(s) are unreachable from Python - `generate_field_accessors` emitted \
         no accessor:\n  {}",
        missing.len(),
        missing.join("\n  ")
    );
}

// ============================================================================
// Union payload padding in the bindings
// ============================================================================

/// A binding that declares azul.h's per-variant union records itself
/// (`{ tag; payload }` per variant, laid out by its host's C-alignment
/// rules): where its output is, and how it spells (a) the start of the
/// record of variant `v` of union `u` and (b) a padding member of `n` bytes
/// right after the tag.
struct VariantRecords {
    lang: &'static str,
    files: fn() -> Vec<(String, String)>,
    record: fn(&str, &str) -> String,
    padding: fn(usize) -> String,
}

/// Every binding with its own per-variant records. The ones not listed do
/// not need the padding: Pascal (variant records), FreeBASIC, Ruby and Ada
/// (tag + union of tag-less payloads) already put the payload at the
/// largest alignment; C++, Swift, Lua, PHP and Haskell read azul.h's
/// layout; Fortran, COBOL, Perl, Red, VB6, ALGOL 68 and Python never read a
/// payload at an offset; OCaml's one payload read takes `payload_offset`
/// itself (lang_ocaml/types.rs).
fn variant_record_bindings() -> Vec<VariantRecords> {
    fn one(rel: &str) -> Vec<(String, String)> {
        vec![(rel.to_string(), generated(rel))]
    }
    vec![
        VariantRecords {
            lang: "go",
            files: || generated_tree("go", &["go"]),
            record: |u, v| format!("type Az{u}_Variant_{v} struct {{"),
            padding: |n| format!("_ [{n}]byte"),
        },
        VariantRecords {
            lang: "node",
            files: || one("node/azul.js"),
            record: |u, v| format!("azulFFI.struct('Az{u}Variant_{v}', {{"),
            padding: |n| format!("_pad0_{}: 'uint8_t',", n - 1),
        },
        VariantRecords {
            lang: "crystal",
            files: || one("azul.cr"),
            record: |u, v| format!("struct Az{u}Variant_{v}\n"),
            padding: |n| format!("_pad0 : UInt8[{n}]"),
        },
        VariantRecords {
            lang: "odin",
            files: || one("azul.odin"),
            record: |u, v| format!("Az{u}Variant_{v} :: struct {{"),
            padding: |n| format!("_pad0: [{n}]u8,"),
        },
        VariantRecords {
            lang: "v",
            files: || one("azul.v"),
            record: |u, v| format!("pub struct Az{u}Variant_{v} {{"),
            padding: |n| format!("pad0 [{n}]u8"),
        },
        VariantRecords {
            lang: "racket",
            files: || one("azul.rkt"),
            record: |u, v| format!("(define-cstruct _Az{u}_Variant_{v}\n"),
            padding: |n| format!("[pad0 (_array _uint8 {n})]"),
        },
        VariantRecords {
            lang: "java",
            files: || generated_tree("java", &["java"]),
            record: |u, v| format!("class Az{u}Variant_{v} extends Structure {{"),
            padding: |n| format!("public byte[] _pad0 = new byte[{n}];"),
        },
        VariantRecords {
            lang: "kotlin",
            files: || one("kotlin/Azul.kt"),
            record: |u, v| format!("open class Az{u}Variant_{v} : Structure() {{"),
            padding: |n| format!("@JvmField var _pad0: ByteArray = ByteArray({n})"),
        },
        VariantRecords {
            lang: "csharp",
            files: || one("Azul.cs"),
            record: |u, v| format!("public struct Az{u}Variant_{v}\n"),
            padding: |n| format!("public byte _pad0_{};", n - 1),
        },
        VariantRecords {
            lang: "d",
            files: || one("azul.d"),
            record: |u, v| format!("struct Az{u}Variant_{v}\n"),
            padding: |n| format!("ubyte[{n}] _pad0;"),
        },
        VariantRecords {
            lang: "zig",
            files: || one("azul.zig"),
            record: |u, v| format!("pub const Az{u}Variant_{v} = extern struct {{"),
            padding: |n| format!("_pad0: [{n}]u8"),
        },
        VariantRecords {
            lang: "nim",
            files: || one("azul.nim"),
            record: |u, v| format!("Az{u}Variant_{v}* {{.bycopy.}} = object"),
            padding: |n| format!("pad0*: array[{n}, uint8]"),
        },
        VariantRecords {
            lang: "julia",
            files: || one("azul.jl"),
            record: |u, v| format!("struct Az{u}Variant_{v}\n"),
            padding: |n| format!("_pad0::NTuple{{{n},UInt8}}"),
        },
        VariantRecords {
            lang: "smalltalk",
            files: || one("Azul.st"),
            record: |u, v| format!("Az{u}Variant_{v} class >> fieldsDesc ["),
            padding: |n| format!("uint8 _pad0_{};", n - 1),
        },
        VariantRecords {
            lang: "lisp",
            files: || one("azul.lisp"),
            record: |u, v| {
                format!(
                    "(defcstruct {}-variant-{}\n",
                    super::lang_lisp::to_kebab_case(u),
                    super::lang_lisp::ident_to_kebab(v)
                )
            },
            padding: |n| format!("(pad0 :uint8 :count {n})"),
        },
    ]
}

/// X3, the bindings half: every binding that declares azul.h's per-variant
/// union records itself carries the padding azul.h has - from the same
/// `c_layout::union_payload_layout` - so a payload sits where Rust puts it
/// (`a_union_variant_payload_starts_where_rust_puts_it` pins azul.h). B2
/// found Go's builders, koffi unions, Crystal variant classes and Odin/V
/// raw unions reading the wrong bytes; every other binding of this shape
/// had the same records. Checked for every padded variant of every union.
#[test]
fn every_binding_pads_a_union_variant_payload_like_azul_h() {
    let mut padded: Vec<(String, String, usize)> = Vec::new();
    for u in every_tagged_union() {
        if let Some(l) = super::c_layout::union_payload_layout(&u.name, ir()) {
            for (v, n) in l.padded_variants() {
                padded.push((u.name.clone(), v.to_string(), n));
            }
        }
    }
    assert!(!padded.is_empty(), "no union variant needs padding: the rule or the IR changed");
    let mut offenders = Vec::new();
    for b in variant_record_bindings() {
        let text: String = (b.files)()
            .into_iter()
            .map(|(_, t)| t)
            .collect::<Vec<_>>()
            .join("\n");
        let mut declared = 0usize;
        let mut missing = Vec::new();
        for (u, v, n) in &padded {
            let Some(start) = text.find(&(b.record)(u, v)) else {
                continue; // this binding does not declare that union
            };
            declared += 1;
            let rest = &text[start..];
            // Everything between the record's start and its first payload
            // member (`payload`, `Payload`) is the tag and its padding.
            let head = &rest[..rest.find("ayload").unwrap_or(rest.len())];
            if !head.contains(&(b.padding)(*n)) {
                missing.push(format!("{u}::{v} ({n} bytes)"));
            }
        }
        if declared == 0 {
            offenders.push(format!(
                "[{}] declares none of the {} padded variant records this test looks for: \
                 update its spelling in variant_record_bindings",
                b.lang,
                padded.len()
            ));
        } else if !missing.is_empty() {
            offenders.push(summarize(
                b.lang,
                "variant records without azul.h's payload padding",
                &missing,
                declared,
            ));
        }
    }
    assert_none("union variant records laid out unlike Rust", offenders);
}

/// Every Vec of the Rust bindings that converts from a `Vec<T>` also has the
/// inherent `from_vec` that azul's own crates have (`impl_vec!`): app code is
/// written against both sides, and on 2026-10-01 six apps written against the
/// internal API called `StringVec::from_vec` / `DomVec::from_vec`, which the
/// bindings lacked.
#[test]
fn every_rust_binding_vec_has_from_vec() {
    let outputs = shipped_outputs();
    let mut offenders = Vec::new();
    let mut checked = 0;
    for (path, text) in outputs.get("rust").map(|v| v.as_slice()).unwrap_or(&[]) {
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("impl From<alloc::vec::Vec<") else { continue };
            let Some((_, ty)) = rest.split_once(">> for ") else { continue };
            let ty = ty.trim_end_matches(" {").trim();
            checked += 1;
            let wanted = format!("impl {ty} {{\n    pub fn from_vec(");
            if !text.contains(&wanted) {
                offenders.push(format!("{path}: {ty}"));
            }
        }
    }
    assert!(checked > 50, "found only {checked} Vec conversions - the pattern broke");
    assert!(offenders.is_empty(), "Vecs without from_vec: {offenders:?}");
}

/// The Rust bindings' `String` has the `const fn from_const_str` that azul's
/// own `AzString` has (`css/src/corety.rs`): the apps define every CSS class /
/// id name ONCE as `const X: AzString = AzString::from_const_str("__azmail_x")`
/// (user ruling 2026-10-02), and a link-dynamic app is written against the
/// bindings, which had only the runtime `From<&str>` copy. The string is
/// `'static`, so the vec it wraps must never be freed (`NoDestructor`).
#[test]
fn the_rust_bindings_string_has_a_const_constructor_for_static_names() {
    let outputs = shipped_outputs();
    let mut defining = 0;
    let mut offenders = Vec::new();
    for (path, text) in outputs.get("rust").map(|v| v.as_slice()).unwrap_or(&[]) {
        if !text.contains("pub struct AzString {") {
            continue;
        }
        defining += 1;
        let Some(at) = text.find("pub const fn from_const_str(s: &'static str) -> Self {") else {
            offenders.push(format!("{path}: no `pub const fn from_const_str(s: &'static str)`"));
            continue;
        };
        let body: String = text[at..].lines().take(14).collect::<Vec<_>>().join("\n");
        if !body.contains("NoDestructor") {
            offenders.push(format!("{path}: from_const_str does not wrap a NoDestructor vec:\n{body}"));
        }
    }
    assert!(defining > 0, "no Rust binding defines `pub struct AzString {{` - the pattern broke");
    assert!(offenders.is_empty(), "{}", offenders.join("\n"));
}

/// The Node binding names `koffi` only inside `loadNodeKoffi`, where `require('koffi')` declares it.
/// The Vec iterators called `koffi.decode` inside the wrapper classes, where the name does not exist,
/// so every `for (const x of vec)` threw a ReferenceError. The wrappers reach the loaded runtime
/// through `azulFFI`, whose `readArray` stands for that call on every runtime.
#[test]
fn the_node_wrappers_reach_koffi_only_through_the_runtime_object() {
    let text = generated("node/azul.js");
    let mut offenders = Vec::new();
    let mut in_loader = false;
    for (n, line) in text.lines().enumerate() {
        if line.starts_with("function loadNodeKoffi()") {
            in_loader = true;
            continue;
        }
        if in_loader {
            in_loader = line != "}";
            continue;
        }
        let code = line.trim_start();
        if code.starts_with("//") || code.starts_with('*') || code.starts_with("/*") {
            continue;
        }
        for (at, _) in line.match_indices("koffi.") {
            let before = line[..at].chars().next_back();
            let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\'' | '"' | '-' | '/');
            if !before.is_some_and(is_name) {
                offenders.push(format!("azul.js:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert_none("node/azul.js", offenders);
    assert!(text.contains("readArray(p, typeName, len)"), "the runtimes of the Node binding have no readArray");
}

/// A Vec of wrapped classes has a list of handles in the Haskell binding: `Azul.<Vec>.toList` gives
/// the items as handles that own a copy each. Before, `<vec>ToList` existed only in the chunk modules
/// of `Azul.Types`, which `Azul` does not re-export, and gave raw records no getter takes.
#[test]
fn a_haskell_vec_of_wrapped_items_has_a_list_of_handles() {
    let files = generated_tree("haskell", &["hs"]);
    let all: String = files.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>().join("\n");
    assert!(
        all.contains("storageObjectInfoVecToList :: StorageObjectInfoVec -> IO [StorageObjectInfo]"),
        "no handle-level list for StorageObjectInfoVec in the Haskell binding"
    );
    let class_module = files
        .iter()
        .find(|(path, _)| path.ends_with("/Azul/StorageObjectInfoVec.hs"))
        .unwrap_or_else(|| panic!("no module Azul.StorageObjectInfoVec among {} Haskell files", files.len()));
    assert!(class_module.1.contains("toList = I.storageObjectInfoVecToList"), "{}", class_module.1);
}
