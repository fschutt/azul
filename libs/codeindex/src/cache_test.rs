use super::*;
use crate::scan_rust::scan_rust;

fn sample_scan() -> FileScan {
    let mut s = scan_rust(b"//! doc\nuse a::b::{c, d as e};\n/// d\n#[derive(Debug)]\npub struct S { x: u8 }\nimpl S { pub fn f(&self) {} }\nmod m;\n", &Limits::default());
    s.strings.drop_table();
    s
}

fn view<'a>(rel: &'a str, scan: &'a FileScan) -> FileView<'a> {
    FileView { rel, size: 77, mtime_ns: 123_456_789, hash: 0xdead_beef, scan: Some(scan), lang: scan.lang }
}

fn encode_one(scan: &FileScan) -> Vec<u8> {
    encode_files(Path::new("/r"), &Limits::default(), 42, vec![view("src/a.rs", scan)].into_iter())
}

#[test]
fn a_cache_round_trips() {
    let scan = sample_scan();
    let bytes = encode_one(&scan);
    let l = decode(&bytes, Path::new("/r"), &Limits::default()).expect("decode");
    assert_eq!(l.written_ns, 42);
    assert_eq!(l.files.len(), 1);
    let f = &l.files[0];
    assert_eq!((f.rel.as_str(), f.size, f.mtime_ns, f.hash), ("src/a.rs", 77, 123_456_789, 0xdead_beef));
    assert_eq!(f.scan.items, scan.items);
    assert_eq!(f.scan.uses, scan.uses);
    assert_eq!((f.scan.lines, f.scan.bytes, f.scan.notes), (scan.lines, scan.bytes, scan.notes));
    assert_eq!((f.scan.file_doc_start, f.scan.file_doc_end), (scan.file_doc_start, scan.file_doc_end));
    assert_eq!(f.scan.strings.text(f.scan.items[0].name), scan.strings.text(scan.items[0].name));
}

#[test]
fn an_unsaved_buffer_is_written_as_a_stale_record() {
    let scan = sample_scan();
    let v = FileView { rel: "a.rs", size: 0, mtime_ns: 0, hash: 0, scan: None, lang: Lang::Rust };
    let _ = scan;
    let bytes = encode_files(Path::new("/r"), &Limits::default(), 1, vec![v].into_iter());
    let l = decode(&bytes, Path::new("/r"), &Limits::default()).expect("decode");
    assert!(l.files[0].scan.items.is_empty());
    assert_eq!(l.files[0].hash, 0);
}

#[test]
fn every_cut_of_a_cache_is_refused_and_never_crashes() {
    let bytes = encode_one(&sample_scan());
    for cut in 0..bytes.len() {
        assert!(decode(&bytes[..cut], Path::new("/r"), &Limits::default()).is_err(), "cut {}", cut);
    }
}

#[test]
fn a_flipped_byte_anywhere_is_refused() {
    let bytes = encode_one(&sample_scan());
    for i in 0..bytes.len() {
        let mut b = bytes.clone();
        b[i] ^= 0x55;
        assert!(decode(&b, Path::new("/r"), &Limits::default()).is_err(), "byte {}", i);
    }
}

#[test]
fn random_bytes_never_crash_the_reader() {
    let mut seed = 0x1234_5678_9abc_def1u64;
    for round in 0..300 {
        let n = (round * 7) % 400;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            v.push(seed as u8);
        }
        let _ = decode(&v, Path::new("/r"), &Limits::default());
        // a valid header followed by garbage
        let mut w = b"AZCI".to_vec();
        w.extend_from_slice(&CACHE_VERSION.to_le_bytes());
        w.extend_from_slice(&SCANNER_VERSION.to_le_bytes());
        w.extend_from_slice(&v);
        let _ = decode(&w, Path::new("/r"), &Limits::default());
    }
}

