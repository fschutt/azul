//! What the Swift binding offers for the file list of the widgets program: a struct that owns heap
//! memory and is only its fields (`ListViewRow`) is built from its field values.

/// The whole single-file `azul.swift`, as `codegen all` wrote it.
fn generated() -> String {
    crate::codegen::v2::bug_classes::generated("azul.swift")
}

/// The text of the class `<name>`: from its `class` line to the next closing brace in column 0.
fn class_body(name: &str) -> String {
    let src = generated();
    let head = format!("\npublic final class {}: ", name);
    let start = src
        .find(&head)
        .unwrap_or_else(|| panic!("the Swift binding writes no class {}", name));
    let rest = &src[start + 1..];
    let end = rest.find("\n}\n").map(|i| i + 3).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// An initializer is built from the field values in declaration order: the cells and the height are
/// converted to their C form, and the new object owns the result.
#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values() {
    let row = class_body("ListViewRow");
    let head = "public convenience init(cells __f0: [Dom], height __f1: PixelValueNoPercent?) {";
    assert!(row.contains(head), "no initializer from the fields:\n{}", row);
    let start = row.find(head).unwrap();
    let rest = &row[start..];
    let build = &rest[..rest.find("\n    }\n").expect("the initializer ends")];
    assert!(build.contains("var __v: AzListViewRow = AzListViewRow()"), "{}", build);
    assert!(build.contains("__v.cells = _Conv.in_DomVec(__f0)"), "{}", build);
    let height = "__v.height = _Conv.in_OptionPixelValueNoPercent(__f1)";
    assert!(build.contains(height), "{}", build);
    assert!(build.trim_end().ends_with("self.init(_own: __v)"), "{}", build);
}

/// A struct that has a `create` of its own keeps that initializer and gets no second one.
#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let node = class_body("TreeViewNode");
    assert_eq!(node.matches("public convenience init(").count(), 1, "{}", node);
    assert!(node.contains("public convenience init(_ label: String) {"), "{}", node);
}

/// A struct with a field Swift cannot supply (a callback, a pointer) gets no initializer from its
/// fields.
#[test]
fn a_struct_with_a_field_swift_cannot_supply_gets_no_initializer_from_its_fields() {
    let state = class_body("FullWindowState");
    assert!(!state.contains("var __v: AzFullWindowState = AzFullWindowState()"), "{}", state);
}
