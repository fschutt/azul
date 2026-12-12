#!/usr/bin/env python3
"""The derive macros of the registry that nearly every crate uses (serde_derive, thiserror, async-trait, clap_derive) build and run with the
cargo and rustc of the store. The host cargo downloads the crates (cargo vendor); the wasm cargo builds offline from the folder."""
import os, subprocess, sys
sys.path.insert(0, os.path.join(os.environ["AZCI_CASE"], "..", "..", "lib"))
import wasmcargo as w

w.write("Cargo.toml", '[package]\nname = "pm"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n'
        'serde = { version = "1", features = ["derive"] }\nserde_json = "1"\nthiserror = "2"\nasync-trait = "0.1"\n'
        'clap = { version = "4", default-features = false, features = ["derive", "std"] }\n')
w.write("src/main.rs", r'''use clap::Parser;
use std::future::Future;
use std::task::{Context, Poll, Waker};
#[derive(serde::Serialize)]
struct P { n: u32, s: &'static str }
#[derive(Debug, thiserror::Error)]
enum E { #[error("bad {0}")] Bad(u32) }
#[async_trait::async_trait]
trait T { async fn f(&self) -> u32; }
struct S;
#[async_trait::async_trait]
impl T for S { async fn f(&self) -> u32 { 7 } }
#[derive(Parser)]
struct Args { #[arg(default_value_t = 5)] n: u32 }
fn main() {
    println!("serde_derive ok: {}", serde_json::to_string(&P { n: 1, s: "a" }).unwrap());
    println!("thiserror ok: {}", E::Bad(7));
    let mut fut = Box::pin(S.f());
    let mut cx = Context::from_waker(Waker::noop());
    if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) { println!("async-trait ok: {v}"); }
    println!("clap_derive ok: {}", Args::parse_from(["pm"]).n);
}
''')
proj = w.WORK / "proj"
(proj / ".cargo").mkdir(exist_ok=True)
v = subprocess.run(["cargo", "vendor", "--versioned-dirs", "vendor"], cwd=proj, capture_output=True, text=True)
if v.returncode:
    print("cargo vendor failed:", v.stderr[-600:])
    sys.exit(1)
(proj / ".cargo" / "config.toml").write_text(v.stdout.replace('directory = "vendor"', 'directory = "/work/vendor"'))
code, out, seconds = w.build(["--config", "/work/.cargo/config.toml"], timeout=1700)
print("cargo build: exit %d after %.1f s" % (code, seconds))
if code:
    print(w.tail(out, 30))
    sys.exit(1)
code, out, _ = w.run_built("pm")
print(out.strip())
print("MEASURE build_seconds %.1f" % seconds)
print("MEASURE peak_rss_mb %d" % w.peak_rss_mb())
sys.exit(code)
