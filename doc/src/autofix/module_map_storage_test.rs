//! Where the types of the Sync SDK go when `autofix add` makes them. They are in `storage`, with
//! the Vec, Option, Result and Error types in the modules of those kinds.

use super::new_type_module;

const SDK: &str = "azul_storage_sdk::types::";

#[test]
fn the_names_the_keywords_would_take_elsewhere_go_to_storage() {
    for name in [
        "SyncFolder",
        "SyncClient",
        "SyncMode",
        "SyncResolution",
        "SyncStatus",
        "SyncProblem",
        "SyncProblemCode",
        "SyncErrorKind",
        "StorageDriveCallback",
        "StorageFileEntry",
        "StorageSyncEvent",
        "StorageLink",
    ] {
        let (module, guess) = new_type_module(name, &format!("{SDK}{name}"));
        assert_eq!(module, "storage", "{name}");
        assert!(!guess, "{name} is placed by a rule, not guessed");
    }
}

#[test]
fn the_structural_names_keep_the_module_of_their_kind() {
    assert_eq!(new_type_module("SyncError", &format!("{SDK}SyncError")).0, "error");
    assert_eq!(new_type_module("ResultStorageBytesSyncError", &format!("{SDK}X")).0, "error");
    assert_eq!(new_type_module("SyncProblemVec", &format!("{SDK}SyncProblemVec")).0, "vec");
}
