use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-mac-box-{}-{name}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path.canonicalize().unwrap())
}

fn account() -> JobUser {
    JobUser { uid: 471, place: "/private/var/azci-job".into(), temporary: vec!["/private/var/folders/zz/abc/T".into()] }
}

#[test]
fn a_job_of_somebody_else_needs_a_user_of_its_own() {
    let lack = mac_user::Lack::NoAccount;
    let (user, gaps) = user_for(Sender::Own(Yes::Said), Err(lack.clone()), 501).unwrap();
    assert_eq!((user, &gaps[0]), (User::Person { uid: 501 }, &Gap::NoUser(lack.clone())));
    assert_eq!(user_for(Sender::Own(Yes::NotSaid), Err(lack.clone()), 501), Err(NoBox::NoYes(lack.clone())));
    assert_eq!(user_for(Sender::Member, Err(lack.clone()), 501), Err(NoBox::NoUser(lack)));
    for sender in [Sender::Own(Yes::Said), Sender::Own(Yes::NotSaid), Sender::Member] {
        let (user, gaps) = user_for(sender, Ok(account()), 501).unwrap();
        assert_eq!((user, gaps), (User::Separate(account()), vec![Gap::NoShare, Gap::NoMachine, Gap::NoPs]), "what is missing is always told");
    }
}

#[test]
fn a_job_that_runs_as_the_person_says_so_in_its_first_line() {
    let (_, gaps) = user_for(Sender::Own(Yes::Said), Err(mac_user::Lack::NoAccount), 501).unwrap();
    assert_eq!(gaps[0].of_this_job(), "This job runs as you. Only the macOS sandbox keeps it from your files. A program that it starts can go on running after the job.");
    let (_, gaps) = user_for(Sender::Own(Yes::Said), Ok(account()), 501).unwrap();
    assert!(gaps.iter().all(|gap| gap.of_this_job().starts_with("this job has no ")), "{gaps:?}");
}

#[test]
fn other_systems_and_intel_run_nothing() {
    match may_start() {
        Ok(_) => assert!(cfg!(all(target_os = "macos", target_arch = "aarch64"))),
        Err(NotStarted::NoBox(NoBox::System)) => assert!(!cfg!(target_os = "macos")),
        Err(NotStarted::NoBox(NoBox::IntelMac)) => assert!(cfg!(all(target_os = "macos", not(target_arch = "aarch64")))),
        Err(other) => panic!("{other}"),
    }
}

#[test]
fn the_list_of_processes_is_read_whole_or_not_at_all() {
    let text = "    1     0  12000 Ss\n  400   501   2048 S+\n  401   471 102400 R\n  402   471      0 Z\n  403    -2   100 S\n";
    let all = listed(text).unwrap();
    assert_eq!((all.len(), all[3].state, all[2].memory), (5, State::Ended, 102_400));
    assert!(listed("").is_err() && listed("  1 0 x S\n").is_err() && listed("PID UID\n").is_err());
    let person = User::Person { uid: 501 };
    let pids = |user: &User, in_box: &dyn Fn(u32) -> bool| of_job(&all, user, in_box).iter().map(|one| one.pid).collect::<Vec<_>>();
    assert_eq!(pids(&User::Separate(account()), &|_| false), [401], "all of its user, and none that has ended");
    assert_eq!(pids(&person, &|_| false), [0u32; 0], "a program of the person without the sandbox is left alone");
    assert_eq!(pids(&person, &|_| true), [400], "and never one of another user");
}

#[test]
fn an_app_of_the_person_is_never_a_program_of_the_job() {
    use May::{No, NotKnown, Yes};
    assert!(is_of_job(Yes, Yes, No));
    // a wide sandbox writes in both folders, a narrow one in none; without a sandbox everything is open
    for (sandboxed, inside, beside) in [(Yes, Yes, Yes), (Yes, No, No), (No, Yes, Yes), (No, Yes, No), (Yes, Yes, NotKnown), (Yes, NotKnown, No), (NotKnown, Yes, No)] {
        assert!(!is_of_job(sandboxed, inside, beside), "{sandboxed:?} {inside:?} {beside:?}");
    }
    let marks = Marks::of(Path::new("/s/mac-box/job-1-2")).unwrap();
    assert_eq!((marks.inside, marks.beside), ("/s/mac-box/job-1-2".into(), "/s/mac-box".into()));
}

