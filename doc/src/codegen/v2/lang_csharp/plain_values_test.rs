//! A struct that owns heap memory and is only its fields builds from its field values
//! (`ListViewRow.Create(cells, height)`).

/// `Azul.cs` as `codegen all` wrote it.
fn azul_cs() -> String {
    super::super::bug_classes::generated("Azul.cs")
}

/// The body of `public sealed class <name>`, up to the line that closes it.
fn class_body(name: &str) -> String {
    let out = azul_cs();
    let head = format!("\n    public sealed class {} : ", name);
    let start = out
        .find(&head)
        .unwrap_or_else(|| panic!("class {} is not generated", name));
    let rest = &out[start..];
    rest[..rest.find("\n    }\n").expect("the class ends")].to_string()
}

#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values_and_takes_them_over() {
    let row = class_body("ListViewRow");
    let head = "public static ListViewRow Create(DomVec cells, AzPixelValueNoPercent? height)";
    let start = row.find(head).unwrap_or_else(|| panic!("{}", row));
    let rest = &row[start..];
    let create = &rest[..rest.find("\n        }\n").expect("create ends")];
    assert!(create.contains("var __v = new AzListViewRow();"), "{}", create);
    let cells = "__v.cells = cells.__Take();";
    assert!(create.contains(cells), "{}", create);
    let height = "__v.height = __AzOpt.InOptionPixelValueNoPercent(height);";
    assert!(create.contains(height), "{}", create);
    let built = create
        .find("return new ListViewRow(__v);")
        .unwrap_or_else(|| panic!("{}", create));
    assert!(create.find(cells).unwrap() < built, "{}", create);
    assert!(create.find(height).unwrap() < built, "{}", create);
}

#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let node = class_body("TreeViewNode");
    assert_eq!(node.matches("public static TreeViewNode Create(").count(), 1, "{}", node);
    assert!(node.contains("public static TreeViewNode Create(string label)"), "{}", node);
}

#[test]
fn a_struct_with_a_field_csharp_cannot_supply_gets_no_create_from_its_fields() {
    let state = class_body("FullWindowState");
    assert!(!state.contains("var __v = new AzFullWindowState();"), "{}", state);
}
