use super::*;

#[test]
fn the_key_of_a_change_file_is_the_key_of_the_design() {
    assert_eq!(change_key("d-7f3a", 41).as_deref(), Ok("erp/changes/d-7f3a/000000000041.json"));
    assert_eq!(changes_prefix("d-7f3a").as_deref(), Ok("erp/changes/d-7f3a/"));
    assert_eq!(CHANGES_ROOT, "erp/changes/");
}

#[test]
fn a_key_is_read_back_into_the_device_and_the_number() {
    for (device, seq) in [("d-7f3a", 1_u64), ("anna_laptop", 41), ("x", 999_999_999_999)] {
        let key = change_key(device, seq).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(parse_change_key(&key), Some((device.to_string(), seq)));
    }
}

#[test]
fn a_key_that_is_no_change_key_is_not_read() {
    for key in [
        "",
        "erp/changes/",
        "erp/changes/d-1/",
        "erp/changes/d-1/1.json",
        "erp/changes/d-1/000000000000.json",
        "erp/changes/d-1/000000000041.txt",
        "erp/changes/d-1/00000000004a.json",
        "erp/changes/d-1/0000000000041.json",
        "erp/changes/../000000000041.json",
        "erp/changes/a.b/000000000041.json",
        "erp/changes/d-1/sub/000000000041.json",
        "erp/checkpoints/d-1/000000000041.json",
        "changes/d-1/000000000041.json",
    ] {
        assert_eq!(parse_change_key(key), None, "{key}");
    }
}

#[test]
fn a_device_that_would_leave_the_folder_gets_no_key() {
    for device in ["", "..", "a/b", "a b", "a.b", "../x"] {
        assert!(matches!(changes_prefix(device), Err(SyncError::Format(_))), "{device}");
        assert!(matches!(change_key(device, 1), Err(SyncError::Format(_))), "{device}");
    }
    let too_long = "a".repeat(65);
    assert!(change_key(&too_long, 1).is_err());
}

#[test]
fn the_first_number_is_one() {
    assert!(matches!(change_key("d-1", 0), Err(SyncError::Format(_))));
}

#[test]
fn the_keys_of_one_device_sort_in_the_order_of_the_numbers() {
    let mut keys: Vec<String> =
        [10_u64, 2, 100, 1].iter().filter_map(|seq| change_key("d-1", *seq).ok()).collect();
    keys.sort();
    let seqs: Vec<u64> = keys.iter().filter_map(|key| parse_change_key(key)).map(|(_, seq)| seq).collect();
    assert_eq!(seqs, vec![1, 2, 10, 100]);
}

#[test]
fn a_folder_is_used_through_a_trait_object() {
    fn write(folder: &mut dyn ChangeFolder, key: &str) -> Result<(), SyncError> {
        folder.put(key, b"{}")
    }
    fn count(folder: &dyn ChangeFolder, prefix: &str) -> Result<usize, SyncError> {
        Ok(folder.list(prefix)?.len())
    }
    let mut folder = MemFolder::new();
    assert!(folder.is_empty());
    assert_eq!(write(&mut folder, "erp/changes/d-1/000000000001.json"), Ok(()));
    assert_eq!(write(&mut folder, "erp/changes/d-2/000000000001.json"), Ok(()));
    assert_eq!(count(&folder, "erp/changes/d-1/"), Ok(1));
    assert_eq!(count(&folder, CHANGES_ROOT), Ok(2));
    assert_eq!(count(&folder, "erp/checkpoints/"), Ok(0));
    assert_eq!(folder.len(), 2);
}

#[test]
fn a_fake_folder_lists_in_order_replaces_and_says_what_is_missing() {
    let mut folder = MemFolder::new();
    for key in ["b/2", "a/1", "b/1"] {
        assert_eq!(folder.put(key, key.as_bytes()), Ok(()));
    }
    assert_eq!(folder.list("b/"), Ok(vec!["b/1".to_string(), "b/2".to_string()]));
    assert_eq!(folder.put("a/1", b"new"), Ok(()));
    assert_eq!(folder.get("a/1"), Ok(b"new".to_vec()));
    assert_eq!(folder.len(), 3);
    match folder.get("c/1") {
        Err(SyncError::Folder(why)) => assert!(why.contains("`c/1`"), "{why}"),
        other => panic!("{other:?}"),
    }
}
