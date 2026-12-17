//! What the D binding offers for the file list of the widgets program: a struct that owns heap memory
//! and is only its fields (`ListViewRow`) is built from its field values.

/// The whole single-file `azul.d`, as `codegen all` wrote it.
fn generated() -> String {
    crate::codegen::v2::bug_classes::generated("azul.d")
}

/// The text of the struct `<name>`: from its `struct` line to the next closing brace in column 0.
fn struct_body(name: &str) -> String {
    let src = generated();
    let head = format!("\nstruct {}\n{{", name);
    let start = src
        .find(&head)
        .unwrap_or_else(|| panic!("the D binding writes no struct {}", name));
    let rest = &src[start + 1..];
    let end = rest.find("\n}\n").map(|i| i + 3).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// A handle is built from its field values in declaration order: the cells and the height are
/// converted to their C form, and the handle owns the result.
#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values() {
    let row = struct_body("ListViewRow");
    let head = "static ListViewRow opCall(const(Dom)[] cells, Nullable!(PixelValueNoPercent) height)";
    assert!(row.contains(head), "no constructor from the fields:\n{}", row);
    let start = row.find(head).unwrap();
    let rest = &row[start..];
    let build = &rest[..rest.find("\n    }\n").expect("the constructor ends")];
    assert!(build.contains("AzListViewRow __v;"), "{}", build);
    assert!(build.contains("__v.cells = _in_DomVec(cells);"), "{}", build);
    let height = "__v.height = _in_OptionPixelValueNoPercent(height);";
    assert!(build.contains(height), "{}", build);
    assert!(build.trim_end().ends_with("return _own(__v);"), "{}", build);
}

/// A struct that has a `create` of its own keeps that constructor and gets no second one.
#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let node = struct_body("TreeViewNode");
    assert_eq!(node.matches("static TreeViewNode opCall(").count(), 1, "{}", node);
    assert!(node.contains("static TreeViewNode opCall(string label)"), "{}", node);
}

/// A struct with a field D cannot supply (a callback, a pointer) gets no constructor from its fields.
#[test]
fn a_struct_with_a_field_d_cannot_supply_gets_no_constructor_from_its_fields() {
    let state = struct_body("FullWindowState");
    assert_eq!(state.matches("static FullWindowState opCall(").count(), 1, "{}", state);
    assert!(state.contains("static FullWindowState opCall()"), "{}", state);
}
