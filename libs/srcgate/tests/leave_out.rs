//! `scripts/ci/leave_out.rs`, which the tests of many crates take: who may leave himself out, and that a wrong word is never taken for a yes.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{listed, may, Needs};

#[test]
fn only_what_is_named_may_be_left_out() {
    let list = "# a comment\n\nplan | it is private\n";
    assert_eq!(may(Needs::Plan, list, ""), Ok(true));
    assert_eq!(may(Needs::Ffmpeg, list, ""), Ok(false));
    assert_eq!(may(Needs::Ffmpeg, list, "node, ffmpeg"), Ok(true));
    assert_eq!(may(Needs::Iroh, list, "node,ffmpeg"), Ok(false));
}

#[test]
fn a_word_that_nobody_knows_and_a_line_without_a_reason_are_errors() {
    assert!(may(Needs::Ffmpeg, "", "ffmepg").unwrap_err().contains("ffmepg"));
    assert!(may(Needs::Plan, "plan\n", "").unwrap_err().contains("no reason"));
    assert!(may(Needs::Plan, "plan | \n", "").is_err());
    assert!(listed("al | all\n").is_err());
}

#[test]
fn each_need_has_a_name_of_its_own_and_the_list_of_the_repository_is_right() {
    let mut names: Vec<&str> = Needs::ALL.iter().map(|need| need.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Needs::ALL.len());
    let list = listed(include_str!("../../../scripts/ci/may_leave_out.txt")).unwrap();
    // a tool that a computer can have is installed or named for the run, not allowed for everybody
    for need in [Needs::Iroh, Needs::Ffmpeg, Needs::Node, Needs::Php, Needs::Perl, Needs::Python, Needs::Git, Needs::GitSha256, Needs::CCompiler, Needs::Strace, Needs::Ruby, Needs::Lua, Needs::Go, Needs::Zig, Needs::Rustfmt, Needs::Bindings, Needs::SshKeygen, Needs::ServerTools, Needs::Fonts] {
        assert!(!list.contains(&need), "{need:?}");
    }
}
