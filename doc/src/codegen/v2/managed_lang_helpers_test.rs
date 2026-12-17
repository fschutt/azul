use super::super::bug_classes::ir;
use super::*;

/// The arguments of the API function with the C name `c_name`.
fn args_of(c_name: &str) -> &'static [FunctionArg] {
    &ir()
        .find_function(c_name)
        .unwrap_or_else(|| panic!("no function {c_name}"))
        .args
}

/// The first argument of any API function whose type is `type_name`.
fn arg_typed(type_name: &str) -> &'static FunctionArg {
    ir().functions
        .iter()
        .flat_map(|f| f.args.iter())
        .find(|a| a.type_name.trim() == type_name)
        .unwrap_or_else(|| panic!("no function takes a {type_name}"))
}

#[test]
fn a_read_only_slice_of_numbers_or_of_a_class_is_an_array_for_the_jvm_bindings() {
    let nodes = &args_of("AzTessellatedSvgNode_fromNodes")[0];
    assert_eq!(
        borrowed_slice_items(nodes, ir()),
        Some(VecItems::Wrapper("TessellatedSvgNode".to_string()))
    );
    let null_image = args_of("AzImageRef_nullImage");
    assert_eq!(
        borrowed_slice_items(&null_image[3], ir()),
        Some(VecItems::Prim("u8".to_string()))
    );
    assert_eq!(borrowed_slice_items(&null_image[0], ir()), None, "a number is no slice");
    assert_eq!(
        borrowed_slice_items(arg_typed("U8VecRefMut"), ir()),
        None,
        "a slice the callee writes stays raw"
    );
    assert_eq!(
        borrowed_slice_items(arg_typed("RefstrVecRef"), ir()),
        None,
        "a slice of borrowed strings has no array form"
    );
}

#[test]
fn a_payload_of_value_classes_is_passed_as_its_fields() {
    let payload = payload_of_value_classes("StyleTransformTranslate2D", ir())
        .expect("a plain struct of two value classes");
    let fields: Vec<&str> = payload.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(fields, ["x", "y"]);
    assert!(payload_of_value_classes("PixelValue", ir()).is_none(), "a class has a wrapper");
    assert!(payload_of_value_classes("Dom", ir()).is_none(), "a class owns native resources");
}

#[test]
fn the_core_form_of_a_callback_is_converted_by_its_callback_kind() {
    assert_eq!(
        kind_converting_to("CoreRenderImageCallback", ir()),
        Some(("RenderImageCallback".to_string(), "to_core".to_string()))
    );
    assert_eq!(
        kind_converting_to("CoreCallback", ir()),
        Some(("Callback".to_string(), "to_core".to_string()))
    );
    assert_eq!(kind_converting_to("U8Vec", ir()), None);
}
