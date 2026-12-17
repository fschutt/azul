//! A plain-data struct builds from its field values (`SvgPoint.create(x, y)`), so does a struct
//! that owns heap memory and is only its fields (`ListViewRow.create(cells, height)`), a field
//! that is an Option of a callback wrapper is set from a function (`create_callback`), and the
//! core form of a callback (`ImageRef.callback`) takes the function itself. These tests read what
//! the generator writes for them.

use super::*;
use crate::codegen::v2::bug_classes::{generated, ir};

/// The whole generated binding, as `codegen all` wrote it.
fn output() -> String {
    generated("python_api.rs")
}

/// The `#[pymethods]` block of one class.
fn pymethods_of(class: &str) -> String {
    let out = output();
    let head = format!("#[pymethods]\nimpl Az{} {{\n", class);
    let start = out
        .find(&head)
        .unwrap_or_else(|| panic!("no #[pymethods] block for {}", class));
    let rest = &out[start..];
    let end = rest.find("\n}\n").expect("block ends");
    rest[..end].to_string()
}

/// The one emitted fn whose signature starts with `fn {name}(`, up to its closing brace.
fn function_in(block: &str, name: &str) -> String {
    let head = format!("fn {}(", name);
    let start = block
        .find(&head)
        .unwrap_or_else(|| panic!("no fn {} in:\n{}", name, block));
    let rest = &block[start..];
    let line_end = rest.find('\n').unwrap_or(rest.len());
    if rest[..line_end].trim_end().ends_with('}') {
        return rest[..line_end].to_string();
    }
    let end = rest.find("\n    }\n").map(|e| e + 6).unwrap_or(rest.len());
    rest[..end].to_string()
}

#[test]
fn a_plain_data_struct_builds_from_its_field_values_in_declaration_order() {
    let point = pymethods_of("SvgPoint");
    assert!(point.contains("fn create(x: f32, y: f32) -> Self {"), "{}", point);
    assert!(
        point.contains("Self { inner: __dll_api_inner::dll::AzSvgPoint { x: x, y: y } }"),
        "{}",
        point
    );
    let line = pymethods_of("SvgLine");
    assert!(line.contains("fn create(start: AzSvgPoint, end: AzSvgPoint) -> Self {"), "{}", line);
    assert!(
        line.contains("AzSvgLine { start: start.inner, end: end.inner } }"),
        "{}",
        line
    );
    let shift = pymethods_of("StyleTransformTranslate2D");
    assert!(shift.contains("fn create(x: AzPixelValue, y: AzPixelValue) -> Self {"), "{}", shift);
}

#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values() {
    let row = pymethods_of("ListViewRow");
    let create = function_in(&row, "create");
    let head = "fn create(cells: __dll_api_inner::dll::AzDomVec, \
                height: __dll_api_inner::dll::AzOptionPixelValueNoPercent) -> Self {";
    assert!(create.contains(head), "{}", create);
    assert!(
        create.contains(
            "Self { inner: __dll_api_inner::dll::AzListViewRow { cells: cells, height: height } }"
        ),
        "{}",
        create
    );
}

#[test]
fn a_text_field_of_a_struct_that_owns_heap_memory_is_taken_as_a_str() {
    let ir = ir();
    let config = PythonConfig::python_extension();
    let out = output();
    let mut checked = 0;
    for s in &ir.structs {
        let texts: Vec<_> = s
            .fields
            .iter()
            .filter(|f| ir.find_struct(&f.type_name).is_some_and(|t| t.category == TypeCategory::String))
            .collect();
        let head = format!("#[pymethods]\nimpl Az{} {{\n", s.name);
        let Some(start) = out.find(&head) else {
            continue;
        };
        let rest = &out[start..];
        let block = &rest[..rest.find("\n}\n").expect("block ends")];
        if texts.is_empty() || fields_for_create(s, ir, &config).is_none() || !block.contains("fn create(") {
            continue;
        }
        let create = function_in(block, "create");
        for f in texts {
            let param = format!("{}: String", f.name);
            let init = format!(
                "{}: unsafe {{ mem::transmute(azul_css::corety::AzString::from({})) }}",
                f.name, f.name
            );
            assert!(create.contains(&param), "{}: {}", s.name, create);
            assert!(create.contains(&init), "{}: {}", s.name, create);
        }
        checked += 1;
    }
    assert!(checked > 0, "no struct with a text field is built from its field values");
}

#[test]
fn a_struct_with_a_field_python_cannot_supply_gets_no_memberwise_create() {
    let state = pymethods_of("FullWindowState");
    assert!(!state.contains("Self { inner: __dll_api_inner::dll::AzFullWindowState {"), "{}", state);
}

#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let ir = ir();
    let config = PythonConfig::python_extension();
    let mut checked = 0;
    for s in &ir.structs {
        if ir.functions_for_class(&s.name).any(|f| f.method_name == "create") {
            assert!(
                crate::codegen::v2::field_access::memberwise_fields(s, ir, &config.base).is_none(),
                "{} declares create",
                s.name
            );
            assert!(
                crate::codegen::v2::field_access::owning_record_fields(s, ir, &config.base).is_none(),
                "{} declares create",
                s.name
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "no struct declares a create");
}

#[test]
fn an_option_of_a_callback_field_is_set_from_a_function_or_none() {
    let options = pymethods_of("WindowCreateOptions");
    let setter = function_in(&options, "__set_create_callback");
    let head = "fn __set_create_callback(slf: &Bound<'_, Self>, value: Option<Py<PyAny>>) -> PyResult<()> {";
    assert!(setter.contains(head), "{}", setter);
    assert!(setter.contains("None => __dll_api_inner::dll::AzOptionCallback::None,"), "{}", setter);
    assert!(setter.contains("core::mem::transmute(invoke_py_callback as usize)"), "{}", setter);
    assert!(
        setter.contains("__dll_api_inner::dll::AzOptionCallback::Some(__callable_ffi)"),
        "{}",
        setter
    );
    assert!(setter.contains("slf.try_borrow_mut()?.inner.create_callback = __option;"), "{}", setter);
    assert!(setter.contains("__azul_write_back(slf.as_any())"), "{}", setter);
}

#[test]
fn the_core_form_of_a_callback_takes_the_function_itself() {
    let image = pymethods_of("ImageRef");
    let f = function_in(&image, "callback");
    assert!(f.contains("callback: Py<PyAny>"), "{}", f);
    assert!(f.contains("core::mem::transmute(invoke_py_render_image_callback as usize)"), "{}", f);
    assert!(
        f.contains("let callback: azul_core::callbacks::CoreRenderImageCallback = __callback_wrapper.to_core();"),
        "{}",
        f
    );
}
