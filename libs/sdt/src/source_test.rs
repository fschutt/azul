use super::*;

#[test]
fn a_slice_is_read_at_an_offset() {
    let bytes = b"0123456789".to_vec();
    let mut buf = [0u8; 4];
    bytes.read_at(3, &mut buf).unwrap();
    assert_eq!(&buf, b"3456");
    assert_eq!(ReadAt::len(&bytes).unwrap(), 10);
}

#[test]
fn a_read_past_the_end_is_an_error_not_a_panic() {
    let bytes = b"0123456789".to_vec();
    let mut buf = [0u8; 4];
    assert_eq!(bytes.read_at(8, &mut buf).unwrap_err().code, "sdt-io");
    assert_eq!(bytes.read_at(u64::MAX, &mut buf).unwrap_err().code, "sdt-io");
    assert!(bytes.read_at(10, &mut []).is_ok());
}

#[test]
fn a_vec_is_content() {
    let content = b"abc".to_vec();
    assert_eq!(Content::len(&content).unwrap(), 3);
    assert_eq!(content.read().unwrap(), b"abc");
}

#[test]
fn a_missing_file_is_an_io_error() {
    let missing = DiskFile(PathBuf::from("/this/path/does/not/exist/for/azlin-sdt"));
    assert_eq!(Content::len(&missing).unwrap_err().code, "sdt-io");
    assert_eq!(missing.read().unwrap_err().code, "sdt-io");
    assert_eq!(FileSource::open(std::path::Path::new("/this/path/does/not/exist/for/azlin-sdt")).unwrap_err().code, "sdt-io");
}

mod plain_file {
    use azul_storage::testing::TempDir;

    use super::*;

    #[test]
    fn a_plain_file_is_read_whole() {
        let dir = TempDir::new("sdt-source");
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        assert_eq!(read_plain_file(&path, Some(5), 1024).unwrap(), b"hello");
        assert_eq!(read_plain_file(&path, None, 5).unwrap(), b"hello");
        assert_eq!(DiskFile(path).read().unwrap(), b"hello");
    }

    #[test]
    fn a_file_of_another_length_than_the_walk_saw_has_changed() {
        let dir = TempDir::new("sdt-source");
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"hello world").unwrap();
        let error = read_plain_file(&path, Some(5), 1024).unwrap_err();
        assert_eq!(error.code, "sdt-input-changed");
        assert!(error.detail.contains("a.txt"), "{error}");
    }

    #[test]
    fn a_file_over_the_cap_is_refused_with_the_setting_that_raises_it() {
        let dir = TempDir::new("sdt-source");
        let path = dir.path().join("big.bin");
        std::fs::write(&path, vec![7u8; 100]).unwrap();
        let error = read_plain_file(&path, None, 50).unwrap_err();
        assert_eq!(error.code, "sdt-too-large");
        assert!(error.detail.contains("--limit entry-bytes="), "{error}");
        assert!(error.detail.contains("big.bin"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_put_where_a_file_was_is_refused_naming_the_path() {
        let dir = TempDir::new("sdt-source");
        let target = dir.path().join("outside.txt");
        std::fs::write(&target, b"secret").unwrap();
        let path = dir.path().join("a.txt");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let error = read_plain_file(&path, None, 1024).unwrap_err();
        assert_eq!(error.code, "sdt-folder-link");
        assert!(error.detail.contains("a.txt"), "{error}");
        assert_eq!(DiskFile(path).read().unwrap_err().code, "sdt-folder-link");
    }

    #[test]
    fn a_folder_is_no_file() {
        let dir = TempDir::new("sdt-source");
        let error = read_plain_file(dir.path(), None, 1024).unwrap_err();
        assert!(error.code == "sdt-folder-kind" || error.code == "sdt-io", "{error}");
    }
}
