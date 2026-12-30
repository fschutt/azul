use super::*;

/// The computer of a developer: azul-doc is program 100, started by `cargo run`. The editor and another window build too.
const PROGRAMS: &str = "\
    1     0 /sbin/launchd
   50     1 -bash
   90    50 /Users/a/.cargo/bin/cargo
  100    90 target/release/azul-doc
  110   100 claude
  120   110 /bin/bash
  130   120 /Users/a/.rustup/toolchains/stable/bin/cargo
  131   130 /Users/a/.rustup/toolchains/stable/bin/rustc
  140   110 rust-analyzer
  150   110 /usr/bin/cargo-notes
  200     1 /Applications/An Editor.app/Contents/MacOS/editor
  210   200 rust-analyzer
  220    50 cargo
  221   220 rustc
";

/// Mutation: every program with the name is ended (`pkill -9 cargo`): the work of the other window, the editor's rust-analyzer and
/// the `cargo run` above azul-doc go too.
#[test]
fn only_builds_that_this_run_started_are_ended() {
    assert_eq!(below(100, PROGRAMS), [130, 131, 140]);
    assert_eq!(below(110, PROGRAMS), [130, 131, 140]);
    assert_eq!(below(150, PROGRAMS), [0u32; 0]);
}

/// Lines that are none, and two programs that name each other as their parent (the list changes while it is read).
#[test]
fn a_strange_list_ends_the_search() {
    assert_eq!(below(1, "PID PPID COMM\n\n7\n8 x cargo\n"), [0u32; 0]);
    assert_eq!(below(1, "2 3 cargo\n3 2 cargo\n2 1 sh\n"), [3]);
}
