use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, keyset, small_site};

#[test]
fn a_file_says_its_name_version_publisher_and_size_and_stays_where_it_is() {
    let dir = TempDir::new("azproxy-pagefile");
    let path = dir.path().join("My Site.sdt");
    let (bytes, _) = container(&keyset(), [7; 16], 5, &small_site());
    fs::write(&path, &bytes).unwrap();
    let file = read(&path).unwrap();
    assert_eq!((file.version, file.bytes, file.needs_runner, file.needs_database), (5, bytes.len() as u64, false, false));
    assert_eq!(file.publisher.len(), 64);
    assert!(!file.name.is_empty());
    assert_eq!(stamp(&path).unwrap(), (file.bytes, file.modified));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_file_that_moved_one_that_is_damaged_and_one_that_is_no_page_are_told_apart() {
    let dir = TempDir::new("azproxy-pagefile");
    let path = dir.path().join("site.sdt");
    assert_eq!(read(&path).unwrap_err().code, "file-missing");
    assert_eq!(read(dir.path()).unwrap_err().code, "file-missing", "a folder is no file");
    fs::write(&path, b"no zip").unwrap();
    assert_ne!(read(&path).unwrap_err().code, "file-missing");
    let (mut bytes, _) = container(&keyset(), [7; 16], 5, &small_site());
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&path, &bytes).unwrap();
    assert!(read(&path).is_err());
}
