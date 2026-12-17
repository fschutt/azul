//! What the Crystal binding offers for the file list of the widgets program: a struct that owns heap
//! memory and is only its fields (`ListViewRow`) is built from its field values.

/// The whole single-file `azul.cr`, as `codegen all` wrote it.
fn generated() -> String {
    crate::codegen::v2::bug_classes::generated("azul.cr")
}

/// The text of the class `Azul::<name>`: from its `class` line to the next top-level `end`.
fn class_body(name: &str) -> String {
    let src = generated();
    let head = format!("class Azul::{} < ", name);
    let start = src
        .find(&head)
        .unwrap_or_else(|| panic!("the Crystal binding writes no class Azul::{}", name));
    let rest = &src[start..];
    let end = rest.find("\nend\n").map(|i| i + 5).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// A constructor is built from the field values in declaration order: the cells and the height are
/// converted to their C form, and the new object owns the result.
#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values() {
    let row = class_body("ListViewRow");
    let head = "def self.new(cells : ::Enumerable(Azul::Dom), height : (Azul::PixelValueNoPercent | ::Nil)) : Azul::ListViewRow";
    assert!(row.contains(head), "no constructor from the fields:\n{}", row);
    let start = row.find(head).unwrap();
    let rest = &row[start..];
    let build = &rest[..rest.find("\n  end\n").expect("the constructor ends")];
    assert!(build.contains("__p0 = Azul::Conv.in_DomVec(cells)"), "{}", build);
    assert!(build.contains("__p1 = Azul::Conv.in_OptionPixelValueNoPercent(height)"), "{}", build);
    assert!(build.contains("__v = LibAzul::AzListViewRow.new"), "{}", build);
    assert!(build.contains("__v.cells = __p0"), "{}", build);
    assert!(build.contains("__v.height = __p1"), "{}", build);
    assert!(build.trim_end().ends_with("Azul::ListViewRow.__own(__v)"), "{}", build);
}

/// A struct that has a `create` of its own keeps that constructor and gets no second one of the same
/// arity.
#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let node = class_body("TreeViewNode");
    assert_eq!(node.matches("def self.new(").count(), 1, "{}", node);
    assert!(node.contains("def self.new(label : ::String) : Azul::TreeViewNode"), "{}", node);
}

/// A struct with a field Crystal cannot supply (a callback, a pointer) gets no constructor from its
/// fields.
#[test]
fn a_struct_with_a_field_crystal_cannot_supply_gets_no_constructor_from_its_fields() {
    let state = class_body("FullWindowState");
    assert!(!state.contains("__v = LibAzul::AzFullWindowState.new"), "{}", state);
}
