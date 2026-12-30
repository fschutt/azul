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

/// What a child sees of `name`: `Some(value)` handed to it, `None` when it does not see it.
/// `inherited` names what the process has beside the run.
#[cfg(feature = "host")]
fn seen(c: &std::process::Command, inherited: &[&str], name: &str) -> Option<String> {
    let changed = c.get_envs().find(|(k, _)| *k == OsStr::new(name));
    match changed {
        Some((_, value)) => value.map(|v| v.to_string_lossy().into_owned()),
        None if inherited.contains(&name) => Some("the process's".to_string()),
        None => None,
    }
}

/// The window hands a run its secrets as variables of the run (a server's IPMI password, a token),
/// and the run starts programs: none of them finds a secret in its environment, whether the run
/// or the process has it. A server of the local stack, which is azctl again, does not either.
#[cfg(feature = "host")]
#[test]
fn a_secret_of_the_run_or_of_the_process_reaches_no_child() {
    const SECRETS: [&str; 5] = [
        "AZLIN_IPMI_PASSWORD",
        "AZLIN_SETUP_SECRET",
        "AZCTL_ELSTER_PIN",
        "AZLIN_TURSO_TOKEN",
        "AZLIN_SECRET_TRIAL_CLOUDFLARE_TOKEN",
    ];
    const WEBHOOK: &str = "AZLIN_DISCORD_WEBHOOK";
    const SETTING: &str = "AZLIN_TOKEN_URL";
    let (mut io, _out, _err) = io();
    for name in SECRETS
        .iter()
        .chain(&[WEBHOOK, SETTING, KEY_STORE_PASSPHRASE])
    {
        io = io.with_var(*name, "the run's");
    }
    let (_run, entered) = begin(io);
    let commands = [command("git"), self_command()];
    drop(entered);
    let [git, azctl] = commands;
    for name in SECRETS {
        assert_eq!(seen(&git, &[], name), None, "git sees {name}");
        assert_eq!(seen(&azctl, &[], name), None, "azctl again sees {name}");
    }
    assert_eq!(seen(&git, &[], WEBHOOK), None);
    assert_eq!(seen(&git, &[], KEY_STORE_PASSPHRASE), None);
    // what is no secret arrives, and azctl again opens the same key store
    for (c, name) in [
        (&git, SETTING),
        (&azctl, SETTING),
        (&azctl, WEBHOOK),
        (&azctl, KEY_STORE_PASSPHRASE),
    ] {
        assert_eq!(seen(c, &[], name).as_deref(), Some("the run's"), "{name}");
    }

    // the same names in the process's environment, which a child inherits
    let mut names: Vec<&str> = SECRETS.to_vec();
    names.extend([WEBHOOK, SETTING, KEY_STORE_PASSPHRASE]);
    let inherited = || names.iter().map(OsString::from);
    let (io, _out, _err) = self::io();
    let (_run, entered) = begin(io);
    let git = child("git", inherited(), Reader::is_any_program);
    let azctl = child("azctl", inherited(), Reader::is_azctl_again);
    drop(entered);
    for name in SECRETS {
        assert_eq!(seen(&git, &names, name), None, "git inherits {name}");
        assert_eq!(seen(&azctl, &names, name), None, "azctl inherits {name}");
    }
    assert_eq!(seen(&git, &names, KEY_STORE_PASSPHRASE), None);
    assert!(seen(&git, &names, SETTING).is_some());
    assert!(seen(&azctl, &names, KEY_STORE_PASSPHRASE).is_some());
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
    // a typed error: the typed calls report it as a stop and nobody sorts it by its text
    assert!(e.is::<Cancelled>(), "{e:#}");
    // another run, in the same process, is not cancelled by it
    drop(entered);
    let (other, _o, _e) = io();
    let (_run2, _entered2) = begin(other);
    checkpoint().expect("another run goes on");
}

