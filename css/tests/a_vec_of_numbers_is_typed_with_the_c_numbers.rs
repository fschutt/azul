//! A list of numbers is spelled with the numbers of the C ABI, not with a class that has no
//! such name: the widgets page printed `(Azf32[]){..}` for the peaks of a waveform and gcc
//! refused it.

use azul_css::codegen::{
    backend_for,
    ir::{Expr, Ident, Item, Module},
};

fn floats() -> Module {
    Module {
        items: vec![Item {
            name: Ident::from_text("peaks"),
            doc: Vec::new(),
            ty: "F32Vec".to_string(),
            params: Vec::new(),
            value: Expr::vec("F32Vec", "f32", vec![Expr::f32(0.25), Expr::f32(0.5)]),
        }],
        app: None,
        library: None,
    }
}

#[test]
fn c_types_a_list_of_numbers_as_floats() {
    let c = backend_for("c").expect("c").emit_module(&floats());
    assert!(c.contains("(float[])"), "{c}");
    assert!(!c.contains("Azf32"), "{c}");
}

#[test]
fn cpp_types_a_list_of_numbers_as_floats() {
    let cpp = backend_for("cpp").expect("cpp").emit_module(&floats());
    assert!(cpp.contains("std::vector<float>"), "{cpp}");
    assert!(!cpp.contains("Azf32"), "{cpp}");
}

#[test]
fn a_list_of_structs_keeps_its_class_name() {
    let module = Module {
        items: vec![Item {
            name: Ident::from_text("tabs"),
            doc: Vec::new(),
            ty: "RibbonTabVec".to_string(),
            params: Vec::new(),
            value: Expr::vec(
                "RibbonTabVec",
                "RibbonTab",
                vec![Expr::call("RibbonTab", "create", vec![Expr::str("Home")])],
            ),
        }],
        app: None,
        library: None,
    };
    let c = backend_for("c").expect("c").emit_module(&module);
    assert!(c.contains("(AzRibbonTab[])"), "{c}");
}
