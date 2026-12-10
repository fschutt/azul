//! The bench of azlin-codeindex: scans every Rust (or Go) file of a tree with 1, 2, 4, 8 threads
//! (read from disk, scan, drop), and the same on files cut at random places.
//!
//!   bench --root DIR [--ext rs|go] [--threads 1,2,4,8] [--reps 3] [--cut]
//!
//! One line per measurement, `key=value` pairs, so a log can be read by a script.

use azul_codeindex::index::{Index, Options};
use azul_codeindex::limits::Limits;
use azul_codeindex::model::*;
use azul_codeindex::scan_go::GoScanner;
use azul_codeindex::scan_rust::RustScanner;
use azul_codeindex::walk::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Args {
    root: PathBuf,
    ext: String,
    threads: Vec<usize>,
    reps: usize,
    cut: bool,
    go_oracle: Option<PathBuf>,
    index: bool,
    queries: usize,
}

fn parse_args() -> Args {
    let mut a = Args { root: PathBuf::from("."), ext: "rs".into(), threads: vec![1, 2, 4, 8], reps: 3, cut: false, go_oracle: None, index: false, queries: 0 };
    let v: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < v.len() {
        match v[i].as_str() {
            "--root" => {
                i += 1;
                a.root = PathBuf::from(v.get(i).cloned().unwrap_or_default());
            }
            "--ext" => {
                i += 1;
                a.ext = v.get(i).cloned().unwrap_or_default();
            }
            "--threads" => {
                i += 1;
                a.threads = v.get(i).cloned().unwrap_or_default().split(',').filter_map(|x| x.parse().ok()).collect();
            }
            "--reps" => {
                i += 1;
                a.reps = v.get(i).and_then(|x| x.parse().ok()).unwrap_or(3);
            }
            "--cut" => a.cut = true,
            "--index" => a.index = true,
            "--queries" => {
                i += 1;
                a.queries = v.get(i).and_then(|x| x.parse().ok()).unwrap_or(0);
            }
            "--go-oracle" => {
                i += 1;
                a.go_oracle = v.get(i).map(PathBuf::from);
            }
            other => eprintln!("unknown argument {}", other),
        }
        i += 1;
    }
    a
}

fn scan_all(files: &[FileEntry], threads: usize, lim: &Limits, go: bool) -> (usize, usize, u64) {
    let next = AtomicUsize::new(0);
    let items = AtomicUsize::new(0);
    let bytes = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            std::thread::Builder::new().stack_size(8 << 20).spawn_scoped(s, || {
                let mut sc = RustScanner::new();
                let mut gsc = GoScanner::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= files.len() {
                        break;
                    }
                    match std::fs::read(&files[i].path) {
                        Ok(data) => {
                            let f = if go { gsc.scan(&data, lim) } else { sc.scan(&data, lim) };
                            items.fetch_add(f.items.len(), Ordering::Relaxed);
                            bytes.fetch_add(data.len(), Ordering::Relaxed);
                        }
                        Err(_) => {
                            failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }).ok();
        }
    });
    (items.load(Ordering::Relaxed), bytes.load(Ordering::Relaxed), failed.load(Ordering::Relaxed) as u64)
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[v.len() / 2]
}

