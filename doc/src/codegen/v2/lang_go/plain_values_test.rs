//! A struct that owns heap memory and is only its fields builds from its field values
//! (`ListViewRowCreate(cells, height)`), and a callback receives its numbers and flags as Go
//! values (`Bind4` adapts a function of two arguments after the context).

/// `wrappers.go` as `codegen all` wrote it.
fn wrappers_go() -> String {
    super::super::bug_classes::generated("go/wrappers.go")
}

/// `callbacks.go` as `codegen all` wrote it.
fn callbacks_go() -> String {
    super::super::bug_classes::generated("go/callbacks.go")
}

/// The text of the declaration that starts with `head`: a `type` is one line, a function runs up
/// to its closing line.
fn declaration(out: &str, head: &str) -> String {
    let start = out
        .find(head)
        .unwrap_or_else(|| panic!("{} is not generated", head));
    let rest = &out[start..];
    let closing = if head.starts_with("type ") { "\n" } else { "\n}\n" };
    rest[..rest.find(closing).expect("the declaration ends")].to_string()
}

fn before(hay: &str, a: &str, b: &str) -> bool {
    match (hay.find(a), hay.find(b)) {
        (Some(x), Some(y)) => x < y,
        _ => false,
    }
}

#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values_and_takes_them_over() {
    let out = wrappers_go();
    let create = declaration(&out, "func ListViewRowCreate(");
    let head = "func ListViewRowCreate(cells *DomVec, height *PixelValueNoPercent) *ListViewRow {";
    assert!(create.starts_with(head), "{}", create);
    assert!(create.contains("var self_val AzListViewRow"), "{}", create);
    assert!(create.contains("self_val.Cells = cells.Raw()"), "{}", create);
    let option = "self_val.Height = azOptInOptionPixelValueNoPercent(height)";
    assert!(create.contains(option), "{}", create);
    let wrap = "self := &ListViewRow{ inner: &self_val }";
    assert!(before(&create, "self_val.Cells = cells.Raw()", wrap), "{}", create);
    assert!(before(&create, option, wrap), "{}", create);
    let finalizer = "runtime.SetFinalizer(self, func(x *ListViewRow) { x.Close() })";
    assert!(before(&create, wrap, finalizer), "{}", create);
    assert!(create.trim_end().ends_with("return self"), "{}", create);
}

#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let out = wrappers_go();
    assert_eq!(out.matches("\nfunc TreeViewNodeCreate(").count(), 1);
    assert!(out.contains("func TreeViewNodeCreate(label *String) *TreeViewNode {"));
}

#[test]
fn a_struct_with_a_field_go_cannot_supply_gets_no_create_from_its_fields() {
    let out = wrappers_go();
    assert!(!out.contains("func FullWindowStateCreate("));
}

#[test]
fn bind4_adapts_a_callback_with_two_arguments_after_the_context() {
    let out = callbacks_go();
    let head = "func Bind4[T any, Ctx any, A any, B any, Ret any]";
    let bind = declaration(&out, head);
    assert!(bind.contains("(cb func(*T, Ctx, A, B) Ret) func(any, Ctx, A, B) any {"), "{}", bind);
    assert!(bind.contains("return cb(model, ctx, a, b)"), "{}", bind);
    let row = declaration(&out, "type ListViewOnRowClickCallbackFunc func(");
    assert!(row.ends_with("listViewState *ListViewState, rowClicked uint) any"), "{}", row);
}

#[test]
fn a_callback_receives_a_flag_as_a_go_bool_read_from_the_pointer_it_is_lent() {
    let out = callbacks_go();
    let func = declaration(&out, "type TreeViewOnNodeToggleCallbackFunc func(");
    assert!(func.ends_with(", value bool) any"), "{}", func);
    assert!(!func.contains("unsafe.Pointer"), "{}", func);
    let register = declaration(&out, "func RegisterTreeViewOnNodeToggleCallback(");
    assert!(register.contains("value := *(*bool)(args[3])"), "{}", register);
    assert!(register.contains("ret := fn(data, info, index, value)"), "{}", register);
}

#[test]
fn the_fields_of_a_tuple_struct_are_parameters_named_f0_and_f1() {
    let out = wrappers_go();
    let create = declaration(&out, "func GetProgramBinaryReturnCreate(");
    let head = "func GetProgramBinaryReturnCreate(f0 *U8Vec, f1 uint32) *GetProgramBinaryReturn {";
    assert!(create.starts_with(head), "{}", create);
    assert!(create.contains("self_val.F0 = f0.Raw()"), "{}", create);
    assert!(create.contains("self_val.F1 = f1"), "{}", create);
}

#[test]
fn no_create_function_has_a_parameter_that_is_not_a_go_name() {
    let out = wrappers_go();
    let mut bad = Vec::new();
    for line in out.lines().filter(|l| l.starts_with("func ") && l.contains("Create(")) {
        let open = line.find('(').expect("a parameter list");
        let close = line[open..].find(')').map(|i| open + i).expect("the list ends");
        for param in line[open + 1..close].split(", ").filter(|p| !p.is_empty()) {
            let name = param.split(' ').next().unwrap_or("");
            if name.starts_with(|c: char| c.is_ascii_digit()) {
                bad.push(line.to_string());
            }
        }
    }
    assert!(bad.is_empty(), "{:#?}", bad);
}
