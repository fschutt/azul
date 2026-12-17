use super::{
    super::config::CodegenConfig,
    generate,
    layout::{blob_field_decl, blob_field_decls, AbiLayout},
};

#[test]
fn a_blob_without_a_float_eightbyte_is_one_integer_array() {
    let l = AbiLayout { size: 12, align: 4 };
    assert_eq!(blob_field_decls(l, &[]), vec![blob_field_decl(l)]);
    assert_eq!(blob_field_decls(l, &[false, false]), vec![blob_field_decl(l)]);
    assert_eq!(blob_field_decl(l), "integer(c_int32_t) :: opaque_(3)");
}

#[test]
fn a_float_eightbyte_is_a_real_component_after_the_integer_words() {
    let small = AbiLayout { size: 12, align: 4 };
    assert_eq!(
        blob_field_decls(small, &[false, true]),
        vec!["integer(c_int32_t) :: opaque_(2)", "real(c_float) :: opaque_1_(1)"]
    );
    let wide = AbiLayout { size: 16, align: 8 };
    assert_eq!(
        blob_field_decls(wide, &[false, true]),
        vec!["integer(c_int64_t) :: opaque_(1)", "real(c_double) :: opaque_1_(1)"]
    );
}

#[test]
fn the_generated_option_of_a_position_returns_its_y_in_a_float_register() {
    let out = generate(super::super::bug_classes::ir(), &CodegenConfig::c_header())
        .expect("fortran codegen");
    let head = "type, bind(C) :: AzOptionLogicalPosition\n";
    let at = out.find(head).expect("the union is generated");
    let body = &out[at..at + out[at..].find("end type").expect("the type ends")];
    assert!(body.contains("integer(c_int32_t) :: opaque_(2)"), "{body}");
    assert!(body.contains("real(c_float) :: opaque_1_(1)"), "{body}");
}
