use super::*;
use crate::testutil::*;

fn opts(cache: &TempDir) -> Options {
    Options { cache_dir: cache.join("cache"), threads: 2, ..Options::default() }
}

fn quiet() -> impl Fn(Progress) {
    |_p| {}
}

fn names(ix: &Index, root: usize) -> Vec<String> {
    let r = &ix.roots[root];
    let mut v = Vec::new();
    for f in r.files.iter().filter(|f| !f.removed) {
        for it in &f.scan.items {
            v.push(format!("{}:{}", f.rel, f.scan.strings.text(it.name)));
        }
    }
    v.sort();
    v
}

fn project(t: &TempDir) {
    t.write("proj/Cargo.toml", "[package]\nname = \"p\"\n");
    t.write("proj/src/lib.rs", "pub mod a;\npub fn top() {}\npub struct S { pub x: u8 }\n");
    t.write("proj/src/a.rs", "pub fn in_a() {}\n");
    t.write("proj/cmd/main.go", "package main\n\nfunc main() {}\n\ntype Server struct{ Addr string }\n");
}

#[test]
fn a_cold_open_scans_everything_and_writes_the_cache() {
    let t = TempDir::new("ix_cold");
    project(&t);
    let ix = Index::open(&[t.join("proj")], &opts(&t), &quiet());
    let s = ix.stats();
    assert!(s.cold);
    assert_eq!(s.files, 3);
    assert_eq!(s.scanned_files, 3);
    assert_eq!(s.reused_files, 0);
    assert!(s.cache_bytes > 0);
    assert_eq!(names(&ix, 0), vec!["cmd/main.go:Addr", "cmd/main.go:Server", "cmd/main.go:main", "cmd/main.go:main", "src/a.rs:in_a", "src/lib.rs:S", "src/lib.rs:a", "src/lib.rs:top", "src/lib.rs:x"]);
    let cache_files: Vec<_> = std::fs::read_dir(t.join("cache")).expect("cache dir").flatten().collect();
    assert_eq!(cache_files.len(), 1);
}

#[test]
fn a_warm_open_reads_the_cache_and_scans_nothing() {
    let t = TempDir::new("ix_warm");
    project(&t);
    let o = opts(&t);
    let first = Index::open(&[t.join("proj")], &o, &quiet());
    // the files are younger than the racy window: let it pass by writing the cache later
    std::thread::sleep(std::time::Duration::from_millis(2100));
    let mut first = first;
    first.save();
    let second = Index::open(&[t.join("proj")], &o, &quiet());
    let s = second.stats();
    assert!(!s.cold);
    assert_eq!(s.scanned_files, 0, "notes: {:?}", second.notes());
    assert_eq!(s.reused_files, 3);
    assert_eq!(names(&first, 0), names(&second, 0));
}

#[test]
fn a_changed_new_and_deleted_file_are_picked_up() {
    let t = TempDir::new("ix_changes");
    project(&t);
    let o = opts(&t);
    let mut ix = Index::open(&[t.join("proj")], &o, &quiet());
    std::thread::sleep(std::time::Duration::from_millis(2100));
    ix.save();
    t.write("proj/src/a.rs", "pub fn in_a() {}\npub fn also_in_a() {}\n");
    t.write("proj/src/new.rs", "pub fn brand_new() {}\n");
    std::fs::remove_file(t.join("proj/cmd/main.go")).expect("remove");
    let ix = Index::open(&[t.join("proj")], &o, &quiet());
    let s = ix.stats();
    assert_eq!(s.scanned_files, 2);
    assert_eq!(s.reused_files, 1);
    assert_eq!(s.files, 3);
    let n = names(&ix, 0);
    assert!(n.contains(&"src/a.rs:also_in_a".to_string()));
    assert!(n.contains(&"src/new.rs:brand_new".to_string()));
    assert!(!n.iter().any(|x| x.starts_with("cmd/")));
}

