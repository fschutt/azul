//! Compiles the two small programs in `programs/` that tests start ([`child`](src/child.rs) says for what). The compiler is the one that cargo uses, so
//! a computer that can build the tests can build them.
//!
//! Where it does not work, for example at `cargo check --target x86_64-pc-windows-gnu` on a computer without a linker for Windows, the crate is built
//! all the same, and the first test that asks for the program is red with what the compiler said.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn compile(source: &str, target: &str, to: &Path) -> Result<(), String> {
    let mut command = Command::new(env::var_os("RUSTC").ok_or("cargo did not name its compiler")?);
    command.args(["--edition=2021", "-Copt-level=1", "--target", target]);
    // on a Mac the compiler needs one more program to take the names out, and they are small there
    if !target.contains("apple") {
        command.arg("-Cstrip=symbols");
    }
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        let mut word = std::ffi::OsString::from("-Clinker=");
        word.push(linker);
        command.arg(word);
    }
    command.args(env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default().split('\u{1f}').filter(|flag| !flag.is_empty()));
    let out = command.arg("-o").arg(to).arg(source).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

fn main() {
    println!("cargo:rerun-if-changed=programs");
    println!("cargo:rerun-if-env-changed=RUSTC_LINKER");
    let folder = PathBuf::from(env::var_os("OUT_DIR").expect("cargo names the folder"));
    let target = env::var("TARGET").expect("cargo names the system");
    let end = if target.contains("windows") { ".exe" } else { "" };
    // `compiler.rs` starts the child that lies beside it in this folder
    let make = |name: &str| compile(&format!("programs/{name}.rs"), &target, &folder.join(format!("{name}{end}")));
    let made = make("child").and_then(|()| make("compiler"));
    // empty when both are there; `src/child.rs` takes the text in
    fs::write(folder.join("fault"), made.err().unwrap_or_default()).expect("the folder of a build script can be written");
}
