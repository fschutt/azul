//! A plain-data struct builds from its field values (`SvgPoint.create(x, y)`), so does a struct
//! that owns heap memory and is only its fields (`ListViewRow.create(cells, height)`), a
//! monomorphized struct alias reads its fields (`size.width`), and a parameter that borrows a
//! slice takes a JS array of the items.
use super::*;

/// `node/azul.js` as `codegen all` wrote it.
fn output() -> String {
    super::super::super::bug_classes::generated("node/azul.js")
}

/// The body of one top-level `function name(` or `class Name {`.
fn item(head: &str) -> String {
    let out = output();
    let start = out
        .find(head)
        .unwrap_or_else(|| panic!("no `{}` in the Node output", head));
    let rest = &out[start..];
    let end = rest.find("\n}\n").expect("item ends");
    rest[..end].to_string()
}

#[test]
fn a_plain_data_struct_builds_from_its_field_values_in_declaration_order() {
    let point = item("class SvgPoint {");
    assert!(point.contains("static create(x, y) {"), "{}", point);
    assert!(
        point.contains("return new SvgPoint({ x: _moveArg(x), y: _moveArg(y) });"),
        "{}",
        point
    );
    let line = item("class SvgLine {");
    assert!(line.contains("static create(start, end) {"), "{}", line);
    assert!(
        line.contains("return new SvgLine({ start: _moveArg(start), end: _moveArg(end) });"),
        "{}",
        line
    );
    let shift = item("class StyleTransformTranslate2D {");
    assert!(shift.contains("static create(x, y) {"), "{}", shift);
}

#[test]
fn a_tuple_struct_names_its_create_parameters_as_identifiers() {
    let shader = item("class GlShaderPrecisionFormatReturn {");
    assert!(shader.contains("static create(_0, _1, _2) {"), "{}", shader);
    assert!(
        shader.contains("_0: _moveArg(_0), _1: _moveArg(_1), _2: _moveArg(_2)"),
        "{}",
        shader
    );
    let out = output();
    let bad: Vec<&str> = out
        .lines()
        .filter(|l| l.trim_start().starts_with("static create("))
        .filter(|l| {
            let params = l.trim_start().trim_start_matches("static create(");
            params.starts_with(|c: char| c.is_ascii_digit())
        })
        .collect();
    assert!(bad.is_empty(), "create parameters that are no identifiers: {:?}", bad);
}

#[test]
fn an_option_field_takes_its_payload_in_a_with_object() {
    let out = output();
    assert!(
        out.contains("AzOptionCallback: [() => OptionCallback, _moveArg],"),
        "the _OPTIONS table has no AzOptionCallback entry"
    );
    let start = out.find("function _setField(").expect("_setField");
    let set = &out[start..start + 900];
    assert!(set.contains("_optIn(opt[0](), type, value, opt[1])"), "{}", set);
}

#[test]
fn a_struct_with_a_callback_field_gets_no_memberwise_create() {
    let state = item("class FullWindowState {");
    assert!(!state.contains("return new FullWindowState({"), "{}", state);
    assert!(!state.contains("const _ret = new FullWindowState({"), "{}", state);
}

#[test]
fn a_struct_that_owns_heap_memory_takes_its_field_values_over() {
    let row = item("class ListViewRow {");
    assert!(row.contains("static create(cells, height) {"), "{}", row);
    let height = "_optIn(OptionPixelValueNoPercent, 'AzOptionPixelValueNoPercent', height, _moveArg)";
    let built = format!(
        "const _ret = new ListViewRow({{ cells: _moveArg(cells), height: {} }});",
        height
    );
    let built_at = row.find(&built).unwrap_or_else(|| panic!("{}", row));
    let consumed_at = row.find("_consume(cells);").expect("the cells are consumed");
    assert!(built_at < consumed_at, "{}", row);
    assert!(row.contains("return _ret;"), "{}", row);
}

#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let ir = super::super::super::bug_classes::ir();
    let config = super::super::super::config::CodegenConfig::c_header();
    let mut checked = 0;
    for s in &ir.structs {
        if ir.functions_for_class(&s.name).any(|f| f.method_name == "create") {
            assert!(
                super::super::super::field_access::memberwise_fields(s, ir, &config).is_none(),
                "{} declares create",
                s.name
            );
            assert!(
                super::super::super::field_access::owning_record_fields(s, ir, &config).is_none(),
                "{} declares create",
                s.name
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "no struct declares a create");
}

#[test]
fn a_struct_alias_reads_and_writes_its_fields() {
    let size = item("class PhysicalSizeU32 {");
    assert!(size.contains("get width() { return this._ptr.width; }"), "{}", size);
    assert!(size.contains("set width(v) { this._ptr.width = v; }"), "{}", size);
    assert!(size.contains("get height() { return this._ptr.height; }"), "{}", size);
    assert!(size.contains("set height(v) { this._ptr.height = v; }"), "{}", size);
}

#[test]
fn a_slice_parameter_takes_an_array_of_its_items() {
    let nodes = item("class TessellatedSvgNode {");
    let call = "lib.AzTessellatedSvgNode_fromNodes(_sliceIn(nodes, 'AzTessellatedSvgNode'))";
    assert!(nodes.contains(call), "{}", nodes);
    let image = item("class ImageRef {");
    assert!(image.contains("_sliceIn(tag, 'uint8_t')"), "{}", image);
}

#[test]
fn the_slice_view_points_at_a_buffer_of_the_encoded_items() {
    let f = item("function _sliceIn(v, ffi) {");
    assert!(f.contains("if (!Array.isArray(v)) return _moveArg(v);"), "a view passes as it is:\n{}", f);
    assert!(f.contains("Buffer.alloc(Math.max(v.length, 1) * size)"), "{}", f);
    assert!(f.contains("rt.encode(block, i * size, ffi, "), "{}", f);
    assert!(f.contains("return { ptr: block, len: v.length };"), "{}", f);
}

#[test]
fn a_slice_the_callee_writes_stays_a_raw_view() {
    let ir = super::super::super::bug_classes::ir();
    assert!(ir.find_struct("GLintVecRefMut").is_some(), "the writable slice type exists");
    assert!(!output().contains(", 'AzGLintVecRefMut')"));
}