fn main() {
    let a = parse_args();
    let lim = Limits::default();
    let t = Instant::now();
    let w = walk(&a.root, &WalkOpts { threads: 4, ..WalkOpts::default() });
    let walk_ms = t.elapsed().as_secs_f64() * 1000.0;
    let want = if a.ext == "go" { FileKind::Go } else { FileKind::Rust };
    let files: Vec<FileEntry> = w.files.into_iter().filter(|f| f.kind == want).collect();
    let total: u64 = files.iter().map(|f| f.size).sum();
    println!("what=walk root={} files={} bytes={} ms={:.1} notes={}", a.root.display(), files.len(), total, walk_ms, w.notes.len());
    let go = want == FileKind::Go;
    if a.index {
        bench_index(&a.root, &a.threads, a.reps, a.queries, go);
        return;
    }
    if let Some(o) = &a.go_oracle {
        compare_go(o, &lim);
    }
    for &th in &a.threads {
        let mut ms = Vec::new();
        let mut items = 0;
        for _ in 0..a.reps {
            let t = Instant::now();
            let (it, _by, _fail) = scan_all(&files, th, &lim, go);
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
            items = it;
        }
        let m = median(&mut ms);
        println!(
            "what=scan threads={} files={} items={} ms_median={:.1} files_per_s={:.0} mb_per_s={:.1}",
            th, files.len(), items, m, files.len() as f64 / (m / 1000.0), total as f64 / 1e6 / (m / 1000.0)
        );
    }
    // CPU only: the files read into memory once
    let texts: Vec<Vec<u8>> = files.iter().filter_map(|f| std::fs::read(&f.path).ok()).collect();
    {
        let mut sc = RustScanner::new();
        let mut gsc = GoScanner::new();
        let mut ms = Vec::new();
        let mut unbalanced = 0usize;
        let mut items = 0usize;
        for _ in 0..a.reps {
            let t = Instant::now();
            unbalanced = 0;
            items = 0;
            for d in &texts {
                let f = if go { gsc.scan(d, &lim) } else { sc.scan(d, &lim) };
                items += f.items.len();
                if f.notes & N_UNBALANCED != 0 {
                    unbalanced += 1;
                }
            }
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let m = median(&mut ms);
        let by: usize = texts.iter().map(|d| d.len()).sum();
        println!("what=scan_cpu threads=1 files={} items={} ms_median={:.1} mb_per_s={:.1} unbalanced_files={}", texts.len(), items, m, by as f64 / 1e6 / (m / 1000.0), unbalanced);
    }
    if a.cut && !go {
        // each file cut at a pseudo-random byte: every item that ended before the cut must be found
        let mut sc = RustScanner::new();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let (mut expected, mut found, mut files_cut) = (0usize, 0usize, 0usize);
        let t = Instant::now();
        for d in &texts {
            if d.len() < 64 {
                continue;
            }
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let cut = (seed % d.len() as u64) as usize;
            let full = sc.scan(d, &lim);
            let part = sc.scan(&d[..cut], &lim);
            let mut have = std::collections::HashSet::new();
            for it in &part.items {
                have.insert((it.kind as u8, it.name_start));
            }
            for it in &full.items {
                if (it.end as usize) <= cut && it.kind != Kind::Impl {
                    expected += 1;
                    if have.contains(&(it.kind as u8, it.name_start)) {
                        found += 1;
                    }
                }
            }
            files_cut += 1;
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!("what=cut files={} items_expected={} items_found={} recall_pct={:.3} ms={:.1}", files_cut, expected, found, 100.0 * found as f64 / expected.max(1) as f64, ms);
    }
}

/// Compares the declarations of the Go scanner with the lines of `goast -dump` (the oracle).
fn compare_go(oracle: &std::path::Path, lim: &Limits) {
    use std::collections::{BTreeMap, HashMap};
    let text = std::fs::read_to_string(oracle).unwrap_or_default();
    let mut want: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut bad: std::collections::HashSet<String> = std::collections::HashSet::new();
    for l in text.lines() {
        let p: Vec<&str> = l.split('\t').collect();
        if p.first() == Some(&"ERR") && p.len() > 1 {
            bad.insert(p[1].to_string());
        } else if p.first() == Some(&"D") && p.len() >= 6 {
            want.entry(p[1].to_string()).or_default().push(format!("{}|{}|{}|{}", p[2], p[3], p[4], p[5]));
        }
    }
    // files without declarations are not in `want`; list the files of the oracle from the lines only
    let mut sc = GoScanner::new();
    let (mut total, mut matched, mut missing, mut extra) = (0usize, 0usize, 0usize, 0usize);
    let mut by_kind: HashMap<String, (usize, usize, usize)> = HashMap::new();
    let mut shown = 0;
    for (path, lines) in &want {
        if bad.contains(path) {
            continue;
        }
        let Ok(data) = std::fs::read(path) else { continue };
        let f = sc.scan(&data, lim);
        let mut got: Vec<String> = Vec::new();
        for it in &f.items {
            let name = f.strings.text(it.name);
            let line = it.line + 1;
            let parent = if it.parent != NO_PARENT { f.strings.text(f.items[it.parent as usize].name) } else { String::new() };
            let kind = match it.kind {
                Kind::Fn => "func",
                Kind::Method => "method",
                Kind::Struct => "struct",
                Kind::Interface => "interface",
                Kind::TypeAlias => "alias",
                Kind::TypeDef => "typedef",
                Kind::Const => "const",
                Kind::Var => "var",
                Kind::IfaceMethod => "imethod",
                Kind::Field if it.has(F_EMBEDDED) => "embedded",
                Kind::Field => "field",
                _ => continue,
            };
            let parent = if it.kind == Kind::Method { f.strings.text(it.extra) } else { parent };
            got.push(format!("{}|{}|{}|{}", kind, name, line, parent));
        }
        for u in &f.uses {
            got.push(format!("import|{}|{}|", f.strings.text(u.path), u.line + 1));
        }
        let mut w = lines.clone();
        w.sort();
        got.sort();
        total += w.len();
        let (mut i, mut j) = (0, 0);
        while i < w.len() || j < got.len() {
            let c = if i >= w.len() { std::cmp::Ordering::Greater } else if j >= got.len() { std::cmp::Ordering::Less } else { w[i].cmp(&got[j]) };
            match c {
                std::cmp::Ordering::Equal => {
                    matched += 1;
                    by_kind.entry(w[i].split('|').next().unwrap_or("").to_string()).or_default().0 += 1;
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => {
                    missing += 1;
                    by_kind.entry(w[i].split('|').next().unwrap_or("").to_string()).or_default().1 += 1;
                    if shown < 25 {
                        println!("what=go_diff file={} missing={}", path, w[i]);
                        shown += 1;
                    }
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    extra += 1;
                    by_kind.entry(got[j].split('|').next().unwrap_or("").to_string()).or_default().2 += 1;
                    if shown < 25 {
                        println!("what=go_diff file={} extra={}", path, got[j]);
                        shown += 1;
                    }
                    j += 1;
                }
            }
        }
    }
    println!("what=go_oracle files={} declarations={} matched={} missing={} extra={} match_pct={:.4}", want.len(), total, matched, missing, extra, 100.0 * matched as f64 / total.max(1) as f64);
    let mut kinds: Vec<_> = by_kind.into_iter().collect();
    kinds.sort();
    for (k, (m, mi, ex)) in kinds {
        println!("what=go_oracle_kind kind={} matched={} missing={} extra={}", k, m, mi, ex);
    }
}

/// The index: a cold open (no cache), a warm open (the cache just written), one-file updates.
fn bench_index(root: &std::path::Path, threads: &[usize], reps: usize, queries: usize, go: bool) {
    let th = threads.last().copied().unwrap_or(4);
    let dir = std::env::temp_dir().join(format!("codeindex-bench-{}", std::process::id()));
    let opts = Options { cache_dir: dir.clone(), threads: th, ..Options::default() };
    let roots = vec![root.to_path_buf()];
    let t = Instant::now();
    let ix = Index::open(&roots, &opts, &|_p| {});
    let cold = t.elapsed().as_secs_f64() * 1000.0;
    let s = ix.stats();
    println!(
        "what=index_cold threads={} ms={:.1} walk_ms={:.1} scan_ms={:.1} meta_ms={:.1} save_ms={:.1} files={} items={} uses={} lines={} memory_mb={:.1} cache_mb={:.1} notes={}",
        th, cold, s.walk_ms, s.scan_ms, s.meta_ms, s.save_ms, s.files, s.items, s.uses, s.lines, s.memory_bytes as f64 / 1048576.0, s.cache_bytes as f64 / 1048576.0, s.notes
    );
    drop(ix);
    let mut warm = Vec::new();
    let mut last = None;
    for _ in 0..reps.max(1) {
        let t = Instant::now();
        let ix = Index::open(&roots, &opts, &|_p| {});
        warm.push(t.elapsed().as_secs_f64() * 1000.0);
        last = Some(ix.stats());
    }
    warm.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if let Some(s) = last {
        println!(
            "what=index_warm threads={} ms_median={:.1} ms_min={:.1} open_ms_last={:.1} walk_ms={:.1} load_ms={:.1} diff_ms={:.1} scan_ms={:.1} meta_ms={:.1} save_ms={:.1} link_ms={:.1} stats_ms={:.1} rest_ms={:.1} scanned={} reused={} memory_mb={:.1}",
            th, warm[warm.len() / 2], warm[0], s.open_ms, s.walk_ms, s.load_ms, s.diff_ms, s.scan_ms, s.meta_ms, s.save_ms, s.link_ms, s.stats_ms, s.open_ms - (s.walk_ms + s.load_ms + s.diff_ms + s.scan_ms + s.meta_ms + s.save_ms + s.link_ms + s.stats_ms), s.scanned_files, s.reused_files, s.memory_bytes as f64 / 1048576.0
        );
    }
    // one-file updates: the biggest Rust file of the root, as an unsaved buffer, 200 times
    let mut ix = Index::open(&roots, &opts, &|_p| {});
    let w = walk(root, &WalkOpts::default());
    if let Some(big) = w.files.iter().filter(|f| f.kind == FileKind::Rust).max_by_key(|f| f.size.min(300_000)) {
        let mut text = std::fs::read_to_string(&big.path).unwrap_or_default();
        let lines = text.lines().count().max(1);
        let n = 200;
        let t = Instant::now();
        for _ in 0..n {
            ix.update_file(&big.path, Some(&text));
            text.push(' ');
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!("what=index_update file={} lines={} ms_per_update={:.3} ms_per_1000_lines={:.3}", big.rel, lines, ms, ms / (lines as f64 / 1000.0));
    }
    if queries > 0 {
        bench_queries(&ix, root, queries, go);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

static KEYWORDS: [&str; 50] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "func", "go", "defer", "range", "var", "package", "import", "interface", "map", "chan", "select", "switch",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[((v.len() - 1) as f64 * p) as usize]
}

/// Query latencies on real positions: random identifier tokens of random files, with the text of
/// the file as the buffer. One line per query kind: median, 99th percentile, worst, in milliseconds.
fn bench_queries(ix: &Index, root: &std::path::Path, n: usize, go: bool) {
    let w = walk(root, &WalkOpts::default());
    let want = if go { FileKind::Go } else { FileKind::Rust };
    let files: Vec<&FileEntry> = w.files.iter().filter(|f| f.kind == want && f.size > 400 && f.size < 400_000).collect();
    if files.is_empty() {
        return;
    }
    let lim = Limits::default();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut goto_ms = Vec::new();
    let mut complete_ms = Vec::new();
    let mut hover_ms = Vec::new();
    let mut usages_ms = Vec::new();
    let (mut found, mut exact, mut total) = (0usize, 0usize, 0usize);
    let mut names: Vec<String> = Vec::new();
    let mut slow: Vec<(f64, &'static str, String, u32, String)> = Vec::new();
    let mut misses: Vec<String> = Vec::new();
    let mut toks = Vec::new();
    let mut tries = 0;
    while goto_ms.len() < n && tries < n * 20 {
        tries += 1;
        let f = files[rng.below(files.len())];
        let Ok(text) = std::fs::read_to_string(&f.path) else { continue };
        if go {
            azul_codeindex::lex_go::lex_go(text.as_bytes(), &lim, &mut toks);
        } else {
            azul_codeindex::lex_rust::lex_rust(text.as_bytes(), &lim, &mut toks);
        }
        let idents: Vec<usize> = (0..toks.len()).filter(|k| toks[*k].kind == azul_codeindex::tok::T::Ident).collect();
        if idents.is_empty() {
            continue;
        }
        let t = toks[idents[rng.below(idents.len())]];
        let name = text[t.start as usize..t.end as usize].to_string();
        if names.len() < 400 {
            names.push(name.clone());
        }
        let (line, col) = (t.line, t.col as u32);
        let t0 = Instant::now();
        let r = ix.goto_definition(&f.path, line, col, &text);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        goto_ms.push(ms);
        slow.push((ms, "goto", f.rel.clone(), line, name.clone()));
        total += 1;
        if !r.is_empty() {
            found += 1;
        } else if misses.len() < 60 && !KEYWORDS.contains(&name.as_str()) {
            let prev = text[..t.start as usize].trim_end().chars().last().unwrap_or(' ');
            let next = text[t.end as usize..].trim_start().chars().next().unwrap_or(' ');
            misses.push(format!("{}:{} {}{}{}", f.rel, line + 1, prev, name, next));
        }
        if r.first().map(|l| l.exact).unwrap_or(false) {
            exact += 1;
        }
        let t0 = Instant::now();
        let _ = ix.complete(&f.path, line, col + (name.len() as u32).min(2), &text, 50);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        complete_ms.push(ms);
        slow.push((ms, "complete", f.rel.clone(), line, name.clone()));
        let t0 = Instant::now();
        let _ = ix.hover(&f.path, line, col, &text);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        hover_ms.push(ms);
        slow.push((ms, "hover", f.rel.clone(), line, name.clone()));
        if usages_ms.len() < 60 && goto_ms.len() % 20 == 0 {
            let t0 = Instant::now();
            let r = ix.usages(&f.path, line, col, &text, 200);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            usages_ms.push(ms);
            slow.push((ms, "usages", f.rel.clone(), line, format!("{} hits={}", name, r.len())));
        }
    }
    let mut sym_ms = Vec::new();
    for nm in names.iter().take(200) {
        let q: String = nm.chars().take(3).collect();
        let t0 = Instant::now();
        let _ = ix.symbols(&q, 50);
        sym_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    for (what, v) in [("goto", &mut goto_ms), ("complete", &mut complete_ms), ("hover", &mut hover_ms), ("usages", &mut usages_ms), ("symbols", &mut sym_ms)] {
        let (p50, p99) = (percentile(v, 0.5), percentile(v, 0.99));
        let worst = v.last().copied().unwrap_or(0.0);
        println!("what=query kind={} n={} p50_ms={:.3} p99_ms={:.3} max_ms={:.3}", what, v.len(), p50, p99, worst);
    }
    slow.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (ms, kind, rel, line, name) in slow.iter().take(6) {
        println!("what=query_slow kind={} ms={:.1} file={} line={} name={}", kind, ms, rel, line, name);
    }
    for m in &misses {
        println!("what=query_miss {}", m);
    }
    println!("what=query_quality sampled={} found={} exact={}", total, found, exact);
}
