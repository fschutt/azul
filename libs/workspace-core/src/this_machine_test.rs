use super::*;

fn run(script: &str, time: Duration) -> Outcome<Output> {
    let nobody = Target { host: String::new(), port: 0, user: String::new(), key_path: std::path::PathBuf::new(), known_hosts: std::path::PathBuf::new() };
    ThisMachine::new(&Limits::default()).run(&nobody, script, time)
}

#[test]
fn a_script_runs_here_and_its_code_and_both_outputs_come_back() {
    let output = run("echo one; echo two >&2; exit 33", Duration::from_secs(20)).unwrap();
    assert_eq!((output.code, output.stdout.as_str(), output.stderr.as_str(), output.truncated), (33, "one\n", "two\n", false));
}

#[test]
fn a_script_that_does_not_end_is_stopped() {
    let late = run("sleep 60", Duration::from_secs(1)).unwrap_err();
    assert_eq!((late.key.as_str(), late.get("seconds")), ("azworkspace-machine-late", Some("1")));
}

#[test]
fn what_is_too_long_is_cut_and_said() {
    let most = Limits::default().command_output_bytes;
    let output = run(&format!("head -c {} /dev/zero | tr '\\0' x", most + 10), Duration::from_secs(20)).unwrap();
    assert!(output.truncated && output.stdout.len() == most, "{}", output.stdout.len());
}
