//! Compiles the two small programs in `programs/` that tests start ([`child`](src/child.rs) says for what). The compiler is the one that cargo uses, so
//! a computer that can build the tests can build them.
//!
//! Where it does not work, for example at `cargo check --target x86_64-pc-windows-gnu` on a computer without a linker for Windows, the crate is built
//! all the same, and the first test that asks for the program is red with what the compiler said.

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn compile(source: &str, to: &Path, child: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(env::var_os("RUSTC").ok_or("cargo did not name its compiler")?);
    let target = env::var("TARGET").map_err(|_| "cargo did not name the system")?;
    command.args(["--edition=2021", "-Copt-level=1", "--target", &target]);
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
    if let Some(child) = child {
        command.env("AZ_TEST_CHILD", child);
    }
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
    let end = if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") { ".exe" } else { "" };
    let (child, compiler) = (folder.join(format!("child{end}")), folder.join(format!("compiler{end}")));
    let made = compile("programs/child.rs", &child, None).and_then(|()| compile("programs/compiler.rs", &compiler, Some(&child)));
    // one line: a value for the compiler has no line end
    let why = made.err().unwrap_or_default().replace(['\n', '\r'], " | ");
    println!("cargo:rustc-env=AZ_TESTROOM_FAULT={why}");
}