#[test]
fn a_file_rewritten_with_the_same_size_in_the_same_second_is_still_seen() {
    let t = TempDir::new("ix_racy");
    t.write("r/a.rs", "fn aaaa() {}\n");
    let o = opts(&t);
    let _ = Index::open(&[t.join("r")], &o, &quiet());
    t.write("r/a.rs", "fn bbbb() {}\n");
    let ix = Index::open(&[t.join("r")], &o, &quiet());
    assert_eq!(names(&ix, 0), vec!["a.rs:bbbb"]);
}

#[test]
fn a_corrupt_or_old_cache_is_dropped_and_rebuilt() {
    let t = TempDir::new("ix_corrupt");
    project(&t);
    let o = opts(&t);
    let ix = Index::open(&[t.join("proj")], &o, &quiet());
    let cache_file = ix.roots[0].cache_file.clone();
    let good = std::fs::read(&cache_file).expect("cache");
    drop(ix);
    for (label, bytes) in [
        ("flipped", { let mut b = good.clone(); let m = b.len() / 2; b[m] ^= 0xff; b }),
        ("truncated", good[..good.len() / 2].to_vec()),
        ("empty", Vec::new()),
        ("garbage", b"this is not a cache at all".to_vec()),
    ] {
        std::fs::write(&cache_file, &bytes).expect("write");
        let ix = Index::open(&[t.join("proj")], &o, &quiet());
        assert_eq!(ix.stats().files, 3, "{}", label);
        assert_eq!(ix.stats().scanned_files, 3, "{}", label);
        assert!(ix.notes().iter().any(|n| matches!(n, Note::CacheDropped { .. })), "{}: {:?}", label, ix.notes());
        // and the cache is whole again
        let l = cache::load(&cache_file, &ix.roots[0].path, &ix.limits);
        assert!(l.is_ok(), "{}", label);
    }
}

#[test]
fn caches_of_different_roots_are_different_files() {
    let t = TempDir::new("ix_roots");
    t.write("one/a.rs", "pub fn one() {}\n");
    t.write("two/b.go", "package two\n\nfunc Two() {}\n");
    let o = opts(&t);
    let ix = Index::open(&[t.join("one"), t.join("two")], &o, &quiet());
    assert_eq!(ix.stats().roots, 2);
    assert_ne!(ix.roots[0].cache_file, ix.roots[1].cache_file);
    assert_eq!(std::fs::read_dir(t.join("cache")).expect("dir").count(), 2);
    assert_eq!(names(&ix, 0), vec!["a.rs:one"]);
    assert_eq!(names(&ix, 1), vec!["b.go:Two", "b.go:two"]);
}

#[test]
fn an_unsaved_buffer_overlays_the_file_and_is_not_persisted() {
    let t = TempDir::new("ix_overlay");
    t.write("r/a.rs", "pub fn on_disk() {}\n");
    let o = opts(&t);
    let mut ix = Index::open(&[t.join("r")], &o, &quiet());
    ix.update_file(&t.join("r/a.rs"), Some("pub fn in_buffer() {}\npub fn another() {}\n"));
    assert_eq!(names(&ix, 0), vec!["a.rs:another", "a.rs:in_buffer"]);
    ix.save();
    let ix2 = Index::open(&[t.join("r")], &o, &quiet());
    assert_eq!(names(&ix2, 0), vec!["a.rs:on_disk"], "the buffer is not in the cache");
    // reading the disk again drops the overlay
    ix.update_file(&t.join("r/a.rs"), None);
    assert_eq!(names(&ix, 0), vec!["a.rs:on_disk"]);
}

#[test]
fn update_file_adds_a_new_file_and_removes_a_deleted_one() {
    let t = TempDir::new("ix_update");
    t.write("r/a.rs", "pub fn a() {}\n");
    let o = opts(&t);
    let mut ix = Index::open(&[t.join("r")], &o, &quiet());
    let p = t.write("r/sub/b.rs", "pub fn b() {}\n");
    ix.update_file(&p, None);
    assert_eq!(names(&ix, 0), vec!["a.rs:a", "sub/b.rs:b"]);
    std::fs::remove_file(&p).expect("remove");
    ix.update_file(&p, None);
    assert_eq!(names(&ix, 0), vec!["a.rs:a"]);
    // a path outside every root, and a file of another language, are ignored
    ix.update_file(Path::new("/nowhere/x.rs"), Some("fn x() {}"));
    ix.update_file(&t.join("r/notes.txt"), Some("fn y() {}"));
    assert_eq!(names(&ix, 0), vec!["a.rs:a"]);
    // the name map follows the files
    let key = name_key(b"b");
    assert!(!ix.roots[0].by_name.contains_key(&key));
    assert!(ix.roots[0].by_name.contains_key(&name_key(b"a")));
}

