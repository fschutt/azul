use std::time::Instant;

use super::*;

fn filter(program: &str, args: &[&str], input: &str) -> Filter {
    Filter {
        program: program.to_string(),
        args: args.iter().map(|a| (*a).to_string()).collect(),
        folder: std::env::temp_dir(),
        path: None,
        input: input.as_bytes().to_vec(),
        time: Duration::from_secs(10),
        max_output: 1024,
    }
}

#[cfg(unix)]
#[test]
fn what_the_program_writes_is_the_answer() {
    let (end, out, err) = run(filter("tr", &["a-z", "A-Z"], "hello\nworld\n"));
    assert_eq!(end, FilterEnd::Exited(Some(0)));
    assert_eq!(String::from_utf8_lossy(&out), "HELLO\nWORLD\n");
    assert_eq!(err, "");
}

#[cfg(unix)]
#[test]
fn an_input_larger_than_a_pipe_does_not_stop_it() {
    let big = "line of text\n".repeat(50_000);
    let mut f = filter("cat", &[], &big);
    f.max_output = 4 * 1024 * 1024;
    let (end, out, _) = run(f);
    assert_eq!(end, FilterEnd::Exited(Some(0)));
    assert_eq!(out.len(), big.len());
}

#[cfg(unix)]
#[test]
fn a_failure_has_its_exit_code_and_its_message() {
    let (end, _, err) = run(filter("sh", &["-c", "echo 'error: expected item' >&2; exit 3"], ""));
    assert_eq!(end, FilterEnd::Exited(Some(3)));
    assert_eq!(err.trim(), "error: expected item");
}

#[test]
fn a_program_that_does_not_exist_says_so() {
    let (end, out, _) = run(filter("azcode-no-such-formatter", &[], "x"));
    assert!(matches!(&end, FilterEnd::NotStarted(why) if why.contains("azcode-no-such-formatter")), "{end:?}");
    assert!(out.is_empty());
}

#[cfg(unix)]
#[test]
fn a_program_that_takes_too_long_is_killed() {
    let mut f = filter("sh", &["-c", "sleep 20"], "");
    f.time = Duration::from_millis(300);
    let started = Instant::now();
    let (end, out, _) = run(f);
    assert_eq!(end, FilterEnd::TimedOut);
    assert!(out.is_empty());
    assert!(started.elapsed() < Duration::from_secs(10), "it did not wait for the sleep");
}

#[cfg(unix)]
#[test]
fn a_program_that_writes_too_much_is_killed_and_its_output_dropped() {
    let mut f = filter("sh", &["-c", "head -c 100000 /dev/zero"], "");
    f.max_output = 1000;
    let (end, out, _) = run(f);
    assert_eq!(end, FilterEnd::TooLarge);
    assert!(out.is_empty());
}
