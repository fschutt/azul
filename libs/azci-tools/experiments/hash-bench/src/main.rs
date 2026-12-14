use std::hash::Hasher;
use std::hint::black_box;
use std::time::Instant;

// Times each hash over a buffer of 20 MB and one of 100 MB: one warm-up run, then 20 runs; prints the median and the minimum.
// HASHES="sha256 xxh3 ..." picks some of them (default: all). HASHFILE=<path> times the bytes of that file instead of the two buffers.

fn fill(n: usize) -> Vec<u8> {
    let mut x: u64 = 0x9E3779B97F4A7C15;
    let mut v = vec![0u8; n];
    for chunk in v.chunks_mut(8) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let b = x.to_le_bytes();
        chunk.copy_from_slice(&b[..chunk.len()]);
    }
    v
}

fn fnv1a(buf: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in buf {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn main() {
    let wanted: Vec<String> = std::env::var("HASHES").unwrap_or_default().split_whitespace().map(String::from).collect();
    let sha_name = if cfg!(feature = "soft") { "sha256-force-soft" } else { "sha256" };
    let all: Vec<(&str, Box<dyn Fn(&[u8]) -> String>)> = vec![
        (sha_name, Box::new(|b| {
            use sha2::{Digest, Sha256};
            let d = Sha256::digest(b);
            format!("{:02x}{:02x}", d[0], d[1])
        })),
        ("xxh3-128", Box::new(|b| format!("{:032x}", xxhash_rust::xxh3::xxh3_128(b)).chars().take(4).collect())),
        ("blake3-1-thread", Box::new(|b| {
            let mut h = blake3::Hasher::new();
            h.update(b);
            h.finalize().to_hex().chars().take(4).collect()
        })),
        ("blake3-rayon", Box::new(|b| {
            let mut h = blake3::Hasher::new();
            h.update_rayon(b);
            h.finalize().to_hex().chars().take(4).collect()
        })),
        ("DefaultHasher", Box::new(|b| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            h.write(b);
            format!("{:016x}", h.finish()).chars().take(4).collect()
        })),
        ("crc32fast", Box::new(|b| format!("{:08x}", crc32fast::hash(b)).chars().take(4).collect())),
        ("fnv1a-loop", Box::new(|b| format!("{:016x}", fnv1a(b)).chars().take(4).collect())),
    ];
    let mut inputs: Vec<(String, Vec<u8>)> = Vec::new();
    if let Ok(path) = std::env::var("HASHFILE") {
        let buf = std::fs::read(&path).expect("HASHFILE cannot be read");
        inputs.push((format!("{} bytes", buf.len()), buf));
    } else {
        for mb in [20usize, 100] {
            inputs.push((format!("{mb} MB"), fill(mb * 1024 * 1024)));
        }
    }
    for (label, buf) in &inputs {
        let mb = buf.len() as f64 / 1048576.0;
        for (name, f) in &all {
            if !wanted.is_empty() && !wanted.iter().any(|w| name.starts_with(w.as_str())) {
                continue;
            }
            let first = black_box(f(black_box(buf))); // warm-up
            let mut ms: Vec<f64> = (0..20)
                .map(|_| {
                    let t = Instant::now();
                    black_box(f(black_box(buf)));
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let median = (ms[9] + ms[10]) / 2.0;
            let gbs = |t: f64| (mb * 1048576.0) / (t / 1000.0) / 1e9;
            println!(
                "HASH | {:<18} | {:>14} | median {:>9.2} ms ({:>6.2} GB/s) | min {:>9.2} ms ({:>6.2} GB/s) | first bytes {}",
                name, label, median, gbs(median), ms[0], gbs(ms[0]), first
            );
        }
    }
}