#[test]
fn the_name_map_lists_every_item_of_a_name() {
    let t = TempDir::new("ix_names");
    t.write("r/a.rs", "pub struct A;\nimpl A { pub fn new() -> A { A } }\n");
    t.write("r/b.rs", "pub struct B;\nimpl B { pub fn new() -> B { B } }\n");
    let ix = Index::open(&[t.join("r")], &opts(&t), &quiet());
    let v = ix.roots[0].by_name.get(&name_key(b"new")).expect("new");
    assert_eq!(v.len(), 2);
    assert!(ix.roots[0].by_name.get(&name_key(b"A")).map(|v| v.len()).unwrap_or(0) == 1, "impl A is not a name of A");
}

#[test]
fn big_binary_and_unreadable_files_are_left_out_with_a_note() {
    let t = TempDir::new("ix_limits");
    t.write("r/ok.rs", "pub fn ok() {}\n");
    t.write("r/big.rs", &"// pad\n".repeat(2000));
    t.write_bytes("r/bin.rs", b"\x7fELF\x00\x00\x01\x02 not source \x00");
    let o = Options { max_file_bytes: 4000, ..opts(&t) };
    let ix = Index::open(&[t.join("r")], &o, &quiet());
    assert_eq!(names(&ix, 0), vec!["ok.rs:ok"]);
    assert!(ix.notes().iter().any(|n| matches!(n, Note::Walk { note: WalkNote::FileTooLarge { .. }, .. })));
    assert!(ix.notes().iter().any(|n| matches!(n, Note::Binary { rel, .. } if rel == "bin.rs")));
}

#[test]
fn scan_limits_are_reported_per_file() {
    let t = TempDir::new("ix_scan_limits");
    let mut src = String::new();
    for i in 0..50 {
        src.push_str(&format!("fn f{}() {{}}\n", i));
    }
    t.write("r/many.rs", &src);
    let o = Options { max_items_per_file: 10, ..opts(&t) };
    let ix = Index::open(&[t.join("r")], &o, &quiet());
    assert_eq!(ix.stats().items, 10);
    assert!(ix.notes().iter().any(|n| matches!(n, Note::ScanLimit { rel, bits, .. } if rel == "many.rs" && bits & N_ITEMS_CAPPED != 0)));
}

#[test]
fn the_file_cap_of_a_root_is_reported() {
    let t = TempDir::new("ix_filecap");
    for i in 0..20 {
        t.write(&format!("r/f{:02}.rs", i), "fn a() {}\n");
    }
    let o = Options { max_files_per_root: 5, ..opts(&t) };
    let ix = Index::open(&[t.join("r")], &o, &quiet());
    assert_eq!(ix.stats().files, 5);
    assert!(ix.notes().iter().any(|n| matches!(n, Note::Walk { note: WalkNote::TooManyFiles { cap: 5 }, .. })));
}

#[test]
fn an_empty_cache_dir_means_no_cache() {
    let t = TempDir::new("ix_nocache");
    t.write("r/a.rs", "fn a() {}\n");
    let ix = Index::open(&[t.join("r")], &Options { threads: 1, ..Options::default() }, &quiet());
    assert_eq!(ix.stats().files, 1);
    assert_eq!(ix.stats().cache_bytes, 0);
}

#[test]
fn a_missing_root_is_an_empty_root() {
    let t = TempDir::new("ix_missing_root");
    let ix = Index::open(&[t.join("nope")], &opts(&t), &quiet());
    assert_eq!(ix.stats().files, 0);
    assert_eq!(ix.stats().roots, 1);
}

