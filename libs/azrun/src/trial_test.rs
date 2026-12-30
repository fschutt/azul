use super::*;
use crate::testkit;

/// The parts of a module: the number of each and its bytes. Reads the format by itself, so that a wrong length in [`wasm`] is found here.
fn parts(module: &[u8]) -> Vec<(u8, &[u8])> {
    let mut rest = module.strip_prefix(b"\0asm\x01\0\0\0").unwrap();
    let mut found = Vec::new();
    while let [kind, after @ ..] = rest {
        let end = after.iter().position(|byte| byte & 0x80 == 0).unwrap() + 1;
        let length = after[..end].iter().rev().fold(0usize, |sum, byte| sum << 7 | usize::from(byte & 0x7F));
        found.push((*kind, &after[end..end + length]));
        rest = &after[end + length..];
    }
    found
}

#[test]
fn the_program_is_a_whole_module() {
    let program = program();
    let parts = parts(&program);
    assert_eq!(parts.iter().map(|(kind, _)| *kind).collect::<Vec<u8>>(), [1, 2, 3, 5, 7, 10, 11]);
    assert!(program.len() < 1000 && program.windows(15).any(|bytes| bytes == b"HTTP/1.1 200 OK"));
    // the numbers with a sign: 64 needs a second byte, or it would mean -64
    assert_eq!([wasm::i32(63), wasm::i32(64), wasm::i32(2000)], [vec![0x41, 63], vec![0x41, 0xC0, 0], vec![0x41, 0xD0, 0x0F]]);
}

#[test]
fn the_plan_of_the_small_site_is_read_and_all_of_it_goes_away() {
    let rig = testkit::rig(testkit::test_limits());
    let plan = plan(&rig.ctx).unwrap();
    assert_eq!((plan.site.as_str(), plan.run.command.as_slice()), (SITE, &["start".to_string(), "${PORT}".to_string()][..]));
    assert!(plan.tree.join("start.wasm").is_file());
    cleared(&rig.ctx).unwrap();
    assert!(!rig.ctx.home.join(FOLDER).exists());
    cleared(&rig.ctx).unwrap();
}

/// Without an engine the program cannot start: the trial says so, and leaves the home as it was.
#[test]
fn a_trial_that_fails_says_why_and_leaves_the_home_as_it_was() {
    let rig = testkit::rig(testkit::test_limits());
    let why = run(&rig.ctx).unwrap_err();
    assert!(why.starts_with("the small site with which azrun tries "), "{why}");
    assert!(!rig.ctx.home.join(FOLDER).exists() && !rig.ctx.home.join("apps").join(SITE).exists());
}

#[test]
fn an_app_that_gives_its_start_page_passes_and_ends() {
    let rig = testkit::rig(testkit::test_limits());
    let plan = testkit::plan(&rig, 1, "", "");
    let run_dir = mounts::run_dir(&rig.ctx.home, &plan.site, 1);
    starts(plan, &rig.ctx).unwrap();
    assert_eq!(rig.ctx.ports.leased(), 0, "its port is free again");
    assert!(run_dir.exists(), "it had a folder");
}
