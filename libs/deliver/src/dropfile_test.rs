use serde_json::{json, Value};

use super::{load_drop, MAX_FILE_BYTES};
use crate::test_storage::Storage;

#[test]
fn the_file_reads_back() {
    let dropped = Storage::new(1).dropped;
    let text = dropped.to_json();
    assert_eq!(load_drop(text.as_bytes()), Ok(dropped.clone()));
    assert_eq!(dropped.key_id().len(), 32);
}

#[test]
fn a_file_that_lacks_something_is_refused_with_the_name_of_the_field() {
    let good: Value = serde_json::from_str(&Storage::new(1).dropped.to_json()).unwrap();
    let with = |change: &dyn Fn(&mut Value)| {
        let mut file = good.clone();
        change(&mut file);
        load_drop(file.to_string().as_bytes()).unwrap_err()
    };
    assert_eq!(with(&|f| f["storage"]["root"] = json!("00")), "drop-file-bad:storage.root");
    assert_eq!(with(&|f| f["storage"]["cluster"] = json!("")), "drop-file-bad:storage.cluster");
    assert_eq!(with(&|f| f["space"] = json!("")), "drop-file-bad:space");
    assert_eq!(with(&|f| f["request"] = json!("AB".repeat(16))), "drop-file-bad:request");
    assert_eq!(with(&|f| f["key"] = json!("AAAA")), "drop-suite-unknown:0");
    assert_eq!(with(&|f| f["key"] = json!("%")), "drop-file-bad:key");
    // a file of a drive in a bucket, and one of a later version
    assert_eq!(with(&|f| f["version"] = json!(1)), "drop-file-bad:version");
    assert_eq!(with(&|f| f["version"] = json!(3)), "drop-file-bad:version");
    assert_eq!(load_drop(b"{"), Err("drop-file-bad:json".to_string()));
    assert_eq!(load_drop(&vec![b' '; MAX_FILE_BYTES + 1]), Err("drop-file-bad:size".to_string()));
}
