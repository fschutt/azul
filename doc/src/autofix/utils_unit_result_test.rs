//! `Result<(), E>` has the name `ResultVoidE`: the unit type is `Void` in the C API.

use super::{normalize_generic_type, GenericTypeInfo};

#[test]
fn a_result_of_the_unit_type_is_a_result_of_void() {
    let (name, info) = normalize_generic_type("Result<(), SyncError>");
    assert_eq!(name, "ResultVoidSyncError");
    match info {
        Some(GenericTypeInfo::Result { ok_type, err_type, normalized_name }) => {
            assert_eq!(ok_type, "Void");
            assert_eq!(err_type, "SyncError");
            assert_eq!(normalized_name, "ResultVoidSyncError");
        }
        other => panic!("not a result: {other:?}"),
    }
}

#[test]
fn the_spacing_of_a_token_stream_does_not_change_the_name() {
    let (name, _) = normalize_generic_type("Result < ( ) , AzString >");
    assert_eq!(name, "ResultVoidAzString");
}

#[test]
fn a_result_of_a_named_type_keeps_its_name() {
    let (name, _) = normalize_generic_type("Result<StorageBytes, SyncError>");
    assert_eq!(name, "ResultStorageBytesSyncError");
}
