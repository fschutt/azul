//! The programs that tests start. `build.rs` compiles them from `programs/`.

use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn made(name: &str) -> PathBuf {
    let fault = include_str!(concat!(env!("OUT_DIR"), "/fault"));
    assert!(fault.is_empty(), "the build script of azlin-testroom could not compile the program for this test: {fault}");
    let program = Path::new(env!("OUT_DIR")).join(format!("{name}{}", env::consts::EXE_SUFFIX));
    assert!(program.is_file(), "{} is not there. It is made when the tests are built, on the computer that runs them", program.display());
    program
}

/// The program that does what its words say. `programs/child.rs` lists the words.
///
/// ```
/// let out = std::process::Command::new(azul_testroom::child()).args(["out", "here", "code", "3"]).output().unwrap();
/// assert_eq!((out.stdout.trim_ascii(), out.status.code()), (&b"here"[..], Some(3)));
/// ```
///
/// # Panics
///
/// When the build script could not compile it.
#[must_use]
pub fn child() -> PathBuf {
    made("child")
}

/// Makes a program that stands for another one, for example for `git` in a folder of the test. Whatever words it is given, it does what `words` say, in
/// the language of [`child`]. It can be started at once, also while other threads of the test start children.
///
/// ```
/// let room = azul_testroom::Room::new("stand-in");
/// let git = azul_testroom::stand_in(&room, "git", &["out", "git version 2.40.0"]);
/// assert_eq!(std::process::Command::new(git).arg("--version").output().unwrap().stdout.trim_ascii(), b"git version 2.40.0");
/// ```
///
/// # Panics
///
/// When it cannot be written.
pub fn stand_in(folder: &Path, name: &str, words: &[&str]) -> PathBuf {
    let program = folder.join(format!("{name}{}", env::consts::EXE_SUFFIX));
    write(Command::new(child()).arg("stand-in").arg(&program).args(words), &program);
    program
}

/// Makes a program that stands for `rustc`. `programs/compiler.rs` says what it writes, and which files of `folder` change that.
///
/// # Panics
///
/// When it cannot be written.
pub fn stand_in_for_rustc(folder: &Path) -> PathBuf {
    let program = folder.join(format!("rustc{}", env::consts::EXE_SUFFIX));
    write(Command::new(child()).arg("place").arg(made("compiler")).arg(&program), &program);
    program
}

fn write(command: &mut Command, program: &Path) {
    let out = command.stdin(Stdio::null()).output().unwrap_or_else(|e| panic!("{e}"));
    assert!(out.status.success(), "{} was not written: {}", program.display(), String::from_utf8_lossy(&out.stderr));
}
