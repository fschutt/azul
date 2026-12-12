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