// ---- the driver: only a read is dropped (OPS-CMD-2) ---------------------------------------------------

/// A thread that sets `cancel` after `after`, as the GUI's Stop does.
fn stop_after(cancel: Arc<AtomicBool>, after: Duration) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        cancel.store(true, Ordering::Relaxed);
    })
}

/// OPS-CMD-2: a run that changes something is not dropped at an await when it is cancelled. It
/// finishes the step it is in, asks the checkpoint, and ends itself with `Cancelled` after its
/// cleanup arm ran - the arm that gives the lease back and writes the record of what was done. The
/// old driver dropped every run at its next await (one test per effect: the driver reads it).
#[test]
fn ops_cmd_2_a_cancelled_change_is_not_dropped_at_an_await_it_ends_itself_at_its_checkpoint() {
    for effect in [
        Effect::Local,
        Effect::Change,
        Effect::Destructive,
        Effect::Money,
    ] {
        let (io, _out, _err) = io();
        let setter = stop_after(io.cancel.clone(), Duration::from_millis(100));
        let (_run, entered) = begin(io);
        let cleaned = Arc::new(AtomicBool::new(false));
        let seen = cleaned.clone();
        let answer = block_on_value(effect, async move {
            // parked at the await a provider call or a copy is when Stop is pressed
            tokio::time::sleep(Duration::from_millis(500)).await;
            let stopped = checkpoint();
            // the cleanup arm: Operation::end and the record of what was done
            seen.store(true, Ordering::SeqCst);
            stopped.map(|()| 0)
        });
        drop(entered);
        setter.join().unwrap();
        assert!(
            cleaned.load(Ordering::SeqCst),
            "{effect:?}: the run was dropped at its await, its cleanup never ran"
        );
        match answer {
            Err(Halt::Failed(e)) => assert!(e.is::<Cancelled>(), "{effect:?}: {e:#}"),
            Err(Halt::Cancelled) => panic!("{effect:?}: dropped at its await"),
            Ok(code) => panic!("{effect:?}: went on past its checkpoint ({code})"),
        }
    }
}

/// A read holds nothing half done: it is still dropped at its next await, and answers
/// "cancelled", also when it would have waited a minute.
#[test]
fn ops_cmd_2_a_cancelled_read_is_still_dropped_at_its_next_await() {
    let (io, _out, _err) = io();
    let setter = stop_after(io.cancel.clone(), Duration::from_millis(100));
    let (_run, entered) = begin(io);
    let went_on = Arc::new(AtomicBool::new(false));
    let seen = went_on.clone();
    let started = std::time::Instant::now();
    let answer = block_on_value(Effect::Read, async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        seen.store(true, Ordering::SeqCst);
        Ok(0)
    });
    drop(entered);
    setter.join().unwrap();
    assert!(matches!(answer, Err(Halt::Cancelled)));
    assert!(!went_on.load(Ordering::SeqCst));
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// The CLI knows what its command does only after it parsed it: the run starts as a read, its row
/// declares the effect, and from then on it is not dropped - and no later declaration turns it
/// back into a read. Through `block_on`, the CLI's own driver: the error is the checkpoint's.
#[test]
fn ops_cmd_2_a_run_that_declares_a_change_after_it_started_is_not_dropped_and_stays_so() {
    let (io, out, err) = io();
    let setter = stop_after(io.cancel.clone(), Duration::from_millis(100));
    let (_run, entered) = begin(io);
    let cleaned = Arc::new(AtomicBool::new(false));
    let seen = cleaned.clone();
    let code = block_on(async move {
        declare_effect(Effect::Destructive);
        // a later, careless declaration of a read does not loosen it
        declare_effect(Effect::Read);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let stopped = checkpoint();
        seen.store(true, Ordering::SeqCst);
        stopped.map(|()| 0)
    });
    drop(entered);
    setter.join().unwrap();
    assert!(cleaned.load(Ordering::SeqCst), "dropped at its await");
    // an error of the command, not a dropped run - and the stop's own exit code (X-DELTA-STRUCT-KIT-4:
    // it exited 1, which AzCtl reads as "the command ended by itself": "the stop came too late")
    assert_eq!(
        code, CANCELLED,
        "a stop that reached a checkpoint exits as a stopped run"
    );
    assert_eq!(err.text(), "error: cancelled\n");
    assert!(out.text().is_empty());
}

