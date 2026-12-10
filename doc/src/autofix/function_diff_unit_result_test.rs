//! A method that returns `Result<(), E>` has the return type `ResultVoidE` in api.json.

use super::convert_return_type_for_ffi_inner;

#[test]
fn a_method_that_returns_a_result_of_the_unit_type_returns_a_result_of_void() {
    let (name, converted) = convert_return_type_for_ffi_inner("Result<(), SyncError>", "StorageSpace");
    assert_eq!(name, "ResultVoidSyncError");
    assert!(converted, "the value is converted with `.into()`");
}

#[test]
fn a_method_that_returns_a_result_of_a_type_keeps_its_name() {
    let (name, _) = convert_return_type_for_ffi_inner("Result<StorageBytes, SyncError>", "StorageSpace");
    assert_eq!(name, "ResultStorageBytesSyncError");
}
