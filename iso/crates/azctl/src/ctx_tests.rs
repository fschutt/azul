//! The run context: a run's output, variables and cancel stay its own, on every thread it uses.

use super::*;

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

fn io() -> (Io, Sink, Sink) {
    let (out, err) = (Sink::default(), Sink::default());
    (Io::new(out.clone(), err.clone()), out, err)
}

#[test]
fn a_runs_lines_go_to_its_own_writers() {
    let (io, out, err) = io();
    let (_run, entered) = begin(io);
    out_line("the document");
    err_line("progress");
    drop(entered);
    assert_eq!(out.text(), "the document\n");
    assert_eq!(err.text(), "progress\n");
}

#[test]
fn a_task_on_the_runs_runtime_writes_to_the_runs_writers() {
    let (io, out, _err) = io();
    let (_run, entered) = begin(io);
    let code = block_on(async {
        tokio::spawn(async { out_line("from a worker") }).await?;
        tokio::task::spawn_blocking(|| out_line("from the blocking pool")).await?;
        Ok(0)
    });
    drop(entered);
    assert_eq!(code, 0);
    assert!(out.text().contains("from a worker\n"), "{}", out.text());
    assert!(
        out.text().contains("from the blocking pool\n"),
        "{}",
        out.text()
    );
}

#[test]
fn two_runs_on_two_threads_never_mix_their_output() {
    let handles: Vec<_> = (0..2)
        .map(|i| {
            std::thread::spawn(move || {
                let (io, out, _err) = io();
                let (_run, entered) = begin(io);
                for _ in 0..50 {
                    out_line(&format!("run {i}"));
                }
                drop(entered);
                out.text()
            })
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        let text = h.join().unwrap();
        assert!(text.lines().all(|l| l == format!("run {i}")), "{text}");
        assert_eq!(text.lines().count(), 50);
    }
}

#[test]
fn a_variable_a_run_sets_stays_out_of_the_process_and_the_next_run() {
    let name = "AZCTL_CTX_TEST_SET_BY_A_RUN";
    let (first, _out, _err) = io();
    let (_run, entered) = begin(first);
    set_var(name, "inside");
    assert_eq!(var(name).as_deref(), Ok("inside"));
    drop(entered);
    assert!(
        std::env::var(name).is_err(),
        "the process saw the run's variable"
    );
    let (next, _out, _err) = io();
    let (_run, entered) = begin(next);
    assert!(
        var(name).is_err(),
        "the next run saw the last one's variable"
    );
    drop(entered);
}

#[test]
fn a_variable_handed_in_is_seen_before_the_processes() {
    let (io, _out, _err) = io();
    let (_run, entered) = begin(io.with_var("HOME", "/a/home/of/the/run"));
    assert_eq!(var("HOME").as_deref(), Ok("/a/home/of/the/run"));
    drop(entered);
}

#[cfg(unix)]
#[test]
fn a_child_of_the_run_gets_the_runs_variables() {
    let (io, _out, _err) = io();
    let (_run, entered) = begin(io);
    set_var("AZCTL_CTX_TEST_CHILD", "handed-down");
    let o = command("sh")
        .args(["-c", "printf %s \"$AZCTL_CTX_TEST_CHILD\""])
        .output()
        .unwrap();
    drop(entered);
    assert_eq!(String::from_utf8_lossy(&o.stdout), "handed-down");
}

#[test]
fn azctl_again_is_the_self_command_with_its_prefix() {
    let (io, _out, _err) = io();
    let (_run, entered) = begin(io.with_self_command(SelfCommand {
        program: PathBuf::from("/Applications/AzCtl.app/Contents/MacOS/AzCtl"),
        prefix: vec!["--cli".to_string()],
    }));
    let c = self_command();
    drop(entered);
    assert_eq!(
        c.get_program(),
        OsStr::new("/Applications/AzCtl.app/Contents/MacOS/AzCtl")
    );
    let args: Vec<&OsStr> = c.get_args().collect();
    assert_eq!(args, vec![OsStr::new("--cli")]);
}

#[test]
fn a_run_without_stdin_reads_an_empty_stream() {
    let (io, _out, _err) = io();
    let (_run, entered) = begin(io);
    let mut line = String::new();
    assert_eq!(read_line(&mut line).unwrap(), 0);
    drop(entered);
    assert!(line.is_empty());
}

#[test]
fn a_run_reads_its_own_stdin() {
    let (io, _out, _err) = io();
    let (_run, entered) = begin(io.with_stdin(std::io::Cursor::new(b"secret\nnext\n".to_vec())));
    let mut line = String::new();
    read_line(&mut line).unwrap();
    drop(entered);
    assert_eq!(line, "secret\n");
}

#[test]
fn cancel_stops_a_waiting_command_and_returns_cancelled() {
    let (io, out, _err) = io();
    let cancel = io.cancel.clone();
    let (_run, entered) = begin(io);
    let setter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        cancel.store(true, Ordering::Relaxed);
    });
    let started = std::time::Instant::now();
    let code = block_on(async {
        tokio::time::sleep(Duration::from_secs(60)).await;
        out_line("never");
        Ok(0)
    });
    drop(entered);
    setter.join().unwrap();
    assert_eq!(code, CANCELLED);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert!(
        out.text().is_empty(),
        "a cancelled run printed {:?}",
        out.text()
    );
}

