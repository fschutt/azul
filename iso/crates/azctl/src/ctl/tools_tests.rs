//! How azctl finds the programs it still starts, and what a missing one reads like.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::*;

/// A file system that holds exactly `files`.
fn holds(files: &[&str]) -> impl Fn(&Path) -> bool {
    let set: BTreeSet<PathBuf> = files.iter().map(PathBuf::from).collect();
    move |p: &Path| set.contains(p)
}

#[test]
fn a_program_on_the_path_is_found_before_its_usual_places() {
    let dirs = [PathBuf::from("/home/me/bin"), PathBuf::from("/usr/bin")];
    let found = find_in(
        "ssh",
        &dirs,
        &holds(&["/home/me/bin/ssh", "/usr/bin/ssh"]),
        false,
    );
    assert_eq!(found, Some(PathBuf::from("/home/me/bin/ssh")));
}

#[test]
fn a_program_the_short_path_of_a_window_misses_is_found_in_its_usual_places() {
    // AzCtl started from the Finder gets /usr/bin:/bin:/usr/sbin:/sbin; Homebrew's git is elsewhere
    let mut dirs: Vec<PathBuf> = ["/usr/bin", "/bin"].iter().map(PathBuf::from).collect();
    dirs.extend(Program::Git.usual_dirs());
    let found = find_in("git", &dirs, &holds(&["/opt/homebrew/bin/git"]), false);
    assert_eq!(found, Some(PathBuf::from("/opt/homebrew/bin/git")));
}

#[test]
fn the_macos_git_stub_does_not_count_without_the_command_line_tools() {
    let dirs = [
        PathBuf::from("/usr/bin"),
        PathBuf::from("/opt/homebrew/bin"),
    ];
    // only the stub: it would open the installer's dialog and fail, so git is missing
    assert_eq!(find_in("git", &dirs, &holds(&["/usr/bin/git"]), true), None);
    // the stub and Homebrew's: Homebrew's
    assert_eq!(
        find_in(
            "git",
            &dirs,
            &holds(&["/usr/bin/git", "/opt/homebrew/bin/git"]),
            true
        ),
        Some(PathBuf::from("/opt/homebrew/bin/git"))
    );
    // with the Command Line Tools the stub runs their git
    assert_eq!(
        find_in(
            "git",
            &dirs,
            &holds(&[
                "/usr/bin/git",
                "/Library/Developer/CommandLineTools/usr/bin/git"
            ]),
            true
        ),
        Some(PathBuf::from("/usr/bin/git"))
    );
    // elsewhere /usr/bin/git is a git like any other
    assert_eq!(
        find_in("git", &dirs, &holds(&["/usr/bin/git"]), false),
        Some(PathBuf::from("/usr/bin/git"))
    );
}

#[test]
fn a_missing_program_is_an_error_that_names_it_what_needs_it_and_how_to_get_it() {
    let e = missing(Program::Git, "send the secrets store to its remote");
    let body = super::super::out::error_body(&e).error;
    assert_eq!(body.kind, super::super::out::NOT_CONFIGURED);
    assert!(body.message.contains("git"), "{}", body.message);
    assert!(
        body.message
            .contains("send the secrets store to its remote"),
        "{}",
        body.message
    );
    assert!(
        body.message.contains("install"),
        "no way to get it: {}",
        body.message
    );
    let e = missing(Program::Ssh, "copy the disk image to the rescue system");
    let body = super::super::out::error_body(&e).error;
    assert!(
        body.message.contains("OpenSSH") && body.message.contains("ssh"),
        "{}",
        body.message
    );
}

#[test]
fn a_program_on_the_runs_own_path_is_found_and_one_nowhere_is_the_named_error() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join(Program::Scp.file_name());
    std::fs::write(&bin, "").unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("PATH", dir.path());
    let (_run, _entered) = crate::ctx::begin(io);
    assert_eq!(find(Program::Scp).as_deref(), Some(bin.as_path()));
    assert!(Tool::find(Program::Scp, "copy node.toml").is_ok());

    let empty = tempfile::tempdir().unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("PATH", empty.path());
    let (_run, _entered) = crate::ctx::begin(io);
    let usual_has_it = Program::Scp
        .usual_dirs()
        .iter()
        .any(|d| d.join(Program::Scp.file_name()).is_file());
    if !usual_has_it {
        let e = Tool::find(Program::Scp, "copy node.toml").expect_err("scp is nowhere");
        assert!(format!("{e:#}").contains("scp"), "{e:#}");
    }
}

