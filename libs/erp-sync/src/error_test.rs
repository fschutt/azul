use super::*;

#[test]
fn an_error_says_what_is_wrong_in_a_sentence() {
    assert_eq!(
        SyncError::Format("`seq` is missing".to_string()).to_string(),
        "the change file does not fit: `seq` is missing"
    );
    assert_eq!(
        SyncError::TooLarge { bytes: 1_048_577, cap: 1_048_576 }.to_string(),
        "the change file is 1048577 bytes, over the cap of 1048576 bytes"
    );
    assert!(SyncError::Folder("no space left".to_string()).to_string().contains("no space left"));
}

#[test]
fn the_errors_of_the_layers_below_become_sync_errors() {
    let not_built: SyncError = ErpError::not_built("publish", "L4").into();
    assert_eq!(not_built, SyncError::NotBuilt(ErpError::not_built("publish", "L4")));
    assert!(not_built.to_string().contains("lane L4"));
    let db: SyncError = DbError::Busy.into();
    assert_eq!(db, SyncError::Db(DbError::Busy));
    let boxed: Box<dyn std::error::Error> = Box::new(db);
    assert!(boxed.to_string().contains("in use"));
}