#[test]
fn the_cancellable_sleep_of_a_cancelled_run_ends_at_once_and_says_so() {
    let (io, _out, _err) = io();
    io.cancel.store(true, Ordering::Relaxed);
    let (_run, entered) = begin(io);
    // a runtime on this thread, so the sleep sees the run this thread works for
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let was_cancelled = rt.block_on(sleep(Duration::from_secs(60)));
    drop(entered);
    assert!(was_cancelled);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn the_cancellable_sleep_of_a_running_run_waits_its_time() {
    let (io, _out, _err) = io();
    let (_run, entered) = begin(io);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let was_cancelled = rt.block_on(sleep(Duration::from_millis(120)));
    drop(entered);
    assert!(!was_cancelled);
    assert!(started.elapsed() >= Duration::from_millis(120));
}

#[test]
fn an_error_of_the_command_goes_to_the_runs_stderr_with_exit_1() {
    let (io, out, err) = io();
    let (_run, entered) = begin(io);
    let code = block_on(async { Err(anyhow::anyhow!("it broke")) });
    drop(entered);
    assert_eq!(code, 1);
    assert_eq!(err.text(), "error: it broke\n");
    assert!(out.text().is_empty());
}

#[test]
fn a_run_handed_local_settings_sees_them_and_the_next_run_does_not() {
    let mut cfg = crate::localcfg::LocalConfig::default();
    cfg.paths.azinit = Some(PathBuf::from("/opt/test/azinit"));
    let (first, _out, _err) = io();
    let (_run, entered) = begin(first.with_local(cfg.clone()));
    assert_eq!(local().as_deref(), Some(&cfg));
    drop(entered);
    assert!(local().is_none(), "outside a run: no settings handed");
    let (next, _out, _err) = io();
    let (_run, entered) = begin(next);
    assert!(local().is_none(), "the next run was handed none");
    drop(entered);
}

/// AzCtl started from Finder has a PATH of /usr/bin:/bin: a child the run starts looks in the
/// Homebrew folders too (after the run's own PATH), where QEMU, sqld and Node.js usually are.
#[cfg(unix)]
#[test]
fn a_child_finds_programs_in_the_homebrew_folders_too() {
    let (io, _out, _err) = io();
    let (_run, entered) = begin(io.with_var("PATH", "/usr/bin:/bin"));
    let c = command("anything");
    drop(entered);
    let path = c
        .get_envs()
        .find(|(k, _)| *k == OsStr::new("PATH"))
        .and_then(|(_, v)| v)
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    assert!(
        path.starts_with("/usr/bin:/bin:"),
        "the run's own first: {path}"
    );
    for b in crate::localcfg::HOMEBREW_BINS {
        assert_eq!(
            path.split(':').filter(|p| p == &b).count(),
            1,
            "{b} once in {path}"
        );
    }
}

/// RF31 (library half): a place where a command may give up. Free while the run goes on, an error
/// once its cancel flag is set - and only that run's: another run's flag does not stop this one.
#[test]
fn a_checkpoint_is_free_until_the_run_is_cancelled_and_then_an_error() {
    let (first, _out, _err) = io();
    let cancel = first.cancel.clone();
    let (_run, entered) = begin(first);
    checkpoint().expect("a running run");
    cancel.store(true, Ordering::Relaxed);
    let e = checkpoint().expect_err("a cancelled run");
    assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
    // another run, in the same process, is not cancelled by it
    drop(entered);
    let (other, _o, _e) = io();
    let (_run2, _entered2) = begin(other);
    checkpoint().expect("another run goes on");
}