#[test]
fn a_program_that_cannot_be_started_is_reported_with_its_name_and_purpose() {
    let dir = tempfile::tempdir().unwrap();
    let git = Tool {
        program: Program::Git,
        file: dir.path().join("git-that-was-removed"),
        purpose: "fetch the secrets store".to_string(),
    };
    let run = git.with(["fetch"], Limits::overall(Duration::from_secs(5)));
    let e = git.wait(run, "fetch").expect_err("it is not there");
    let text = format!("{e:#}");
    assert!(
        text.contains("git") && text.contains("fetch the secrets store"),
        "{text}"
    );
}

// ---- REVIEW28 X-AR4-18: no program runs without an end -------------------------------------------

#[cfg(unix)]
mod x_ar4_18 {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::super::*;

    /// `/bin/sh`, in place of the program `p`.
    fn sh(p: Program) -> Tool {
        Tool {
            program: p,
            file: "/bin/sh".into(),
            purpose: "test".to_string(),
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A program that outlives its overall limit is ended long before it would have ended itself;
    /// the error says so, with the end of what it had written. A `git push` to a hung remote held a
    /// GUI job and the secrets file for ever.
    #[test]
    fn x_ar4_18_a_program_past_its_overall_limit_is_ended_and_says_so() {
        let git = sh(Program::Git);
        let t = Instant::now();
        let run = git.with(
            ["-c", "echo started >&2; exec sleep 30"],
            Limits::overall(secs(1)),
        );
        let e = git.wait(run, "push").expect_err("ended");
        assert!(
            t.elapsed() < secs(20),
            "it was waited for: {:?}",
            t.elapsed()
        );
        assert_eq!(
            format!("{e:#}"),
            "git push did not end within 1 s and was ended: started"
        );
    }

    /// A program that writes nothing for the silence allowed is ended, one that keeps writing is
    /// not.
    #[test]
    fn x_ar4_18_a_program_silent_for_too_long_is_ended_and_a_talking_one_is_not() {
        let ssh = sh(Program::Ssh);
        let silent = Limits::overall(secs(60)).silent_for(secs(1));
        let e = ssh
            .wait(ssh.with(["-c", "echo hi; exec sleep 30"], silent), "test")
            .expect_err("ended");
        assert!(format!("{e:#}").contains("wrote nothing for 1 s"), "{e:#}");
        // writes every half second for three seconds, then ends: never silent for a second
        let talks = "for i in 1 2 3 4 5 6; do echo tick; sleep 0.5; done";
        let ran = ssh
            .wait(ssh.with(["-c", talks], silent), "test")
            .expect("it kept writing");
        assert!(ran.went_well(), "{ran:?}");
    }

    /// The run's cancel flag ends the program within a moment.
    #[test]
    fn x_ar4_18_a_cancelled_run_ends_its_program() {
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let io = crate::Io::new(std::io::sink(), std::io::sink()).with_cancel(cancel.clone());
        let (_run, _entered) = crate::ctx::begin(io);
        let stop = cancel.clone();
        let flipper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let scp = sh(Program::Scp);
        let t = Instant::now();
        let run = scp.with(["-c", "sleep 30"], Limits::overall(secs(60)));
        let e = scp.wait(run, "test").expect_err("ended");
        flipper.join().unwrap();
        assert!(was_ended(&e) && crate::ctx::was_cancelled(&e), "{e:#}");
        assert!(t.elapsed() < secs(20), "{:?}", t.elapsed());
    }

    /// A program that ends by itself keeps its exit code and both outputs, and what is handed to
    /// its stdin reaches it (the provisioning script goes to `ssh` this way) and is shown.
    #[test]
    fn x_ar4_18_a_program_that_ends_by_itself_keeps_its_status_its_output_and_its_input() {
        let limits = Limits::overall(secs(30));
        let git = sh(Program::Git);
        let run = git.with(["-c", "printf out; printf err >&2; exit 3"], limits);
        let ran = git.wait(run, "test").expect("it ended by itself");
        assert_eq!(ran.end, End::Code(3));
        assert_eq!(
            (&*ran.out.text(), &*ran.err.text(), &*said(&ran)),
            ("out", "err", ": err")
        );

        let seen = Arc::new(Mutex::new(Vec::new()));
        let io = crate::Io::new(std::io::sink(), Shared(seen.clone()));
        let (_run, _entered) = crate::ctx::begin(io);
        let script = azlin_run_program::Input::Bytes(b"the script".to_vec().into());
        let ssh = sh(Program::Ssh);
        let run = shown(ssh.with(["-c", "cat"], limits).input(script));
        let ran = ssh
            .wait(run, "test")
            .expect("stdin is closed after it, so cat ends");
        assert_eq!(ran.out.text(), "the script");
        assert_eq!(*seen.lock().unwrap(), b"the script");
    }

    /// The stderr of a run, which the test reads.
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Shared {
        fn write(&mut self, piece: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(piece);
            Ok(piece.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// git gets no variable of azctl's that is none of its own, and its folder of the PATH is one
    /// of the system: a token of the operator stays in azctl.
    #[test]
    fn a_program_gets_the_variables_that_it_needs_and_no_token() {
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_SECRET_TURSO", "a token")
            .with_var("GIT_SSH_COMMAND", "ssh -v")
            .with_var("PATH", "relative:/usr/bin:/bin");
        let (_run, _entered) = crate::ctx::begin(io);
        let git = sh(Program::Git);
        let ran = git
            .wait(git.with(["-c", "env"], Limits::overall(secs(30))), "test")
            .expect("it ended by itself");
        let env = ran.out.text();
        assert!(env.contains("GIT_SSH_COMMAND=ssh -v"), "{env}");
        assert!(env.contains("PATH=/usr/bin:/bin"), "{env}");
        assert!(!env.contains("AZLIN_SECRET_TURSO"), "{env}");
    }

    /// ssh and scp carry a connect timeout and alive checks, so a server that stops answering ends
    /// the session in about a minute.
    #[test]
    fn x_ar4_18_ssh_and_scp_get_a_connect_timeout_and_alive_checks() {
        let opts = crate::ctl::fleet::rescue_ssh_opts(std::path::Path::new("/tmp/k"), true);
        for o in [
            "ConnectTimeout=20",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=4",
        ] {
            let at = opts.iter().position(|x| x == o);
            assert!(
                at.is_some_and(|i| i > 0 && opts[i - 1] == "-o"),
                "{o} is no -o option of {opts:?}"
            );
        }
    }
}

/// X-DELTA-OPS-CMD-24: a program that was ended (overall limit, silence, a cancel) put the whole of
/// its stderr - up to the 4 MiB `run` keeps - into the error, where `said` quotes the last 1000
/// characters everywhere else; a failed run's text did the same. Both quote the end now, and a
/// short stderr reads as before.
#[test]
fn x_delta_ops_cmd_24_a_long_stderr_is_quoted_by_its_end_not_whole() {
    // 3 MiB of filler, the cause last
    let long = [
        vec![b'x'; 3 << 20],
        b"\nthe real cause: Permission denied\n".to_vec(),
    ]
    .concat();
    let minute = Duration::from_secs(60);
    let e = ended_by_itself(
        Program::Git,
        "git clone",
        ended(End::OverTime(minute), &long),
    )
    .expect_err("ended");
    let said = format!("{e:#}");
    assert!(
        said.len() < 2_000,
        "the whole stderr was quoted: {} bytes",
        said.len()
    );
    assert!(said.contains("the real cause: Permission denied"), "{said}");
    let e = failure(Program::Git, "git clone", &ended(End::Code(128), &long));
    let said = format!("{e:#}");
    assert!(
        said.len() < 2_000,
        "the whole stderr was quoted: {} bytes",
        said.len()
    );
    assert!(said.contains("the real cause: Permission denied"), "{said}");
    // a short one as before
    let short = ended(End::Code(128), b"fatal: could not read from remote\n");
    let e = failure(Program::Git, "clone", &short);
    assert_eq!(
        format!("{e:#}"),
        "git clone: fatal: could not read from remote"
    );
    let e = failure(Program::Git, "clone", &ended(End::Code(128), b""));
    assert_eq!(format!("{e:#}"), "git clone ended with the code 128");
}

/// What a program came to that ended so and wrote `err`.
fn ended(end: End, err: &[u8]) -> Ran {
    let mut ran = Ran {
        end,
        out: Default::default(),
        err: Default::default(),
    };
    ran.err.bytes = err.to_vec();
    ran
}

/// X-DELTA-STRUCT-KIT-4, -5: a program the run's stop ended is the typed stop (so the run ends as a
/// stopped one, exit `CANCELLED`) and says that it was cut in the middle ([`Ended`]); a program
/// that ran past its limit is neither.
#[test]
fn x_delta_struct_kit_4_a_program_the_stop_ended_is_the_typed_stop_and_one_past_its_limit_is_not() {
    let script = "(the provisioning script)";
    let e = ended_by_itself(Program::Ssh, script, ended(End::Stopped, b"")).expect_err("ended");
    assert!(crate::ctx::was_cancelled(&e), "{e:#}");
    assert!(e.chain().any(|c| c.is::<Ended>()), "{e:#}");
    assert!(
        format!("{e:#}").contains("was stopped: the run was cancelled and was ended"),
        "{e:#}"
    );
    let limit = End::OverTime(Duration::from_secs(90 * 60));
    let e = ended_by_itself(Program::Ssh, script, ended(limit, b"")).expect_err("ended");
    assert!(
        !crate::ctx::was_cancelled(&e) && !e.chain().any(|c| c.is::<Ended>()),
        "{e:#}"
    );
}
