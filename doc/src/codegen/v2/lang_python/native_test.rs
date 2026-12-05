//! The Option, Vec, slice and Result classes of the Python binding are plain Python values, not
//! pyclasses. These tests read what the generator writes for them.

use std::collections::BTreeSet;

use super::*;
use crate::codegen::v2::bug_classes::ir;

/// The whole generated binding. Writing it takes seconds, so one test writes it once and hands it to
/// the checks below.
fn generate() -> String {
    PythonGenerator
        .generate_python(ir(), &PythonConfig::python_extension())
        .expect("python generates")
}

fn config() -> PythonConfig {
    PythonConfig::python_extension()
}

fn assert_contains(out: &str, wanted: &[&str]) {
    let missing: Vec<&&str> = wanted.iter().filter(|w| !out.contains(**w)).collect();
    assert!(missing.is_empty(), "python_api.rs lacks:\n{missing:#?}");
}

/// Every class name of the API that is a collection.
fn collections() -> Vec<(String, NativeKind)> {
    let ir = ir();
    ir.structs
        .iter()
        .map(|s| s.name.clone())
        .chain(ir.enums.iter().map(|e| e.name.clone()))
        .filter_map(|n| native_kind(&n, ir).map(|k| (n, k)))
        .collect()
}

#[test]
fn the_api_has_every_kind_of_collection() {
    let kinds: BTreeSet<_> = collections().into_iter().map(|(_, k)| format!("{k:?}")).collect();
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        ["Option", "Result", "Slice", "Vec"]
    );
}

fn check_a_collection_gets_no_pyclass(out: &str) {
    let with_class: Vec<String> = collections()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| out.contains(&format!("#[pyclass(name = \"{name}\"")))
        .collect();
    assert!(with_class.is_empty(), "these still have a pyclass:\n{with_class:#?}");
    // ... and none of them is registered, wrapped or given methods.
    let registered: Vec<String> = collections()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| {
            out.contains(&format!("m.add_class::<Az{name}>()")) || out.contains(&format!("impl Az{name} {{\n"))
        })
        .collect();
    assert!(registered.is_empty(), "these are still wrapped:\n{registered:#?}");
}

fn check_an_option_is_none_or_the_value_in_both_directions(out: &str) {
    assert_contains(out, &[
        "py_option_out!(__dll_api_inner::dll::AzOptionString, __dll_api_inner::dll::AzString);",
        "py_option_in!(__dll_api_inner::dll::AzOptionString, __dll_api_inner::dll::AzString);",
        "py_option_out!(__dll_api_inner::dll::AzOptionFilePath, AzFilePath);",
        "py_option_in!(__dll_api_inner::dll::AzOptionFilePath, AzFilePath);",
        "py_option_out!(__dll_api_inner::dll::AzOptionU32, u32);",
        // the application's own object: any Python object, or None for no value
        "py_option_out!(__dll_api_inner::dll::AzOptionRefAny, PyAppData);",
        "py_option_in!(__dll_api_inner::dll::AzOptionRefAny, PyAppData);",
    ]);
}

fn check_a_vec_is_a_list_and_a_u8_vec_is_bytes(out: &str) {
    assert_contains(out, &[
        "py_vec_out!(__dll_api_inner::dll::AzRibbonTabVec, azul_layout::widgets::ribbon::RibbonTabVec, AzRibbonTab);",
        "py_vec_in!(__dll_api_inner::dll::AzRibbonTabVec, azul_layout::widgets::ribbon::RibbonTabVec, AzRibbonTab);",
        "py_bytes_vec_out!(__dll_api_inner::dll::AzU8Vec, azul_css::corety::U8Vec);",
        "py_bytes_vec_in!(__dll_api_inner::dll::AzU8Vec, azul_css::corety::U8Vec);",
        "py_vec_out!(__dll_api_inner::dll::AzStringVec, azul_css::corety::StringVec, __dll_api_inner::dll::AzString);",
    ]);
}

fn check_a_result_returns_its_ok_value_or_raises_the_exception_of_its_error(out: &str) {
    assert_contains(out, &[
        "py_result_out!(__dll_api_inner::dll::AzResultUrlUrlParseError, ok(AzUrl), err(AzUrlParseError), \"UrlParseErrorException\");",
        // an error of type String raises the base class itself
        "py_result_out!(__dll_api_inner::dll::AzResultU8VecString, ok(__dll_api_inner::dll::AzU8Vec), err(__dll_api_inner::dll::AzString), \"AzulError\");",
        // a unit `Ok`
        "py_result_out!(__dll_api_inner::dll::AzResultVoidString, ok(), err(__dll_api_inner::dll::AzString), \"AzulError\");",
        "crate::python_native::register_exceptions(py, m, &[",
        "(\"UrlParseErrorException\", ",
    ]);
}

fn check_a_result_never_comes_back_in(out: &str) {
    assert!(!out.contains("py_result_in!"), "a result has no way in");
}

fn check_a_method_names_the_c_abi_type_of_a_collection(out: &str) {
    assert_contains(out, &[
        "fn parse(s: String) -> AzResultUrlUrlParseError {",
        "fn open_directory(py: Python<'_>, title: String, default_path: AzOptionString, data: Py<PyAny>, on_result: Py<PyAny>) -> AzRequestId {",
        "fn __get_light(&self) -> __dll_api_inner::dll::AzOptionString {",
        "fn __set_light(slf: &Bound<'_, Self>, value: __dll_api_inner::dll::AzOptionString) -> PyResult<()> {",
    ]);
}

