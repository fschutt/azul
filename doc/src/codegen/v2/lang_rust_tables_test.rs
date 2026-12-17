//! The tables of one pass over the impl blocks (`MethodTables`) hold the callback wrapper types and the callback typedefs of the IR.

use super::*;
use crate::codegen::v2::ir::{CallbackTypedefDef, CallbackWrapperInfo};
use crate::codegen::v2::module_plan::test_fixture_ir;

#[test]
fn the_tables_name_the_callback_wrappers_with_their_typedef_and_fields_and_the_callback_typedefs() {
    let mut ir = test_fixture_ir();
    let mut wrapper = ir.structs[0].clone();
    wrapper.name = String::from("ButtonOnClick");
    wrapper.callback_wrapper_info = Some(CallbackWrapperInfo {
        callback_typedef_name: String::from("ButtonOnClickCallbackType"),
        callback_field_name: String::from("cb"),
        context_field_name: String::from("ctx"),
    });
    let mut plain = ir.structs[0].clone();
    plain.name = String::from("PlainStruct");
    plain.callback_wrapper_info = None;
    ir.structs.push(wrapper);
    ir.structs.push(plain);
    ir.callback_typedefs.push(CallbackTypedefDef {
        name: String::from("ButtonOnClickCallbackType"),
        args: vec![],
        return_type: None,
        doc: vec![],
        module: String::from("callbacks"),
        external_path: None,
        wrapper: None,
        dependencies: vec![],
        sort_order: 0,
    });

    let tables = MethodTables::new(&ir);
    assert_eq!(tables.callback_wrappers.get("ButtonOnClick"), Some(&("ButtonOnClickCallbackType", "cb", "ctx")));
    assert!(!tables.callback_wrappers.contains_key("PlainStruct"));
    assert!(tables.callback_typedefs.contains("ButtonOnClickCallbackType"));
    assert!(!tables.callback_typedefs.contains("ButtonOnClick"));
}
