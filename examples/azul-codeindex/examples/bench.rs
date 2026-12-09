//! The bench of azul-codeindex: scans every Rust (or Go) file of a tree with 1, 2, 4, 8 threads
//! (read from disk, scan, drop), and the same on files cut at random places.
//!
//!   bench --root DIR [--ext rs|go] [--threads 1,2,4,8] [--reps 3] [--cut]
//!
//! One line per measurement, `key=value` pairs, so a log can be read by a script.

use azul_codeindex::limits::Limits;
use azul_codeindex::model::*;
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
}

fn parse_args() -> Args {
    let mut a = Args { root: PathBuf::from("."), ext: "rs".into(), threads: vec![1, 2, 4, 8], reps: 3, cut: false };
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
            other => eprintln!("unknown argument {}", other),
        }
        i += 1;
    }
    a
}

fn scan_all(files: &[FileEntry], threads: usize, lim: &Limits) -> (usize, usize, u64) {
    let next = AtomicUsize::new(0);
    let items = AtomicUsize::new(0);
    let bytes = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            std::thread::Builder::new().stack_size(8 << 20).spawn_scoped(s, || {
                let mut sc = RustScanner::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= files.len() {
                        break;
                    }
                    match std::fs::read(&files[i].path) {
                        Ok(data) => {
                            let f = sc.scan(&data, lim);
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
    if want != FileKind::Rust {
        println!("what=skip reason=only the Rust scanner exists yet");
        return;
    }
    for &th in &a.threads {
        let mut ms = Vec::new();
        let mut items = 0;
        for _ in 0..a.reps {
            let t = Instant::now();
            let (it, _by, _fail) = scan_all(&files, th, &lim);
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
        let mut ms = Vec::new();
        let mut unbalanced = 0usize;
        let mut items = 0usize;
        for _ in 0..a.reps {
            let t = Instant::now();
            unbalanced = 0;
            items = 0;
            for d in &texts {
                let f = sc.scan(d, &lim);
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
    if a.cut {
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
