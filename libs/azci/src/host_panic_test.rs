use super::*;
use crate::{
    engine::{Runtime, WasmerChild},
    job::Spec,
};

const TAG: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn a_tag_is_32_hex_digits_and_new_each_time() {
    let (one, two) = (new_tag().unwrap(), new_tag().unwrap());
    assert!(is_tag(&one), "{one}");
    assert!(is_tag(&two), "{two}");
    assert_ne!(one, two);
    assert!(!is_tag("0123456789ABCDEF0123456789ABCDEF"));
    assert!(!is_tag("0123"));
}

#[test]
fn the_line_of_a_host_panic_has_the_tag_and_one_space_for_each_run_of_white_space() {
    let made = line(TAG, "lib/wasix/src/os/task.rs:12:5", "called `Option::unwrap()`\n  on a   `None` value");
    assert_eq!(made, format!("wasmer host panic [{TAG}]: panicked at lib/wasix/src/os/task.rs:12:5: called `Option::unwrap()` on a `None` value"));
}

#[test]
fn only_a_line_that_starts_with_the_tag_of_the_run_is_a_host_panic() {
    let tagged = line(TAG, "src/a.rs:1:2", "boom");
    assert_eq!(reason_in(&tagged, TAG).as_deref(), Some("the engine panicked (host): panicked at src/a.rs:1:2: boom"));
    assert_eq!(reason_in(&format!("{tagged}\r\n"), TAG).as_deref(), Some("the engine panicked (host): panicked at src/a.rs:1:2: boom"));
    // another run's tag, the guest's own panic message, and the tagged text in the middle of a line
    assert_eq!(reason_in(&line("fedcba9876543210fedcba9876543210", "src/a.rs:1:2", "boom"), TAG), None);
    assert_eq!(reason_in("thread 'main' panicked at src/lib.rs:3:5:", TAG), None);
    assert_eq!(reason_in(&format!("guest says: {tagged}"), TAG), None);
    assert_eq!(reason_in(&format!(" {tagged}"), TAG), None);
    assert_eq!(reason_in(&format!("wasmer host panic [{TAG}] panicked"), TAG), None);
    // no tag in the environment of the engine is no tag at all
    assert_eq!(reason_in("wasmer host panic []: panicked at x:1:1: y", ""), None);
}

#[test]
fn a_reason_keeps_at_most_300_characters() {
    let long = line(TAG, "src/a.rs:1:2", &"x".repeat(5000));
    let reason = reason_in(&long, TAG).unwrap();
    assert_eq!(reason.chars().count(), "the engine panicked (host): ".len() + REASON_CHARS);
}

#[test]
fn a_whole_output_is_read_line_by_line() {
    let output = format!("thread 'main' panicked at src/lib.rs:3:5:\nexplicit panic\n{}\nmore\n", line(TAG, "src/b.rs:4:1", "bad"));
    assert_eq!(reason_in_output(&output, TAG).as_deref(), Some("the engine panicked (host): panicked at src/b.rs:4:1: bad"));
    assert_eq!(reason_in_output("thread 'main' panicked at src/lib.rs:3:5:\nexplicit panic\n", TAG), None);
}

#[test]
fn a_host_panic_fails_a_job_that_ended_with_0_and_leaves_a_failed_one_failed() {
    let reason = reason_in(&line(TAG, "src/a.rs:1:2", "boom"), TAG);
    assert_eq!(judge((Status::Passed, Some(0)), reason.as_deref()), (Status::Failed, Some(PANIC_EXIT)));
    assert_eq!(judge((Status::Passed, Some(0)), None), (Status::Passed, Some(0)));
    assert_eq!(judge((Status::Failed, Some(3)), reason.as_deref()), (Status::Failed, Some(3)));
    assert_eq!(judge((Status::Failed, Some(3)), None), (Status::Failed, Some(3)));
    assert_eq!(judge((Status::Cancelled, None), reason.as_deref()), (Status::Cancelled, None));
}

#[test]
fn a_watch_sees_the_tagged_line_at_the_start_of_a_line_only() {
    let watch = Watch::with_tag(TAG.to_string());
    let mut copied = Vec::new();
    let input = format!(
        "thread 'main' panicked at src/lib.rs:3:5:\n{}{}\n{}\n",
        "y".repeat(70_000),
        line(TAG, "src/in/the/middle.rs:1:1", "no"),
        line(TAG, "src/c.rs:9:9", "first")
    );
    assert!(matches!(watch.pass(input.as_bytes(), &mut copied), Copied::Whole));
    assert_eq!(copied, input.as_bytes(), "the stream is copied whole");
    assert_eq!(watch.found().as_deref(), Some("the engine panicked (host): panicked at src/c.rs:9:9: first"));

    let guest = Watch::with_tag(TAG.to_string());
    let panicked = format!("thread 'main' panicked at src/lib.rs:3:5:\n{}\n", line("fedcba9876543210fedcba9876543210", "x:1:1", "y"));
    assert!(matches!(guest.pass(panicked.as_bytes(), std::io::sink()), Copied::Whole));
    assert_eq!(guest.found(), None);
}

#[test]
fn the_tag_goes_into_the_environment_of_the_engine_and_not_into_its_env_words() {
    let watch = Watch::with_tag(TAG.to_string());
    let spec = Spec { command: "true".to_string(), variables: vec![("A".to_string(), "b".to_string())], ..Spec::default() };
    let mut command = WasmerChild::new("/opt/wasmer").command(&crate::runner::wasmer_args(None, &spec, None), &crate::engine_lock::Reach::nothing(crate::engine_lock::Lock::Off)).unwrap();
    let command = command.command();
    watch.give(command);
    let env: Vec<_> = command.get_envs().filter(|(name, _)| *name == TAG_ENV).map(|(_, value)| value.map(|v| v.to_string_lossy().into_owned())).collect();
    assert_eq!(env, vec![Some(TAG.to_string())]);
    let args: Vec<String> = command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect();
    assert!(args.iter().any(|arg| arg == "A=b"), "{args:?}");
    assert!(args.iter().all(|arg| !arg.contains(TAG) && !arg.contains(TAG_ENV)), "{args:?}");
}
