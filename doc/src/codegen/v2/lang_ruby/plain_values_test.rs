//! A plain-data struct builds from its field values (`SvgPoint.create(x, y)`), so does a struct
//! that owns heap memory and is only its fields (`ListViewRow.create(cells, height)`), and a
//! parameter that borrows a slice takes a Ruby array of the items.
use super::super::config::CodegenConfig;
use super::*;

/// `azul.rb` as `codegen all` wrote it.
fn azul_rb() -> String {
    super::super::bug_classes::generated("azul.rb")
}

/// The body of the idiomatic `class <name>` (up to its `end # class`).
fn class_body(name: &str) -> String {
    let out = azul_rb();
    let head = format!("\n  class {}\n", name);
    let start = out
        .find(&head)
        .unwrap_or_else(|| panic!("class {} is not generated", name));
    let end_marker = format!("end # class {}", name);
    let end = out[start..].find(&end_marker).expect("class end") + start;
    out[start..end].to_string()
}

/// The module-level `def self.<name>` helper in `module Azul`.
fn helper(name: &str) -> String {
    let out = azul_rb();
    let head = format!("def self.{}(", name);
    let i = out
        .find(&head)
        .unwrap_or_else(|| panic!("helper {} is missing", name));
    let rest = &out[i..];
    rest[..rest.find("\n\n").unwrap_or(rest.len())].to_string()
}

#[test]
fn a_plain_data_struct_builds_from_its_field_values_in_declaration_order() {
    let point = class_body("SvgPoint");
    assert!(point.contains("def self.create(x, y)"), "{}", point);
    assert!(point.contains("_s = Native::AzSvgPoint.new"), "{}", point);
    assert!(point.contains("_s[:x] = x\n"), "{}", point);
    assert!(point.contains("_s[:y] = y\n"), "{}", point);
    let line = class_body("SvgLine");
    assert!(line.contains("def self.create(start, end_)"), "{}", line);
    assert!(line.contains("_v = Azul._own(start)"), "{}", line);
    assert!(line.contains("_s[:end_] = _v"), "{}", line);
    assert!(line.contains("new(_s)"), "{}", line);
    let shift = class_body("StyleTransformTranslate2D");
    assert!(shift.contains("def self.create(x, y)"), "{}", shift);
}

#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values_and_takes_them_over() {
    let row = class_body("ListViewRow");
    let start = row
        .find("def self.create(cells, height)")
        .unwrap_or_else(|| panic!("{}", row));
    let rest = &row[start..];
    let create = &rest[..rest.find("\n    end\n").expect("create ends")];
    assert!(create.contains("_s = Native::AzListViewRow.new"), "{}", create);
    assert!(create.contains("_v = Azul._own(cells)"), "{}", create);
    assert!(create.contains("unless _v.is_a?(Native::AzDomVec)"), "{}", create);
    assert!(create.contains("_s[:cells] = _v"), "{}", create);
    assert!(create.contains("_s[:height] = Azul._opt_in(Native::AzOptionPixelValueNoPercent"), "{}", create);
    let built = create.find("_built = new(_s)").unwrap_or_else(|| panic!("{}", create));
    let taken = create.find("Azul._consume(cells)").unwrap_or_else(|| panic!("{}", create));
    assert!(built < taken, "the argument is disarmed after the struct is built:\n{}", create);
    assert!(create.trim_end().ends_with("_built"), "{}", create);
}

#[test]
fn a_plain_data_struct_is_built_without_disarming_anything() {
    let point = class_body("SvgPoint");
    let start = point.find("def self.create(x, y)").expect("create");
    let rest = &point[start..];
    let create = &rest[..rest.find("\n    end\n").expect("create ends")];
    assert!(create.trim_end().ends_with("new(_s)"), "{}", create);
    assert!(!create.contains("Azul._consume"), "{}", create);
}

#[test]
fn a_struct_with_a_field_ruby_cannot_supply_gets_no_memberwise_create() {
    let state = class_body("FullWindowState");
    assert!(!state.contains("_s = Native::AzFullWindowState.new"), "{}", state);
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
fn a_slice_parameter_takes_an_array_of_its_items() {
    let nodes = class_body("TessellatedSvgNode");
    let call = "Azul._slice_in(Native::AzTessellatedSvgNodeVecRef, Native::AzTessellatedSvgNode, nodes)";
    assert!(nodes.contains(call), "{}", nodes);
    let image = class_body("ImageRef");
    let tag = "Azul._slice_in(Native::AzU8VecRef, :uint8, tag)";
    assert!(image.contains(tag), "{}", image);
}

#[test]
fn the_slice_view_holds_the_native_copy_it_points_at() {
    let h = helper("_slice_in");
    assert!(h.contains("return _own(items) unless items.is_a?(::Array)"), "{}", h);
    assert!(h.contains("view[:ptr] = buf"), "{}", h);
    assert!(h.contains("view[:len] = items.size"), "{}", h);
    assert!(h.contains("view.instance_variable_set(:@items, buf)"), "{}", h);
}

#[test]
fn a_slice_the_callee_writes_stays_a_raw_view() {
    let ir = super::super::bug_classes::ir();
    assert!(ir.find_struct("GLintVecRefMut").is_some(), "the writable slice type exists");
    assert!(!azul_rb().contains("Azul._slice_in(Native::AzGLintVecRefMut"));
}

#[test]
fn a_callback_wrapper_builds_from_the_registered_struct_not_the_raw_constructor() {
    for class in ["Callback", "RenderImageCallback"] {
        let body = class_body(class);
        let start = body
            .find("def self.create(cb)")
            .unwrap_or_else(|| panic!("{}: {}", class, body));
        let rest = &body[start..];
        let create = &rest[..rest.find("\n\n").unwrap_or(rest.len())];
        let register = format!("cb = Azul._register_callback('{}', cb)", class);
        assert!(create.contains(&register), "{}", create);
        assert!(create.contains("\n      new(cb)\n"), "{}", create);
        assert!(!create.contains("Native."), "{}", create);
    }
}
