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
        assert_eq!((user, gaps), (User::Separate(account()), vec![Gap::NoShare, Gap::SeesNumbers, Gap::NoMachine]), "what is missing is always told");
    }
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
    // a wide sandbox writes both files, a narrow one none; without a sandbox everything is open
    for (sandboxed, inside, beside) in [(Yes, Yes, Yes), (Yes, No, No), (No, Yes, Yes), (No, Yes, No), (Yes, Yes, NotKnown), (Yes, NotKnown, No), (NotKnown, Yes, No)] {
        assert!(!is_of_job(sandboxed, inside, beside), "{sandboxed:?} {inside:?} {beside:?}");
    }
    let marks = Marks::of(Path::new("/s/mac-box/job-1-2")).unwrap();
    assert_eq!((marks.inside, marks.beside), ("/s/mac-box/job-1-2/mark".into(), "/s/mac-box/planted".into()));
}

#[test]
fn only_a_try_that_says_closed_lets_a_job_start() {
    assert_eq!(judged(Some(i32::from(mac_ask::Seen::Closed.code()))), Ok(()));
    assert_eq!(judged(Some(0)), Err(NoProfile::SeesEnvironment));
    for other in [Some(1), Some(2), Some(127), None] {
        assert!(matches!(judged(other), Err(NoProfile::NothingStarts(_))), "{other:?}");
    }
    let names = |names: &[&str]| holds(names.iter().map(|name| (*name).to_string()));
    assert_eq!((names(&["PATH", "GITHUB_TOKEN"]), names(&["PATH", "HOME"])), (Some("GITHUB_TOKEN".to_string()), None));
}

#[test]
fn a_number_that_another_process_has_by_now_gets_no_signal() {
    assert!(is_same(Some(Start(5, 1)), Some(Start(5, 1))));
    for (before, now) in [(Some(Start(5, 1)), Some(Start(5, 2))), (Some(Start(5, 1)), None), (None, Some(Start(5, 1))), (None, None)] {
        assert!(!is_same(before, now));
    }
}

#[test]
fn the_environment_names_nothing_of_the_person() {
    let all = variables(Path::new("/j/programs"), Path::new("/j/home"), &Tools::here());
    let of = |name: &str| all.iter().find(|(there, _)| *there == name).and_then(|(_, value)| value.to_str()).unwrap_or_else(|| panic!("{name}"));
    assert!(of("PATH").starts_with("/j/programs:/") && of("PATH").ends_with("/usr/bin:/bin:/usr/sbin:/sbin"));
    assert_eq!((of("HOME"), of("TMPDIR"), of("GIT_CONFIG_NOSYSTEM"), all.len()), ("/j/home", "/j/home", "1", 7));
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

#[test]
fn a_link_that_leaves_is_seen_by_its_words() {
    for (rel, target, stays) in [("a", "b", true), ("a/b", "../c", true), ("a", "../c", false), ("a/b", "../../c", false), ("a", "/etc", false), ("a/b", "x/../../../y", false), ("a", ".", true)] {
        assert_eq!(stays_inside(Path::new(rel), Path::new(target)), stays, "{rel} -> {target}");
    }
}

#[cfg(unix)]
mod files {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    const MOST: Limits = Limits { cpus: 1, memory: 64, disk: 1, files: 50, processes: 8, open: 64, log: 1, minutes: 1 };

    /// The files of a job, copied in: outside, inside, and what was there.
    fn begun(name: &str) -> (Scratch, PathBuf, PathBuf, List) {
        let base = scratch(name);
        let (out, inside) = (base.join("out"), base.join("in"));
        fs::create_dir_all(out.join("sub")).unwrap();
        fs::create_dir_all(&inside).unwrap();
        fs::write(out.join("sub/program"), "x").unwrap();
        fs::set_permissions(out.join("sub/program"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(out.join("kept"), "kept").unwrap();
        fs::write(base.join("key"), "secret").unwrap();
        let before = copied_in(&out, &inside, Opens::ForGroup).unwrap();
        (base, out, inside, before)
    }

    #[test]
    fn what_goes_in_is_open_for_the_job_and_runs() {
        let (_base, _, inside, before) = begun("in");
        let mode = |name: &str| fs::metadata(inside.join(name)).unwrap().permissions().mode() & 0o7777;
        assert_eq!((mode("sub"), mode("sub/program"), mode("kept"), before.len()), (0o770, 0o770, 0o660, 3));
    }

    #[test]
    fn what_changed_comes_back_and_nothing_else() {
        let (_base, out, inside, before) = begun("back");
        fs::write(out.join("kept"), "changed outside").unwrap();
        fs::create_dir(inside.join("new")).unwrap();
        fs::write(inside.join("new/result"), "result").unwrap();
        fs::set_permissions(inside.join("new/result"), fs::Permissions::from_mode(0o4777)).unwrap();
        symlink("result", inside.join("new/link")).unwrap();
        fs::hard_link(inside.join("new/result"), inside.join("new/second")).unwrap();
        assert_eq!(taken_out(&inside, &out, &before, MOST), Ok(Vec::new()));
        assert_eq!(fs::read(out.join("kept")).unwrap(), b"changed outside");
        assert_eq!((fs::read(out.join("new/second")).unwrap(), fs::read_link(out.join("new/link")).unwrap()), (b"result".to_vec(), "result".into()));
        assert_eq!(fs::metadata(out.join("new/result")).unwrap().permissions().mode() & 0o7777, 0o755, "no set-id bit and nothing for others to write");
    }

    #[test]
    fn no_file_of_this_machine_comes_through_a_link() {
        let (base, out, inside, before) = begun("links");
        symlink(base.join("key"), inside.join("soft")).unwrap();
        fs::hard_link(base.join("key"), inside.join("hard")).unwrap();
        fs::remove_file(inside.join("kept")).unwrap();
        symlink("../key", inside.join("kept")).unwrap();
        let told = taken_out(&inside, &out, &before, MOST).unwrap();
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(fs::symlink_metadata(out.join("soft")).is_err() && fs::symlink_metadata(out.join("hard")).is_err());
        assert_eq!(fs::read(out.join("kept")).unwrap(), b"kept");
    }

    #[test]
    fn a_link_that_stands_outside_is_not_written_through() {
        let (base, out, inside, before) = begun("through");
        fs::create_dir(base.join("elsewhere")).unwrap();
        symlink(base.join("elsewhere"), out.join("door")).unwrap();
        fs::create_dir(inside.join("door")).unwrap();
        fs::write(inside.join("door/file"), "x").unwrap();
        // a file in the place of a link: the link goes, and what it names stays
        symlink(base.join("key"), out.join("name")).unwrap();
        fs::write(inside.join("name"), "mine").unwrap();
        taken_out(&inside, &out, &before, MOST).unwrap();
        assert_eq!(fs::read_dir(base.join("elsewhere")).unwrap().count(), 0);
        assert_eq!((fs::read(base.join("key")).unwrap(), fs::read(out.join("name")).unwrap()), (b"secret".to_vec(), b"mine".to_vec()));
    }

    #[test]
    fn too_many_or_too_large_files_are_an_error() {
        let (_base, out, inside, before) = begun("much");
        fs::write(inside.join("big"), vec![1u8; 2 << 20]).unwrap();
        assert!(taken_out(&inside, &out, &before, MOST).is_err());
        fs::remove_file(inside.join("big")).unwrap();
        (0..60).for_each(|number| fs::write(inside.join(format!("f{number}")), "").unwrap());
        assert!(taken_out(&inside, &out, &before, MOST).is_err());
    }
}