#[test]
fn another_version_another_root_or_other_limits_drop_the_cache() {
    let bytes = encode_one(&sample_scan());
    assert!(matches!(decode(&bytes, Path::new("/other"), &Limits::default()), Err(CacheDrop::WrongRoot)));
    let other = Limits { max_file_bytes: 99, ..Limits::default() };
    assert!(matches!(decode(&bytes, Path::new("/r"), &other), Err(CacheDrop::LimitsChanged)));
    let mut old = bytes.clone();
    old[4] = 99;
    assert!(matches!(decode(&old, Path::new("/r"), &Limits::default()), Err(CacheDrop::OldVersion { found: 99 })));
    let mut bad = bytes.clone();
    bad[0] = b'X';
    assert!(matches!(decode(&bad, Path::new("/r"), &Limits::default()), Err(CacheDrop::BadMagic)));
}

#[test]
fn a_lying_cache_is_refused() {
    // a record whose parent points forward passes the checksum (we write it ourselves) but not the checks
    let mut scan = sample_scan();
    let n = scan.items.len();
    scan.items[0].parent = (n + 5) as u32;
    let bytes = encode_one(&scan);
    assert!(matches!(decode(&bytes, Path::new("/r"), &Limits::default()), Err(CacheDrop::Corrupt)));
    let mut scan = sample_scan();
    scan.items[0].name = 9999;
    assert!(matches!(decode(&encode_one(&scan), Path::new("/r"), &Limits::default()), Err(CacheDrop::Corrupt)));
}

#[test]
fn the_cache_file_is_written_whole_or_not_at_all() {
    let t = crate::testutil::TempDir::new("cache_atomic");
    let p = t.join("sub/x.azci");
    write_atomic(&p, b"first", 1).expect("write");
    write_atomic(&p, b"second", 2).expect("write");
    assert_eq!(std::fs::read(&p).expect("read"), b"second");
    let names: Vec<String> = std::fs::read_dir(t.join("sub")).expect("dir").flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(names, vec!["x.azci"], "no temporary file is left");
}

#[test]
fn load_tells_missing_from_unreadable() {
    let t = crate::testutil::TempDir::new("cache_load");
    assert!(matches!(load(&t.join("none.azci"), Path::new("/r"), &Limits::default()), Err(CacheDrop::Missing)));
    t.write("junk.azci", "not a cache");
    assert!(matches!(load(&t.join("junk.azci"), Path::new("/r"), &Limits::default()), Err(CacheDrop::BadMagic)));
}

#[test]
fn the_cache_name_depends_on_the_root() {
    let a = cache_path(Path::new("/c"), Path::new("/r/one"));
    let b = cache_path(Path::new("/c"), Path::new("/r/two"));
    assert_ne!(a, b);
    assert_eq!(a, cache_path(Path::new("/c"), Path::new("/r/one")));
}

#[test]
fn the_identifier_filter_round_trips_and_a_cut_filter_is_dropped() {
    let scan = sample_scan();
    assert!(!scan.bloom.is_empty());
    let bytes = encode_one(&scan);
    let l = decode(&bytes, Path::new("/r"), &Limits::default()).expect("decode");
    assert_eq!(l.files[0].scan.bloom, scan.bloom);
    assert!(crate::bloom::may_contain(&l.files[0].scan.bloom, b"S"));
    for cut in [bytes.len() - 1, bytes.len() / 2, 40] {
        assert!(decode(&bytes[..cut], Path::new("/r"), &Limits::default()).is_err());
    }
}

#[cfg(unix)]
#[path = "../../storage/src/umask_child.rs"]
mod umask_child;

#[cfg(unix)]
#[test]
fn a_cache_file_is_0600_in_folders_of_0700_under_umask_002() {
    use umask_child::{mode_bits, under_umask_002};

    under_umask_002(module_path!(), "a_cache_file_is_0600_in_folders_of_0700_under_umask_002", |base| {
        let path = base.join("cache").join("deep").join("index.azci");
        write_atomic(&path, b"bytes", 1).unwrap();
        assert_eq!(mode_bits(&path), 0o600, "the cache file");
        assert_eq!(mode_bits(path.parent().unwrap()), 0o700, "its folder");
        assert_eq!(mode_bits(path.parent().unwrap().parent().unwrap()), 0o700, "the folder above it");
    });
}