fn check_a_string_is_checked_on_its_way_out(out: &str) {
    assert_contains(out, &[
        "fn az_utf8(bytes: &[u8]) -> PyResult<&str> {",
        "fn az_str(input: &azul_css::corety::AzString) -> PyResult<String> {",
        "-> PyResult<String> { az_str(unsafe {",
    ]);
    assert!(!out.contains("from_utf8_lossy"), "no lossy conversion is left in the binding");
    assert!(!out.contains("into_library_owned_string"), "a string is read through az_str");
    assert!(!out.contains(".as_str().to_string()"), "a string is read through az_str");
}

fn check_the_hand_written_vec_conversions_are_gone(out: &str) {
    for gone in [
        "fn az_vecu8_to_py_vecu8",
        "fn az_stringvec_to_py_stringvec",
        "fn az_gluintvec_to_py_vecu32",
        "fn az_glintvec_to_py_veci32",
        "impl AzStringVec {",
        "impl FromPyObject<'_, '_> for AzU8Vec",
    ] {
        assert!(!out.contains(gone), "{gone} is still emitted");
    }
}

/// A slice never crosses as a value, because it only borrows. An argument is lent for the call, and a
/// return value is copied out inside the method, before its owner goes away.
fn check_a_slice_is_lent_in_and_copied_out(out: &str) {
    let ir = ir();
    let config = config();
    let generator = PythonGenerator;
    let mut lent = 0;
    let mut copied = 0;
    for f in &ir.functions {
        // The methods of a collection class are not emitted: a list has its own.
        if f.fn_body.is_none()
            || is_native(&f.class_name, ir)
            || generator.function_has_unsupported_args(f, ir, &config)
        {
            continue;
        }
        lent += f
            .args
            .iter()
            .filter(|a| native_kind(&a.type_name, ir) == Some(NativeKind::Slice))
            .count();
        copied += usize::from(
            f.return_type
                .as_deref()
                .is_some_and(|t| native_kind(t, ir) == Some(NativeKind::Slice)),
        );
    }
    if lent > 0 {
        assert!(out.contains(": crate::python_native::Lent<"), "{lent} slice arguments, none lent");
        assert!(out.contains("let __lent_"), "a lent slice is bound for the call");
    }
    if copied > 0 {
        assert!(out.contains("crate::python_native::copy_slice::<_, "), "{copied} slice returns, none copied");
    }
    assert!(!out.contains("py_slice"), "a slice is not a value that crosses");
}

/// `None` for no value would also be the value of an inner option: the two could not be told apart.
#[test]
fn an_option_never_holds_an_option() {
    let ir = ir();
    let nested: Vec<String> = collections()
        .into_iter()
        .filter(|(_, kind)| *kind == NativeKind::Option)
        .filter_map(|(name, _)| option_payload_name(&name, ir).map(|p| (name.clone(), p)))
        .filter(|(_, payload)| native_kind(payload, ir) == Some(NativeKind::Option))
        .map(|(name, payload)| format!("{name} holds {payload}"))
        .collect();
    assert!(nested.is_empty(), "{nested:#?}");
}

#[test]
fn the_exception_names_are_unique_and_do_not_shadow_a_class() {
    let ir = ir();
    let names = PythonGenerator.exception_classes(ir, &config());
    assert!(!names.is_empty());
    for name in names.keys() {
        assert!(
            ir.find_struct(name).is_none() && ir.find_enum(name).is_none(),
            "{name} is also a class"
        );
        assert!(name.ends_with("Exception"), "{name}");
    }
}

/// What the collections cost the API: the signatures that name a collection Python cannot hold.
/// The test does not fail on them. It prints them (`--nocapture`), so a regression is read, not guessed.
#[test]
fn report_the_collections_that_cannot_cross() {
    let ir = ir();
    let config = config();
    let generator = PythonGenerator;
    let mut blocked_types = BTreeSet::new();
    for (name, kind) in collections() {
        let (give, take) = generator.native_cross(&name, ir, &config);
        let slice_ok = kind == NativeKind::Slice
            && (generator.can_lend(&name, ir, &config) || generator.can_copy_out(&name, ir, &config));
        if !give && !take && !slice_ok {
            blocked_types.insert(name);
        }
    }
    let blocked_fns: Vec<String> = ir
        .functions
        .iter()
        .filter(|f| collection_blocks_signature(f, ir).is_some())
        .map(|f| format!("{}.{}", f.class_name, f.method_name))
        .collect();
    eprintln!("{} collections cannot cross: {:?}", blocked_types.len(), blocked_types);
    eprintln!("{} methods name one: {:?}", blocked_fns.len(), blocked_fns);
}

/// Everything the generator writes for the collections, checked on one run of the generator.
#[test]
fn the_generated_binding_treats_the_collections_as_plain_values() {
    let out = generate();
    let out = out.as_str();
    check_a_collection_gets_no_pyclass(out);
    check_an_option_is_none_or_the_value_in_both_directions(out);
    check_a_vec_is_a_list_and_a_u8_vec_is_bytes(out);
    check_a_result_returns_its_ok_value_or_raises_the_exception_of_its_error(out);
    check_a_result_never_comes_back_in(out);
    check_a_method_names_the_c_abi_type_of_a_collection(out);
    check_a_string_is_checked_on_its_way_out(out);
    check_the_hand_written_vec_conversions_are_gone(out);
    check_a_slice_is_lent_in_and_copied_out(out);
}
