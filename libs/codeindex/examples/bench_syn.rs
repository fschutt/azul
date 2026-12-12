//! The same bench with `syn::parse_file`: time on the whole tree with 1, 2, 4, 8 threads, how
//! many files it accepts, and how many it accepts when the file is cut at a random place (the
//! cuts are the same as in `bench --cut`).
//!
//!   bench_syn --root DIR [--threads 1,2,4,8] [--reps 3] [--cut]

use azul_codeindex::walk::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

fn main() {
    let mut root = PathBuf::from(".");
    let mut threads: Vec<usize> = vec![1, 2, 4, 8];
    let mut reps = 3usize;
    let mut cut = false;
    let v: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < v.len() {
        match v[i].as_str() {
            "--root" => {
                i += 1;
                root = PathBuf::from(v.get(i).cloned().unwrap_or_default());
            }
            "--threads" => {
                i += 1;
                threads = v.get(i).cloned().unwrap_or_default().split(',').filter_map(|x| x.parse().ok()).collect();
            }
            "--reps" => {
                i += 1;
                reps = v.get(i).and_then(|x| x.parse().ok()).unwrap_or(3);
            }
            "--cut" => cut = true,
            other => eprintln!("unknown argument {}", other),
        }
        i += 1;
    }
    let w = walk(&root, &WalkOpts::default());
    let files: Vec<FileEntry> = w.files.into_iter().filter(|f| f.kind == FileKind::Rust).collect();
    let total: u64 = files.iter().map(|f| f.size).sum();
    println!("what=walk root={} files={} bytes={}", root.display(), files.len(), total);
    for &th in &threads {
        let mut ms = Vec::new();
        let mut ok_n = 0;
        let mut err_n = 0;
        let mut first_errors: Vec<String> = Vec::new();
        for _ in 0..reps {
            let next = AtomicUsize::new(0);
            let ok = AtomicUsize::new(0);
            let err = AtomicUsize::new(0);
            let errs = std::sync::Mutex::new(Vec::<String>::new());
            let t = Instant::now();
            std::thread::scope(|s| {
                for _ in 0..th {
                    std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, || loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= files.len() {
                            break;
                        }
                        let Ok(text) = std::fs::read_to_string(&files[i].path) else {
                            err.fetch_add(1, Ordering::Relaxed);
                            continue;
                        };
                        match syn::parse_file(&text) {
                            Ok(f) => {
                                ok.fetch_add(1, Ordering::Relaxed);
                                drop(f);
                            }
                            Err(e) => {
                                err.fetch_add(1, Ordering::Relaxed);
                                if let Ok(mut g) = errs.lock() {
                                    if g.len() < 5 {
                                        g.push(format!("{}: {}", files[i].rel, e));
                                    }
                                }
                            }
                        }
                    }).ok();
                }
            });
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
            ok_n = ok.load(Ordering::Relaxed);
            err_n = err.load(Ordering::Relaxed);
            first_errors = errs.into_inner().unwrap_or_default();
        }
        ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let m = ms[ms.len() / 2];
        println!(
            "what=syn threads={} files={} ok={} failed={} ms_median={:.1} files_per_s={:.0} mb_per_s={:.1}",
            th, files.len(), ok_n, err_n, m, files.len() as f64 / (m / 1000.0), total as f64 / 1e6 / (m / 1000.0)
        );
        for e in first_errors {
            println!("what=syn_error {}", e.replace('\n', " "));
        }
    }
    if cut {
        let texts: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(&f.path).ok()).collect();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let (mut n, mut ok_whole, mut ok_cut) = (0usize, 0usize, 0usize);
        let t = Instant::now();
        for d in &texts {
            if d.len() < 64 {
                continue;
            }
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut c = (seed % d.len() as u64) as usize;
            while !d.is_char_boundary(c) {
                c -= 1;
            }
            n += 1;
            if syn::parse_file(d).is_ok() {
                ok_whole += 1;
                if syn::parse_file(&d[..c]).is_ok() {
                    ok_cut += 1;
                }
            }
        }
        println!(
            "what=syn_cut files={} whole_ok={} cut_ok={} cut_ok_pct={:.2} ms={:.1}",
            n, ok_whole, ok_cut, 100.0 * ok_cut as f64 / ok_whole.max(1) as f64, t.elapsed().as_secs_f64() * 1000.0
        );
    }
}
