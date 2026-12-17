use super::{super::config::CodegenConfig, generate};

#[test]
fn a_union_with_floats_in_its_second_eightbyte_is_declared_with_a_float_word() {
    let out = generate(super::super::bug_classes::ir(), &CodegenConfig::c_header())
        .expect("ocaml codegen");
    let word = |ffi: &str, i: usize| -> String {
        let head = format!("let _{ffi}_blob_{i} = field {ffi} \"blob_{i}\" ");
        let at = out
            .find(&head)
            .unwrap_or_else(|| panic!("`{head}` is not generated"));
        out[at + head.len()..]
            .lines()
            .next()
            .expect("a type follows")
            .to_string()
    };
    assert_eq!(word("az_option_logical_position", 0), "uint32_t");
    assert_eq!(word("az_option_logical_position", 1), "uint32_t");
    assert_eq!(word("az_option_logical_position", 2), "float");
    assert_eq!(word("az_option_logical_size", 2), "float");
    assert_eq!(word("az_option_f32", 0), "uint32_t");
    assert_eq!(word("az_option_f32", 1), "uint32_t");
}
