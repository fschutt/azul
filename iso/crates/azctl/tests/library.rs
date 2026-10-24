//! azctl as a library, as the AzCtl GUI calls it: a run writes to the writers it was handed and
//! never to the process, comes back with its exit code instead of ending the process, and runs
//! beside another run without the two mixing.

use std::io::Write;
use std::sync::{Arc, Mutex};

/// A writer the test reads back.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// A config dir, a dev state dir and a keychain file of the test's own: nothing reads the
/// operator's.
fn isolated(dir: &std::path::Path) -> Vec<(String, String)> {
    let at = |p: &str| dir.join(p).display().to_string();
    vec![
        ("HOME".to_string(), at("home")),
        ("AZLIN_CONFIG_DIR".to_string(), at("config")),
        ("AZLIN_DEV_STATE".to_string(), at("dev")),
        ("AZLIN_KEYCHAIN".to_string(), "file".to_string()),
        ("AZLIN_KEYCHAIN_PASSPHRASE".to_string(), "test".to_string()),
    ]
}

/// `azctl <args>` in this process: the exit code, stdout, stderr.
fn run(args: &[&str], vars: &[(String, String)]) -> (i32, String, String) {
    let (out, err) = (Sink::default(), Sink::default());
    let mut io = azctl::Io::new(out.clone(), err.clone());
    for (k, v) in vars {
        io = io.with_var(k, v);
    }
    let code = azctl::run(args.iter().map(|s| s.to_string()).collect(), io);
    (code, out.text(), err.text())
}

/// The one JSON document a `--json` run printed.
fn document(stdout: &str) -> serde_json::Value {
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "one document, got {stdout:?}");
    serde_json::from_str(lines[0]).unwrap()
}

#[test]
fn version_is_written_to_the_runs_stdout() {
    let (code, out, err) = run(&["version"], &[]);
    assert_eq!(code, 0);
    assert!(out.starts_with("azctl "), "{out:?}");
    assert!(err.is_empty(), "{err:?}");
}

#[test]
fn help_comes_back_with_exit_0_instead_of_ending_the_process() {
    // clap's own `exit` would end this test binary here
    let (code, out, _err) = run(&["--help"], &[]);
    assert_eq!(code, 0);
    assert!(out.contains("Usage:"), "{out:?}");
}

#[test]
fn a_command_that_does_not_parse_answers_a_usage_document_with_exit_2() {
    let (code, out, _err) = run(&["--json", "no-such-command"], &[]);
    assert_eq!(code, 2);
    let doc = document(&out);
    assert_eq!(doc["error"]["kind"], "usage", "{doc}");
}

#[test]
fn a_command_that_does_not_parse_in_text_mode_says_so_on_stderr_with_exit_2() {
    let (code, out, err) = run(&["no-such-command"], &[]);
    assert_eq!(code, 2);
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("no-such-command"), "{err:?}");
}

#[test]
fn no_arguments_print_the_usage_on_stderr_with_exit_2() {
    let (code, out, err) = run(&[], &[]);
    assert_eq!(code, 2);
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("usage") || err.contains("Usage"), "{err:?}");
}

#[test]
fn config_show_answers_its_document_for_the_runs_environment() {
    let dir = tempfile::tempdir().unwrap();
    let (code, out, err) = run(&["--json", "--env", "trial", "config", "show"], &isolated(dir.path()));
    assert_eq!(code, 0, "{err}");
    let doc = document(&out);
    assert_eq!(doc["command"], "config show", "{doc}");
    assert_eq!(doc["env"], "trial", "{doc}");
}

#[test]
fn two_runs_at_once_each_get_their_own_document() {
    let dir = tempfile::tempdir().unwrap();
    let vars = isolated(dir.path());
    let handles: Vec<_> = ["trial", "live"]
        .into_iter()
        .map(|env| {
            let vars = vars.clone();
            std::thread::spawn(move || {
                let mut docs = Vec::new();
                for _ in 0..5 {
                    let (code, out, err) = run(&["--json", "--env", env, "config", "show"], &vars);
                    assert_eq!(code, 0, "{err}");
                    docs.push(document(&out));
                }
                (env, docs)
            })
        })
        .collect();
    for h in handles {
        let (env, docs) = h.join().unwrap();
        for doc in docs {
            assert_eq!(doc["env"], env, "the {env} run got {doc}");
        }
    }
}

#[test]
fn a_variable_handed_to_a_run_stays_out_of_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = isolated(dir.path());
    vars.push(("AZCTL_LIBRARY_TEST_ONLY_IN_THE_RUN".to_string(), "1".to_string()));
    let (code, _out, err) = run(&["--json", "--env", "trial", "config", "show"], &vars);
    assert_eq!(code, 0, "{err}");
    assert!(std::env::var("AZCTL_LIBRARY_TEST_ONLY_IN_THE_RUN").is_err());
}

#[test]
fn the_token_server_refuses_to_run_inside_another_program() {
    let (code, out, err) = run(&["token", "--help"], &[]);
    assert_eq!(code, 2);
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("own process"), "{err:?}");
}

#[cfg(feature = "dev")]
#[test]
fn the_dev_servers_refuse_to_run_inside_another_program() {
    for role in ["lb", "proxy", "acme-mock", "pay-sandbox"] {
        let (code, _out, err) = run(&[role], &[]);
        assert_eq!(code, 2, "{role}");
        assert!(err.contains("own process"), "{role}: {err:?}");
    }
}

#[test]
fn a_cancelled_run_comes_back_with_the_cancelled_code_and_no_document() {
    let dir = tempfile::tempdir().unwrap();
    let (out, err) = (Sink::default(), Sink::default());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut io = azctl::Io::new(out.clone(), err.clone()).with_cancel(cancel);
    for (k, v) in isolated(dir.path()) {
        io = io.with_var(k, v);
    }
    let code = azctl::run(
        ["--json", "--env", "trial", "config", "show"].iter().map(|s| s.to_string()).collect(),
        io,
    );
    assert_eq!(code, azctl::CANCELLED);
    assert!(out.text().is_empty(), "{:?}", out.text());
}