/// A real sandbox of this Mac, as a job of the person gets it.
#[cfg(target_os = "macos")]
mod on_a_mac {
    use super::*;

    /// The folder of a job with what azci makes in it, its files opened, and the words that start `script` in the sandbox of the job.
    fn job(name_of_test: &str, script: &str) -> (Scratch, PathBuf, Foreign, Vec<OsString>) {
        let base = scratch(name_of_test);
        let job = base.join(FOLDER).join(name());
        let [files, home, seen] = [FILES, HOME, SEEN].map(|folder| job.join(folder));
        for folder in [&job, &files, &home, &seen] {
            made(folder, Opens::No).unwrap();
        }
        let own = Foreign::open(&files, Who::Job).unwrap();
        let mut words = mac_profile::words(&Reach { job: job.clone(), files, home, seen, tools: Tools::here().folder(), temporary: Vec::new(), net: Net::Closed });
        words.extend(["/bin/sh".into(), "-c".into(), script.into(), "sh".into(), job.clone().into()]);
        (base, job, own, words)
    }

    #[test]
    fn the_programs_of_a_job_are_found_by_their_sandbox_and_end() {
        let (_base, job, _own, words) = job("ends", "sleep 300 & exec sleep 300");
        let user = User::Person { uid: crate::native_linux::current_uid() };
        let mut child = mac_profile::command(&words).unwrap().current_dir("/").env_clear().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let until = Instant::now() + TRY_WAIT;
        while now_of_job(&user, &job).unwrap().len() < 2 {
            assert!(Instant::now() < until, "azci does not find the programs of the job");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(end_all(&user, &job), Left::Nothing);
        assert_eq!(system::signal_of(&child.wait().unwrap()), Some(libc::SIGKILL));
    }

    /// A program of the job that goes on running has put a link in the place of a file, after `chmod -R` looked at the name and before it changes it. Here
    /// the link is there from the beginning and is named, which `chmod` follows the same way.
    #[test]
    fn what_opens_the_folder_of_a_job_changes_no_file_beside_it() {
        use std::os::unix::fs::PermissionsExt;
        let (base, job, _own, _words) = job("cleans", "exit 0");
        let (inside, beside, link) = (job.join(FILES).join("own"), base.join("key"), job.join(FILES).join("link"));
        for file in [&inside, &beside] {
            fs::write(file, "x").unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
        }
        std::os::unix::fs::symlink(&beside, &link).unwrap();
        let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
        let changed = |before: Vec<OsString>, file: &Path| {
            let words: Vec<OsString> = before.into_iter().chain(["/bin/chmod".into(), "0644".into(), file.into()]).collect();
            quiet(&words).unwrap()
        };
        let behind = || mac_profile::cleaning(&real_place(&job).unwrap());
        assert!(changed(behind(), &inside) && mode(&inside) == 0o644);
        assert!(!changed(behind(), &link) && mode(&beside) == 0o600);
        // the control: without the profile it is changed
        assert!(changed(Vec::new(), &link) && mode(&beside) == 0o644);
        // and the whole step, with a file that has no rights and that nobody may change, in a folder that nobody may open
        fs::set_permissions(&beside, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&inside, fs::Permissions::from_mode(0o000)).unwrap();
        assert!(quiet(&["/usr/bin/chflags".into(), "uchg".into(), inside.into()]).unwrap());
        fs::set_permissions(job.join(HOME), fs::Permissions::from_mode(0o000)).unwrap();
        cleared(&job, &User::Person { uid: crate::native_linux::current_uid() }).unwrap();
        assert!(!job.exists() && mode(&beside) == 0o600);
    }

    #[test]
    fn a_job_writes_in_its_folders_and_cannot_move_them() {
        let script = "cd \"$1\" || exit 9\necho made > files/made || exit 8\nmv files old && exit 3\nmv home old && exit 4\nrmdir home && exit 5\nmv \"$1\" \"$1-old\" && exit 6\nexit 0";
        let (_base, job, own, words) = job("moves", script);
        let ran = small(&words).unwrap().err(Output::Kept(Cap::first(4096))).run().unwrap();
        assert_eq!(ran.end, End::Code(0), "{}", ran.err.text());
        own.still_there().unwrap();
        assert!(job.join(HOME).is_dir() && job.join(FILES).join("made").exists());
    }
}

#[test]
fn only_a_try_that_says_closed_lets_a_job_start() {
    assert_eq!(judged(End::Code(i32::from(mac_ask::Seen::Closed.code()))), Ok(()));
    assert_eq!(judged(End::Code(0)), Err(NoProfile::SeesEnvironment));
    for other in [End::Code(1), End::Code(2), End::Code(127), End::Signal(9), End::OverTime(TRY_WAIT)] {
        assert!(matches!(judged(other), Err(NoProfile::NothingStarts(_))), "{other:?}");
    }
    let names = |names: &[&str]| holds(names.iter().map(|name| (*name).to_string()));
    assert_eq!((names(&["PATH", "GITHUB_TOKEN"]), names(&["PATH", "HOME"])), (Some("GITHUB_TOKEN".to_string()), None));
}

#[test]
fn the_environment_names_nothing_of_the_person() {
    let all = variables(Path::new("/j"), &Tools::here()).unwrap();
    let of = |name: &str| all.get(name).and_then(|value| value.to_str()).unwrap_or_else(|| panic!("{name}"));
    assert!(of("PATH").starts_with("/j/seen/programs:/j/home/.cargo/bin:") && of("PATH").ends_with("/usr/bin:/bin:/usr/sbin:/sbin"));
    assert_eq!((of("HOME"), of("TMPDIR"), of("GIT_CONFIG_NOSYSTEM"), of("CARGO_HOME")), ("/j/home", "/j/home/temp", "1", "/j/home/.cargo"));
    for name in ["PATH", "HOME", "TMPDIR", "LANG", "SHELL", "CARGO_HOME", "RUSTUP_HOME", "SDKROOT", "DEVELOPER_DIR"] {
        assert!(is_made_here(name) && all.get(name).is_some(), "{name}");
    }
}

#[test]
fn the_folder_of_a_person_is_never_emptied() {
    assert_eq!(emptied(&User::Person { uid: 501 }), Ok(()));
    let wrong = User::Separate(JobUser { temporary: vec!["/Users/me".into()], ..account() });
    assert!(emptied(&wrong).is_err());
}

#[test]
fn only_the_folder_of_a_job_is_ever_removed() {
    let (person, separate) = (User::Person { uid: 501 }, User::Separate(account()));
    assert!(is_job_folder(Path::new("/s/mac-box/job-17-3"), &person) && is_job_folder(Path::new("/private/var/azci-job/job-17-3"), &separate));
    assert!(is_job_folder(Path::new("/s/mac-box").join(name()).as_path(), &person));
    for path in ["/", "", "/s/mac-box", "/s/mac-box/", "/s/mac-box/job-", "/s/mac-box/job-1/..", "/s/mac-box/other", "/s/else/job-1-2", "mac-box/job-1-2", "/s/mac-box/job-1 2"] {
        assert!(!is_job_folder(Path::new(path), &person), "{path}");
        assert!(cleared(Path::new(path), &person).is_err(), "{path}");
    }
    assert!(!is_job_folder(Path::new("/s/mac-box/job-17-3"), &separate));
}

#[test]
fn the_count_of_du_is_never_smaller_than_it_is() {
    let said = |text: &str| summed(text.as_bytes());
    assert_eq!(said("4\t/j/a\n2048\t/j/b\n2052\t/j\n"), Ok((2, 3)));
    // a name with an end of a line in it
    assert_eq!(said("4\t/j/a\n1\tx\n5000\t/j\n"), Ok((4, 3)));
    assert!(said("").is_err() && said("du: no\n").is_err());
}

#[test]
fn a_code_that_is_no_code_is_not_passed() {
    assert_eq!(code_of(0), BoxEnd::Passed);
    assert_eq!(code_of(3), BoxEnd::Code(std::num::NonZeroU8::new(3).unwrap()));
    assert_eq!(code_of(256), BoxEnd::NoAnswer(NoAnswer::NotKnown));
}