#[test]
fn progress_is_reported_and_ends_with_ready() {
    let t = TempDir::new("ix_progress");
    project(&t);
    let seen = std::sync::Mutex::new(Vec::new());
    let cb = |p: Progress| seen.lock().expect("lock").push(p.phase);
    let _ = Index::open(&[t.join("proj")], &opts(&t), &cb);
    let v = seen.lock().expect("lock");
    assert_eq!(v.first(), Some(&Phase::Walk));
    assert_eq!(v.last(), Some(&Phase::Ready));
    assert!(v.contains(&Phase::Scan) && v.contains(&Phase::Save));
}

#[test]
fn the_index_can_be_shared_between_threads() {
    fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<Index>();
}

#[test]
fn updating_one_file_is_fast() {
    let t = TempDir::new("ix_speed");
    let mut src = String::new();
    for i in 0..300 {
        src.push_str(&format!("/// Doc {}.\npub fn function_{}(a: u32, b: &str) -> Option<u32> {{\n    let x = a + {};\n    Some(x)\n}}\n\n", i, i, i));
    }
    let lines = src.lines().count();
    assert!(lines >= 1500);
    t.write("r/big.rs", &src);
    let mut ix = Index::open(&[t.join("r")], &opts(&t), &quiet());
    let p = t.join("r/big.rs");
    let start = std::time::Instant::now();
    let rounds = 50;
    for _ in 0..rounds {
        ix.update_file(&p, Some(&src));
        let _ = ix.roots[0].files.len();
        // a different text each time, so the hash never short-circuits
        src.push(' ');
    }
    let per_k = start.elapsed().as_secs_f64() * 1000.0 / rounds as f64 / (lines as f64 / 1000.0);
    // a debug build is slow: the bound is generous, the release bench holds the real number
    assert!(per_k < 20.0, "{} ms per 1000 lines", per_k);
}

#[test]
fn the_text_of_an_unsaved_buffer_is_kept_until_the_file_is_read_from_disk_again() {
    let t = TempDir::new("ix_overlay_text");
    t.write("r/Cargo.toml", "[package]\nname = \"r\"\n");
    t.write("r/a.rs", "pub fn on_disk() {}\n");
    let mut ix = Index::open(&[t.join("r")], &opts(&t), &quiet());
    let p = t.join("r/a.rs");
    ix.update_file(&p, Some("pub fn in_buffer() {}\n"));
    assert_eq!(ix.kept_text(0, 0), Some(&b"pub fn in_buffer() {}\n"[..]));
    ix.update_file(&p, None);
    assert_eq!(ix.kept_text(0, 0), None);
}

#[test]
fn buffers_over_the_cap_are_scanned_but_their_text_is_not_kept_and_a_note_says_so() {
    let t = TempDir::new("ix_overlay_cap");
    t.write("r/Cargo.toml", "[package]\nname = \"r\"\n");
    t.write("r/a.rs", "pub fn a() {}\n");
    let mut ix = Index::open(&[t.join("r")], &opts(&t), &quiet());
    let line = "// padding padding padding padding padding padding padding\n";
    let big = line.repeat(3 * 1024 * 1024 / line.len());
    let n = crate::limits::MAX_OVERLAY_BYTES / big.len() + 2;
    for i in 0..n {
        let text = format!("pub fn f{}() {{}}\n{}", i, big);
        ix.update_file(&t.join(&format!("r/b{}.rs", i)), Some(&text));
    }
    let dropped = ix.notes().iter().filter(|x| matches!(x, Note::OverlayTextDropped { .. })).count();
    assert!(dropped >= 1 && dropped < n, "{} of {}", dropped, n);
    let kept: usize = ix.roots[0].files.iter().map(|f| f.text.as_ref().map_or(0, |x| x.len())).sum();
    assert!(kept <= crate::limits::MAX_OVERLAY_BYTES);
    // the scan is there for every buffer
    let last = format!(":f{}", n - 1);
    assert!(names(&ix, 0).iter().any(|x| x.ends_with(&last)));
}
