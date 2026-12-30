use super::*;

/// `/OPT:ICF` of Microsoft's linker may give two equal constants one address: then
/// `downcast_ref<User>()` says yes to an `Invoice`.
#[test]
fn the_number_of_a_type_is_the_address_of_something_writable() {
    let macro_text = generate_reflect_macro(CppStandard::Cpp03);
    assert!(macro_text.contains("    static uint64_t structName##_type_id_storage = 0;"));
    for standard in [
        CppStandard::Cpp11,
        CppStandard::Cpp14,
        CppStandard::Cpp17,
        CppStandard::Cpp20,
    ] {
        let templates = generate_template_reflection(standard);
        assert!(templates.contains("struct type_id_holder { static uint64_t value; };"));
        assert!(templates.contains("    uint64_t type_id_holder<T>::value = 0;"));
    }
}