/// X-DELTA-STRUCT-KIT-4: only the stop of a checkpoint exits as a stopped run; any other error of a
/// command that changes something, a sentence that says "cancelled" included, exits 1.
#[test]
fn x_delta_struct_kit_4_only_the_stop_of_a_checkpoint_exits_with_the_stops_code() {
    let (io, _out, err) = io();
    let (_run, entered) = begin(io);
    let stop = block_on(async {
        declare_effect(Effect::Change);
        Err(anyhow::Error::new(Cancelled).context("node provision"))
    });
    let words = block_on(async {
        declare_effect(Effect::Change);
        Err(anyhow::anyhow!("cancelled"))
    });
    drop(entered);
    assert_eq!(stop, CANCELLED);
    assert_eq!(words, 1, "words are no stop");
    assert!(
        err.text().contains("error: node provision: cancelled"),
        "{}",
        err.text()
    );
}

/// The stop of a checkpoint is known by its type, with whatever context a command put around it,
/// and an error that only says "cancelled" in words is not one (nobody sorts an error by its text).
#[test]
fn ops_cmd_2_a_stop_is_known_by_its_type_not_by_its_text() {
    let (io, _out, _err) = io();
    io.cancel.store(true, Ordering::Relaxed);
    let (_run, entered) = begin(io);
    let stop = checkpoint().expect_err("a cancelled run");
    drop(entered);
    assert!(was_cancelled(&stop));
    assert!(was_cancelled(
        &stop.context("registered n7").context("node provision")
    ));
    assert!(!was_cancelled(&anyhow::anyhow!("cancelled")));
    assert!(!was_cancelled(&anyhow::anyhow!(
        "the person said no: cancelled"
    )));
}

/// The effects: only a read may be dropped.
#[test]
fn ops_cmd_2_only_a_read_is_droppable() {
    assert!(Effect::Read.droppable());
    for e in [
        Effect::Local,
        Effect::Change,
        Effect::Destructive,
        Effect::Money,
    ] {
        assert!(!e.droppable(), "{e:?}");
    }
}

/// A variable of the process that a run does not see (a test of a run where it is not set, which
/// the process's own environment would hide): `var` says none and a child does not get it; the
/// run's own value of the name still shows, and another run sees the process's.
#[cfg(unix)]
#[test]
fn a_run_can_leave_a_variable_of_the_process_unseen() {
    const NAME: &str = "AZCTL_CTX_TEST_UNSEEN_VARIABLE";
    std::env::set_var(NAME, "the process's");
    let (hiding, _out, _err) = io();
    {
        let (_run, entered) = begin(hiding.without_var(NAME));
        assert_eq!(var_os(NAME), None, "the run sees the process's variable");
        assert!(var(NAME).is_err());
        let seen = command("sh")
            .args(["-c", &format!("printf '%s' \"${{{NAME}-unset}}\"")])
            .output()
            .expect("sh");
        assert_eq!(
            String::from_utf8_lossy(&seen.stdout),
            "unset",
            "a child got it"
        );
        // the run's own value shows over the hidden one
        set_var(NAME, "the run's");
        assert_eq!(var_os(NAME), Some(OsString::from("the run's")));
        drop(entered);
    }
    let (seeing, _out, _err) = io();
    let (_run, entered) = begin(seeing);
    assert_eq!(
        var_os(NAME),
        Some(OsString::from("the process's")),
        "another run sees the process's variable"
    );
    drop(entered);
    std::env::remove_var(NAME);
}
