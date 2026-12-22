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
    assert!(command(Program::Scp, "copy node.toml").is_ok());

    let empty = tempfile::tempdir().unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("PATH", empty.path());
    let (_run, _entered) = crate::ctx::begin(io);
    let usual_has_it = Program::Scp
        .usual_dirs()
        .iter()
        .any(|d| d.join(Program::Scp.file_name()).is_file());
    if !usual_has_it {
        let e = command(Program::Scp, "copy node.toml").expect_err("scp is nowhere");
        assert!(format!("{e:#}").contains("scp"), "{e:#}");
    }
}

#[test]
fn a_program_that_cannot_be_started_is_reported_with_its_name_and_purpose() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("git-that-was-removed");
    let mut c = crate::ctx::command(&gone);
    let e = run(
        &mut c,
        Program::Git,
        "fetch the secrets store",
        Limits::overall(std::time::Duration::from_secs(5)),
    )
    .expect_err("nothing to start");
    let text = format!("{e:#}");
    assert!(
        text.contains("git") && text.contains("fetch the secrets store"),
        "{text}"
    );
}

// ---- REVIEW28 X-AR4-18: no program runs without an end -------------------------------------------

#[cfg(unix)]
mod x_ar4_18 {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::super::*;

    /// `sh -c script`, as a program of this run.
    fn sh(script: &str) -> Command {
        let mut c = crate::ctx::command("sh");
        c.args(["-c", script]);
        c
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A program that outlives its overall limit is ended, with what it had written, long before it
    /// would have ended itself; the error says it did not end in time. A `git push` to a hung
    /// remote held a GUI job and the secrets file for ever.
    #[test]
    fn x_ar4_18_a_program_past_its_overall_limit_is_ended_and_says_so() {
        let l = Limits::overall(secs(1));
        let t = Instant::now();
        let ran = run(
            &mut sh("echo started; exec sleep 30"),
            Program::Git,
            "test",
            l,
        )
        .unwrap();
        assert!(
            t.elapsed() < secs(20),
            "it was waited for: {:?}",
            t.elapsed()
        );
        match &ran {
            Ran::Killed(KillWhy::Overall, o) => {
                assert!(
                    String::from_utf8_lossy(&o.stdout).contains("started"),
                    "{o:?}"
                )
            }
            other => panic!("not ended for its limit: {other:?}"),
        }
        let e = ran.finished(Program::Git, "push", l).unwrap_err();
        let text = format!("{e:#}");
        assert!(text.contains("git push did not end within 1 s"), "{text}");
    }

    /// A program that writes nothing for the silence allowed is ended, one that keeps writing is
    /// not.
    #[test]
    fn x_ar4_18_a_program_silent_for_too_long_is_ended_and_a_talking_one_is_not() {
        let silent = Limits::overall(secs(60)).silent_for(secs(1));
        let ran = run(
            &mut sh("echo hi; exec sleep 30"),
            Program::Ssh,
            "test",
            silent,
        )
        .unwrap();
        assert!(matches!(ran, Ran::Killed(KillWhy::Quiet, _)), "{ran:?}");
        // writes every half second for three seconds, then ends: never silent for a second
        let talking = run(
            &mut sh("for i in 1 2 3 4 5 6; do echo tick; sleep 0.5; done"),
            Program::Ssh,
            "test",
            silent,
        )
        .unwrap();
        match talking {
            Ran::Done(o) => assert!(o.status.success(), "{o:?}"),
            other => panic!("a program that kept writing was ended: {other:?}"),
        }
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
        let t = Instant::now();
        let ran = run(
            &mut sh("sleep 30"),
            Program::Scp,
            "test",
            Limits::overall(secs(60)),
        )
        .unwrap();
        flipper.join().unwrap();
        assert!(matches!(ran, Ran::Killed(KillWhy::Cancelled, _)), "{ran:?}");
        assert!(t.elapsed() < secs(20), "{:?}", t.elapsed());
    }

    /// A program that ends by itself is `Done` with its status and both outputs, and what is
    /// handed to its stdin reaches it (the provisioning script goes to `ssh` this way).
    #[test]
    fn x_ar4_18_a_program_that_ends_by_itself_keeps_its_status_its_output_and_its_input() {
        let l = Limits::overall(secs(30));
        let ran = run(
            &mut sh("printf out; printf err >&2; exit 3"),
            Program::Git,
            "test",
            l,
        )
        .unwrap();
        let Ran::Done(o) = ran else {
            panic!("not done");
        };
        assert_eq!(o.status.code(), Some(3));
        assert_eq!(o.stdout, b"out");
        assert_eq!(o.stderr, b"err");
        assert_eq!(said(&o), ": err");

        let fed = run_fed(
            &mut sh("cat"),
            Program::Ssh,
            "test",
            l,
            Feed {
                stdin: Some(b"the script"),
                echo: false,
            },
        )
        .unwrap();
        let Ran::Done(o) = fed else {
            panic!("not done");
        };
        assert_eq!(
            o.stdout, b"the script",
            "stdin is closed after it, so cat ends"
        );
    }

    /// More output than the cap is read and dropped, not held and not left to block the program.
    #[test]
    fn x_ar4_18_a_program_that_writes_a_flood_is_neither_blocked_nor_held_whole() {
        let l = Limits::overall(secs(60));
        // 6 MiB of zeros on stdout: more than OUTPUT_MAX, which a full pipe would stop at
        let ran = run(
            &mut sh("head -c 6291456 /dev/zero"),
            Program::Git,
            "test",
            l,
        )
        .unwrap();
        let Ran::Done(o) = ran else {
            panic!("not done");
        };
        assert!(o.status.success());
        assert_eq!(o.stdout.len(), OUTPUT_MAX);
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
    let mut out = std::process::Command::new("true").output().unwrap();
    // 3 MiB of filler, the cause last
    out.stderr = [
        vec![b'x'; 3 << 20],
        b"\nthe real cause: Permission denied\n".to_vec(),
    ]
    .concat();
    let limits = Limits::overall(Duration::from_secs(60));
    let e = Ran::Killed(KillWhy::Overall, out.clone())
        .finished(Program::Git, "git clone", limits)
        .expect_err("ended");
    let said = format!("{e:#}");
    assert!(
        said.len() < 2_000,
        "the whole stderr was quoted: {} bytes",
        said.len()
    );
    assert!(said.contains("the real cause: Permission denied"), "{said}");
    let e = failure(Program::Git, "git clone", &out);
    let said = format!("{e:#}");
    assert!(
        said.len() < 2_000,
        "the whole stderr was quoted: {} bytes",
        said.len()
    );
    assert!(said.contains("the real cause: Permission denied"), "{said}");
    // a short one as before
    out.stderr = b"fatal: could not read from remote\n".to_vec();
    let e = failure(Program::Git, "git clone", &out);
    assert_eq!(
        format!("{e:#}"),
        "git git clone: fatal: could not read from remote"
    );
}

/// X-DELTA-STRUCT-KIT-4, -5: a program the run's stop ended is the typed stop (so the run ends as a
/// stopped one, exit `CANCELLED`) and says that it was cut in the middle ([`Ended`]); a program
/// that ran past its limit is neither.
#[test]
fn x_delta_struct_kit_4_a_program_the_stop_ended_is_the_typed_stop_and_one_past_its_limit_is_not() {
    let out = std::process::Command::new("true").output().unwrap();
    let limits = Limits::overall(Duration::from_secs(90 * 60));
    let e = Ran::Killed(KillWhy::Cancelled, out.clone())
        .finished(Program::Ssh, "(the provisioning script)", limits)
        .expect_err("ended");
    assert!(crate::ctx::was_cancelled(&e), "{e:#}");
    assert!(e.chain().any(|c| c.is::<Ended>()), "{e:#}");
    assert!(
        format!("{e:#}").contains("was stopped: the run was cancelled and was ended"),
        "{e:#}"
    );
    let e = Ran::Killed(KillWhy::Overall, out)
        .finished(Program::Ssh, "(the provisioning script)", limits)
        .expect_err("ended");
    assert!(
        !crate::ctx::was_cancelled(&e) && !e.chain().any(|c| c.is::<Ended>()),
        "{e:#}"
    );
}
