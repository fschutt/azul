#!/usr/bin/env python3
"""A workspace of three crates that the tool store's rustc and cargo build and run: a binary with a build script, a path dependency and a
procedural macro (a derive and a function-like macro, without syn). The macro is a program of its own that the compiler starts and talks to."""
import os, sys
sys.path.insert(0, os.path.join(os.environ["AZCI_CASE"], "..", "..", "lib"))
import wasmcargo as w

w.write("Cargo.toml", '[workspace]\nmembers = ["app", "mac", "greet"]\nresolver = "2"\n\n[profile.release]\nlto = false\n')
w.write("greet/Cargo.toml", '[package]\nname = "greet"\nversion = "0.1.0"\nedition = "2021"\n')
w.write("greet/src/lib.rs", 'pub fn greet() -> &\'static str { "from a path dependency" }\n')
w.write("mac/Cargo.toml", '[package]\nname = "mac"\nversion = "0.1.0"\nedition = "2021"\n\n[lib]\nproc-macro = true\n')
w.write("mac/src/lib.rs", r'''use proc_macro::TokenStream;
#[proc_macro_derive(Hello)]
pub fn derive_hello(input: TokenStream) -> TokenStream {
    let text = input.to_string();
    let after = text.split("struct ").nth(1).unwrap_or("");
    let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    format!("impl {name} {{ fn hello() -> &'static str {{ \"hello from derive {name}\" }} }}").parse().unwrap()
}
#[proc_macro]
pub fn answer(_: TokenStream) -> TokenStream {
    "42".parse().unwrap()
}
''')
w.write("app/Cargo.toml", '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\nbuild = "build.rs"\n\n[dependencies]\ngreet = { path = "../greet" }\nmac = { path = "../mac" }\n')
w.write("app/build.rs", r'''use std::{env, fs, path::PathBuf};
fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(out.join("generated.rs"), "pub const BUILT: &str = \"built by build.rs\";\n").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
''')
w.write("app/src/main.rs", r'''include!(concat!(env!("OUT_DIR"), "/generated.rs"));
use mac::Hello;
#[derive(Hello)]
struct Greeter;
fn main() {
    println!("{}", BUILT);
    println!("{}", Greeter::hello());
    println!("{}", greet::greet());
    println!("answer {}", mac::answer!());
}
''')
code, out, seconds = w.build(["-p", "app"])
print("cargo build: exit %d after %.1f s" % (code, seconds))
if code:
    print(w.tail(out))
    sys.exit(1)
code, out, check_seconds = w.cargo(["check", "--offline", "--manifest-path", "/work/Cargo.toml", "--target-dir", "/work/target-check", "-p", "app"])
print("cargo check: exit %d after %.1f s" % (code, check_seconds))
if code:
    print(w.tail(out))
    sys.exit(1)
code, out, _ = w.run_built("app")
print(out.strip())
print("MEASURE build_seconds %.1f" % seconds)
print("MEASURE peak_rss_mb %d" % w.peak_rss_mb())
print("HASH " + w.sha256(out))
sys.exit(code)
