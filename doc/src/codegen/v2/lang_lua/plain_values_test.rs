//! A plain-data struct builds from its field values (`SvgPoint.create(x, y)`), so does a struct
//! that owns heap memory and is only its fields (`ListViewRow.create(cells, height)`), and a
//! parameter that borrows a slice takes a Lua table of the items.
use super::super::config::CodegenConfig;
use super::*;

/// `azul.lua` as `codegen all` wrote it.
fn azul_lua() -> String {
    super::super::bug_classes::generated("azul.lua")
}

/// The static table of one class: `azul.<name> = {` up to its closing line.
fn class_table(name: &str) -> String {
    let out = azul_lua();
    let head = format!("\nazul.{} = {{\n", name);
    let start = out
        .find(&head)
        .unwrap_or_else(|| panic!("no table for {}", name));
    let rest = &out[start..];
    rest[..rest.find("\n}\n").expect("the table ends")].to_string()
}

#[test]
fn a_plain_data_struct_builds_from_its_field_values_in_declaration_order() {
    let point = class_table("SvgPoint");
    assert!(point.contains("create = function(x, y)"), "{}", point);
    assert!(point.contains("return ffi.new('AzSvgPoint', { x, y })"), "{}", point);
    let line = class_table("SvgLine");
    assert!(line.contains("create = function(start, end_)"), "{}", line);
    assert!(line.contains("return ffi.new('AzSvgLine', { start, end_ })"), "{}", line);
    let shift = class_table("StyleTransformTranslate2D");
    assert!(shift.contains("create = function(x, y)"), "{}", shift);
}

#[test]
fn a_struct_with_a_callback_field_gets_no_memberwise_create() {
    let state = class_table("FullWindowState");
    assert!(!state.contains("ffi.new('AzFullWindowState'"), "{}", state);
}

#[test]
fn a_struct_that_owns_heap_memory_takes_its_field_values_over() {
    let row = class_table("ListViewRow");
    assert!(row.contains("create = function(cells, height)"), "{}", row);
    let height = "azul._opt_in('AzOptionPixelValueNoPercent', height, azul._identity)";
    let built = format!("local _ret = ffi.new('AzListViewRow', {{ cells, {} }})", height);
    assert!(row.contains(&built), "{}", row);
    let consumed = row.find("azul._consume(cells)").expect("the cells are consumed");
    assert!(row.find(&built).unwrap() < consumed, "{}", row);
    assert!(row.contains("return _ret"), "{}", row);
}

#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let ir = super::super::bug_classes::ir();
    let config = CodegenConfig::c_header();
    let mut checked = 0;
    for s in &ir.structs {
        if ir.functions_for_class(&s.name).any(|f| f.method_name == "create") {
            assert!(
                super::super::field_access::memberwise_fields(s, ir, &config).is_none(),
                "{} declares create",
                s.name
            );
            assert!(
                super::super::field_access::owning_record_fields(s, ir, &config).is_none(),
                "{} declares create",
                s.name
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "no struct declares a create");
}

#[test]
fn a_slice_parameter_takes_a_table_of_its_items() {
    let nodes = class_table("TessellatedSvgNode");
    let call = "nodes = azul._slice_in('AzTessellatedSvgNodeVecRef', 'AzTessellatedSvgNode', nodes)";
    assert!(nodes.contains(call), "{}", nodes);
    let image = class_table("ImageRef");
    let tag = "tag = azul._slice_in('AzU8VecRef', 'uint8_t', tag)";
    assert!(image.contains(tag), "{}", image);
}

#[test]
fn the_slice_view_holds_the_array_it_points_at() {
    let out = azul_lua();
    let start = out.find("function azul._slice_in(").expect("the helper is emitted");
    let helper = &out[start..start + out[start..].find("\nend\n").expect("it ends")];
    assert!(helper.contains("ffi.new(et .. '[?]'"), "{}", helper);
    assert!(
        helper.contains("ffi.gc(ffi.new(ct, arr, n), function() return arr end)"),
        "{}",
        helper
    );
}

#[test]
fn a_slice_the_callee_writes_stays_a_raw_view() {
    let ir = super::super::bug_classes::ir();
    assert!(ir.find_struct("GLintVecRefMut").is_some(), "the writable slice type exists");
    assert!(!azul_lua().contains("_slice_in('AzGLintVecRefMut'"));
}
