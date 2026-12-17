//! The name lookups of the IR (structs, enums, type aliases, functions by C name and by class): the index gives the answer of the
//! scan, for a name that is there, a name that is not, a name defined twice, and a list that changed after the index was made.

use super::*;
use crate::codegen::v2::module_plan::test_fixture_ir;

fn same<T>(a: Option<&T>, b: Option<&T>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

#[test]
fn the_index_finds_what_the_scan_finds_and_does_not_find_what_the_scan_does_not() {
    let scanned = test_fixture_ir();
    let mut indexed = scanned.clone();
    indexed.index_names();
    assert!(indexed.index.is_some());

    for s in &indexed.structs {
        let found = indexed.find_struct(&s.name).expect("a struct of the IR");
        assert!(std::ptr::eq(found, s), "{} is found at its own place", s.name);
    }
    for e in &indexed.enums {
        assert!(std::ptr::eq(indexed.find_enum(&e.name).expect("an enum of the IR"), e));
    }
    for name in ["Nope", "", "dom", "Update2"] {
        assert!(indexed.find_struct(name).is_none(), "{name}");
        assert!(indexed.find_enum(name).is_none(), "{name}");
        assert!(indexed.find_type_alias(name).is_none(), "{name}");
    }
    // a scanned IR and an indexed one answer the same
    for name in ["Dom", "DomVec", "Update", "Button", "Missing"] {
        assert_eq!(scanned.find_struct(name).map(|s| s.name.clone()), indexed.find_struct(name).map(|s| s.name.clone()));
        assert_eq!(scanned.find_enum(name).map(|e| e.name.clone()), indexed.find_enum(name).map(|e| e.name.clone()));
        assert_eq!(scanned.is_value_aggregate(name), indexed.is_value_aggregate(name), "{name}");
    }
}

#[test]
fn a_name_defined_twice_is_found_at_its_first_definition_as_the_scan_finds_it() {
    let mut ir = test_fixture_ir();
    let mut again = ir.find_struct("Dom").expect("Dom").clone();
    again.module = String::from("elsewhere");
    ir.structs.push(again);
    ir.index_names();
    assert_eq!(ir.find_struct("Dom").expect("Dom").module, "dom");
}

#[test]
fn a_struct_added_after_the_index_was_made_is_found_by_the_scan() {
    let mut ir = test_fixture_ir();
    ir.index_names();
    assert!(ir.find_struct("Late").is_none());

    let mut late = ir.find_struct("Dom").expect("Dom").clone();
    late.name = String::from("Late");
    ir.structs.push(late);
    assert!(ir.find_struct("Late").is_some(), "the lists changed, so the lookup scans");
    assert!(ir.find_struct("Dom").is_some());

    ir.index_names();
    assert!(same(ir.find_struct("Late"), ir.structs.last()), "and the index made again finds it");
}

#[test]
fn the_constructor_of_an_enum_variant_is_found_by_its_c_name_through_the_index() {
    let mut ir = test_fixture_ir();
    let name = crate::codegen::v2::ir_builder::variant_constructor_method_name("RefreshDom");
    let mut constructor = ir.functions[0].clone();
    constructor.c_name = format!("AzUpdate_{name}");
    constructor.class_name = String::from("Update");
    ir.functions.push(constructor);

    let scanned = ir.variant_constructor("Update", "RefreshDom").map(|f| f.c_name.clone());
    ir.index_names();
    let indexed = ir.variant_constructor("Update", "RefreshDom").map(|f| f.c_name.clone());
    assert_eq!(scanned, indexed);
    assert!(indexed.is_some());
    assert!(ir.variant_constructor("Update", "NoSuchVariant").is_none());
}

#[test]
fn a_callback_typedef_is_known_by_name_with_and_without_the_index() {
    let mut ir = test_fixture_ir();
    ir.callback_typedefs.push(CallbackTypedefDef {
        name: String::from("LayoutCallbackType"),
        args: vec![],
        return_type: None,
        doc: vec![],
        module: String::from("callbacks"),
        external_path: None,
        wrapper: None,
        dependencies: vec![],
        sort_order: 0,
    });
    assert!(ir.is_callback_typedef("LayoutCallbackType"));
    assert!(!ir.is_callback_typedef("Dom"));
    ir.index_names();
    assert!(ir.is_callback_typedef("LayoutCallbackType"));
    assert!(!ir.is_callback_typedef("Dom"));
    assert!(!ir.is_value_aggregate("LayoutCallbackType"), "a callback typedef is no value aggregate");
}

/// The fixture with a few more functions: two of the class `Dom`, one of `Update`, one with a C name that another function has too.
fn ir_with_functions() -> CodegenIR {
    let mut ir = test_fixture_ir();
    let template = ir.functions[0].clone();
    for (class, c_name) in [("Dom", "AzDom_a"), ("Update", "AzUpdate_a"), ("Dom", "AzDom_b"), ("Dom", "AzDom_a")] {
        let mut f = template.clone();
        f.class_name = String::from(class);
        f.c_name = String::from(c_name);
        ir.functions.push(f);
    }
    ir
}

#[test]
fn the_functions_of_a_class_come_in_the_order_of_the_list_with_and_without_the_index() {
    let scanned = ir_with_functions();
    let mut indexed = scanned.clone();
    indexed.index_names();

    for class in ["Dom", "Update", "Nope", ""] {
        let by_scan: Vec<*const FunctionDef> = scanned.functions.iter().filter(|f| f.class_name == class).map(|f| f as *const _).collect();
        let by_index: Vec<*const FunctionDef> = indexed.functions_for_class(class).map(|f| f as *const _).collect();
        let by_fallback: Vec<String> = scanned.functions_for_class(class).map(|f| f.c_name.clone()).collect();
        assert_eq!(by_index.len(), by_scan.len(), "{class}");
        assert_eq!(by_fallback, indexed.functions_for_class(class).map(|f| f.c_name.clone()).collect::<Vec<_>>(), "{class}");
        for (found, expected) in by_index.iter().zip(&by_scan) {
            let position = indexed.functions.iter().position(|f| std::ptr::eq(f, *found)).expect("a function of the IR");
            let expected_position = scanned.functions.iter().position(|f| std::ptr::eq(f, *expected)).expect("a function of the IR");
            assert_eq!(position, expected_position, "{class}");
        }
    }
    assert!(indexed.functions_for_class("Dom").count() >= 3, "the three functions of the class Dom that the test added are among them");
}

#[test]
fn a_function_is_found_by_its_c_name_at_its_first_definition() {
    let scanned = ir_with_functions();
    let mut indexed = scanned.clone();
    indexed.index_names();
    for c_name in ["AzDom_a", "AzDom_b", "AzUpdate_a", "AzDom_zzz", ""] {
        let first = scanned.functions.iter().position(|f| f.c_name == c_name);
        let found = indexed.find_function(c_name).map(|f| indexed.functions.iter().position(|g| std::ptr::eq(f, g)).expect("in the list"));
        assert_eq!(first, found, "{c_name}");
        assert_eq!(scanned.find_function(c_name).map(|f| f.c_name.clone()), indexed.find_function(c_name).map(|f| f.c_name.clone()));
        assert_eq!(indexed.has_function(c_name), first.is_some(), "{c_name}");
    }
}

#[test]
fn a_function_added_after_the_index_was_made_is_found_by_the_scan() {
    let mut ir = ir_with_functions();
    ir.index_names();
    assert!(!ir.has_function("AzDom_late"));
    let before = ir.functions_for_class("Dom").count();

    let mut late = ir.functions[0].clone();
    late.class_name = String::from("Dom");
    late.c_name = String::from("AzDom_late");
    ir.functions.push(late);
    assert!(ir.has_function("AzDom_late"), "the lists changed, so the lookup scans");
    assert_eq!(ir.functions_for_class("Dom").count(), before + 1);
    assert_eq!(ir.functions_for_class("Dom").last().map(|f| f.c_name.as_str()), Some("AzDom_late"));

    ir.index_names();
    assert!(ir.has_function("AzDom_late"));
    assert_eq!(ir.functions_for_class("Dom").count(), before + 1);
}
