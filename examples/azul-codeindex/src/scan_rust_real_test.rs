//! The scanner on real files: every file of azul's own `css`, `core` and this crate. All of them
//! compile, so the scanner must find no unclosed group, and every item must be consistent with its
//! text.

use super::limits::Limits;
use super::model::*;
use super::scan_rust::*;
use super::walk::*;
use std::path::PathBuf;

/// The root of the repository: the manifest folder of this crate is `examples/azul-codeindex`.
fn repo_root() -> PathBuf {
    if let Ok(m) = std::env::var("CARGO_MANIFEST_DIR") {
        let p = PathBuf::from(m);
        if let Some(r) = p.parent().and_then(|x| x.parent()) {
            if r.join("Cargo.lock").exists() {
                return r.to_path_buf();
            }
        }
    }
    let mut d = std::env::current_dir().expect("cwd");
    loop {
        if d.join("Cargo.lock").exists() && d.join("examples").exists() {
            return d;
        }
        if !d.pop() {
            panic!("no repository root above the working directory");
        }
    }
}

fn rust_files(dirs: &[&str]) -> Vec<FileEntry> {
    let root = repo_root();
    let mut v = Vec::new();
    for d in dirs {
        let w = walk(&root.join(d), &WalkOpts::default());
        v.extend(w.files.into_iter().filter(|f| f.kind == FileKind::Rust));
    }
    v
}

fn check_file(path: &str, src: &[u8], f: &FileScan) {
    let text = String::from_utf8_lossy(src);
    for (i, it) in f.items.iter().enumerate() {
        let ctx = || format!("{} item {} ({:?} {})", path, i, it.kind, f.strings.text(it.name));
        assert!(it.start <= it.end, "{}: start after end", ctx());
        assert!(it.end as usize <= src.len(), "{}: end past the file", ctx());
        assert!(it.sig_end >= it.start && it.sig_end <= it.end, "{}: sig_end {} outside {}..{}", ctx(), it.sig_end, it.start, it.end);
        assert!(it.line <= it.line_end, "{}: lines", ctx());
        assert!(it.line_end < f.lines.max(1), "{}: line_end {} of {}", ctx(), it.line_end, f.lines);
        if it.parent != NO_PARENT {
            assert!((it.parent as usize) < i, "{}: parent after child", ctx());
            let p = &f.items[it.parent as usize];
            assert!(p.start <= it.start && it.end <= p.end, "{}: not inside its parent {:?}", ctx(), f.strings.text(p.name));
        }
        let tuple_field = it.kind == Kind::Field && it.name_len == 0;
        if it.kind != Kind::Impl && !tuple_field && it.kind != Kind::ExternCrate {
            let nm = &src[it.name_start as usize..it.name_start as usize + it.name_len as usize];
            let nm = String::from_utf8_lossy(nm);
            let nm = nm.strip_prefix("r#").unwrap_or(&nm);
            assert_eq!(nm, f.strings.text(it.name), "{}: name text", ctx());
            assert!(it.name_start >= it.start && it.name_start < it.end, "{}: name outside item", ctx());
        }
        // the first line of the item is the line of its first byte
        let line_of_start = text[..it.start as usize].matches('\n').count() as u32;
        assert_eq!(line_of_start, it.line, "{}: line", ctx());
        if it.doc_end > it.doc_start {
            assert!(it.doc_end <= it.start, "{}: doc after item", ctx());
            assert!(text[it.doc_start as usize..it.doc_end as usize].contains("//") || text[it.doc_start as usize..it.doc_end as usize].contains("/*"), "{}: doc text", ctx());
        }
    }
    for u in &f.uses {
        assert!(u.start <= u.end && u.end as usize <= src.len(), "{}: use span", path);
        assert!(f.strings.get(u.path).len() > 0, "{}: empty use path", path);
    }
}

