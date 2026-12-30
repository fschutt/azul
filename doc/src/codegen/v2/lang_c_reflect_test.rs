//! What `AZ_REFLECT` of `azul.h` does with the app's data: the borrow and the number of a type.

/// The macro `AZ_REFLECT_FULL` out of the real `azul.h`.
fn reflect_macro() -> String {
    let api = crate::api::ApiData::from_str(include_str!("../../../../api.json"))
        .expect("api.json parses");
    let header = super::super::generate_c_header(&api).expect("azul.h generates");
    let start = header
        .find("#define AZ_REFLECT_FULL(")
        .expect("the macro is in the header");
    let text = &header[start..];
    text[..text.find("__cplusplus").expect("the macro ends")].to_owned()
}

/// Two threads asked `canBeSharedMut`, both heard yes, and both took the writable pointer.
#[test]
fn a_downcast_takes_the_borrow_in_the_call_that_asks_for_it() {
    let text = reflect_macro();
    assert!(text.contains("AzRefCount_tryBorrow(&refany->sharing_info) != AzBorrowAnswer_Taken"));
    assert!(text.contains("AzRefCount_tryBorrowMut(&refany->sharing_info) != AzBorrowAnswer_Taken"));
    for two_steps in ["canBeShared", "increaseRef"] {
        assert!(!text.contains(two_steps), "{two_steps}");
    }
}

/// `/OPT:ICF` of Microsoft's linker may give two equal constants one address: then `User` and
/// `Invoice` are one type.
#[test]
fn the_number_of_a_type_is_the_address_of_something_writable() {
    let text = reflect_macro();
    assert!(
        text.contains("static uint64_t structName##_RttiTypePtrId = 0;"),
        "{text}"
    );
}
