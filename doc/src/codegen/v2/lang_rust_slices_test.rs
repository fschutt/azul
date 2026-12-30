//! The Rust binding is safe code for its caller: no method takes a pointer and a length apart.

/// The Rust binding for a dynamic library, from the real `api.json`.
fn binding() -> String {
    let api = crate::api::ApiData::from_str(include_str!("../../../../api.json"))
        .expect("api.json parses");
    super::super::generate_dll_dynamic(&api).expect("the binding generates")
}

#[test]
fn a_list_goes_in_as_a_slice_and_not_as_a_pointer_with_a_number_beside_it() {
    let text = binding();
    for method in [
        "pub fn from_utf8(items: &[u8]) -> AzString",
        "pub fn copy_from_bytes(items: &[u8]) -> AzU8Vec",
        "pub fn copy_from_ptr(items: &[AzDom]) -> AzDomVec",
        "pub fn from_c_str(text: &core::ffi::CStr) -> AzString",
    ] {
        assert!(text.contains(method), "{method}");
    }
    assert!(text.contains("AzString_fromUtf8(items.as_ptr(), items.len())"));
    assert!(text.contains("AzU8Vec_copyFromBytes(items.as_ptr(), 0, items.len())"));
    let apart: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("pub fn ") && line.contains("ptr: &"))
        .filter(|line| line.contains("len: usize"))
        .collect();
    assert!(apart.is_empty(), "{apart:#?}");
}

/// An empty vec of the library can have a null pointer; a slice of it is undefined behaviour.
#[test]
fn a_vec_with_a_null_pointer_is_an_empty_slice() {
    let text = binding();
    let from_raw = text
        .matches("unsafe { core::slice::from_raw_parts(self.ptr, self.len) }")
        .count();
    let guarded = text
        .matches("if self.ptr.is_null() || self.len == 0 { return &[]; }")
        .count();
    assert!(from_raw > 0);
    assert_eq!(from_raw, guarded);
    assert!(!text.contains("from_raw_parts(self.vec.ptr"));
}