#[test]
fn real_files_have_consistent_items_and_no_unclosed_groups() {
    let files = rust_files(&["css/src", "core/src", "examples/azul-codeindex/src"]);
    assert!(files.len() > 100, "found {} files", files.len());
    let mut sc = RustScanner::new();
    let mut items = 0usize;
    let mut bad: Vec<String> = Vec::new();
    for fe in &files {
        let data = std::fs::read(&fe.path).expect("read");
        let f = sc.scan(&data, &Limits::default());
        items += f.items.len();
        check_file(&fe.rel, &data, &f);
        if f.notes & (N_UNBALANCED | N_DEPTH_CAPPED | N_ITEMS_CAPPED | N_TOKENS_CAPPED | N_UNTERMINATED) != 0 {
            bad.push(format!("{} notes {:#x}", fe.rel, f.notes));
        }
    }
    assert!(items > 5000, "only {} items", items);
    assert!(bad.is_empty(), "files with notes: {:?}", &bad[..bad.len().min(10)]);
}

#[test]
fn cutting_real_files_keeps_every_item_before_the_cut() {
    let files = rust_files(&["css/src"]);
    let mut sc = RustScanner::new();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut checked = 0usize;
    for fe in files.iter().take(60) {
        let data = std::fs::read(&fe.path).expect("read");
        if data.len() < 200 {
            continue;
        }
        let full = sc.scan(&data, &Limits::default());
        for _ in 0..3 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let cut = (seed % data.len() as u64) as usize;
            let part = sc.scan(&data[..cut], &Limits::default());
            for it in full.items.iter().filter(|i| i.end as usize <= cut && i.kind != Kind::Impl) {
                assert!(
                    part.items.iter().any(|p| p.kind == it.kind && p.name_start == it.name_start),
                    "{}: {:?} {} ended before the cut {} and is missing",
                    fe.rel, it.kind, full.strings.text(it.name), cut
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 100);
}

#[test]
fn half_typed_code_in_the_middle_of_real_files_keeps_the_items_after_it() {
    // delete the closing brace of one function body in a real file: the functions after it at the
    // same level must still be found as siblings
    let files = rust_files(&["css/src"]);
    let mut sc = RustScanner::new();
    let mut tried = 0usize;
    for fe in files.iter().take(80) {
        let data = std::fs::read(&fe.path).expect("read");
        let full = sc.scan(&data, &Limits::default());
        // a top-level or impl-level fn whose closing brace is alone on a line
        let cands: Vec<&Item> = full.items.iter().filter(|i| i.kind == Kind::Fn && i.has(F_HAS_BODY) && !i.has(F_IN_BODY) && i.line_end > i.line + 2).collect();
        let Some(victim) = cands.get(cands.len() / 2) else { continue };
        let close = victim.end as usize - 1;
        if data[close] != b'}' {
            continue;
        }
        let mut broken = data.clone();
        broken.remove(close);
        let part = sc.scan(&broken, &Limits::default());
        let after: Vec<&Item> = full.items.iter().filter(|i| i.start > victim.end && i.parent == victim.parent && matches!(i.kind, Kind::Fn | Kind::Struct | Kind::Enum | Kind::Impl)).take(3).collect();
        for a in after {
            let shifted = a.name_start - 1;
            let found = part.items.iter().find(|p| p.kind == a.kind && p.name_start == shifted);
            let found = found.unwrap_or_else(|| panic!("{}: {:?} {} after the broken fn is lost", fe.rel, a.kind, full.strings.text(a.name)));
            let parent_same = match (found.parent, victim.parent) {
                (NO_PARENT, NO_PARENT) => true,
                (x, y) if x != NO_PARENT && y != NO_PARENT => part.items[x as usize].name_start == full.items[y as usize].name_start || part.items[x as usize].kind == full.items[y as usize].kind,
                _ => false,
            };
            assert!(parent_same, "{}: {} moved under another parent", fe.rel, full.strings.text(a.name));
        }
        tried += 1;
    }
    assert!(tried > 10, "only {} files tried", tried);
}
