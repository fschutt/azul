use super::*;
use crate::scratch::Scratch;
use std::fs;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-mac-files-{}-{name}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path.canonicalize().unwrap())
}

#[test]
fn a_link_that_leaves_is_seen_by_its_words() {
    for (rel, target, stays) in [
        ("a", "b", true),
        ("a/b", "../c", true),
        (".git/hooks/pre-push", "../../tools/check", true),
        ("a", "../c", false),
        ("a/b", "../../c", false),
        ("a", "/etc", false),
        ("a/b", "x/../../../y", false),
        // `x` can be a link itself
        ("a/b", "x/../y", false),
        ("a", ".", true),
    ] {
        assert_eq!(inner_link(Path::new(rel), Path::new(target)).is_ok(), stays, "{rel} -> {target}");
    }
}

#[cfg(unix)]
mod files {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    const MOST: Limits = Limits { cpus: 1, memory: 64, disk: 1, files: 50, processes: 8, open: 64, log: 1, minutes: 1 };

    /// The folder as azci has it open. The one of a job is opened by `begun` before the job does anything, as in `mac_box.rs`.
    fn at(path: &Path) -> Foreign {
        Foreign::open(path, azlin_beneath::Who::Job).unwrap()
    }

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
        let before = copied_in(&at(&out), &at(&inside), Opens::ForGroup).unwrap();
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
        assert_eq!(taken_out(&at(&inside), &at(&out), &before, MOST), Ok(Vec::new()));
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
        let told = taken_out(&at(&inside), &at(&out), &before, MOST).unwrap();
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(fs::symlink_metadata(out.join("soft")).is_err() && fs::symlink_metadata(out.join("hard")).is_err());
        assert_eq!(fs::read(out.join("kept")).unwrap(), b"kept");
    }

    #[test]
    fn two_links_that_only_together_lead_out_do_not_come_back_together() {
        let (_base, out, inside, before) = begun("two-links");
        fs::create_dir(inside.join("d")).unwrap();
        symlink("..", inside.join("d/up")).unwrap();
        symlink("d/up/../key", inside.join("note")).unwrap();
        // in the box the second one reads the file beside the folder
        assert_eq!(fs::read(inside.join("note")).unwrap(), b"secret");
        let told = taken_out(&at(&inside), &at(&out), &before, MOST).unwrap();
        assert!(told.len() == 1 && told[0].contains("note"), "{told:?}");
        assert!(out.join("d/up").exists() && fs::symlink_metadata(out.join("note")).is_err());
    }

    #[test]
    fn a_link_of_the_job_does_not_use_one_of_the_person_that_leads_out() {
        let base = scratch("through-persons");
        let (out, inside, notes) = (base.join("out"), base.join("in"), base.join("notes"));
        for folder in [&out, &inside, &notes, &out.join("sub")] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(notes.join("diary"), "secret").unwrap();
        symlink(&notes, out.join("docs")).unwrap();
        symlink("../../notes", out.join("sub/docs")).unwrap();
        let before = copied_in(&at(&out), &at(&inside), Opens::No).unwrap();
        symlink("docs/diary", inside.join("straight")).unwrap();
        // a file that is not there yet: whoever writes to it would make it in the folder of the person
        symlink("docs/new", inside.join("new")).unwrap();
        // `a` comes before `y` in the list, and only `y` says where it goes
        symlink("y/docs/diary", inside.join("a")).unwrap();
        symlink("sub", inside.join("y")).unwrap();
        symlink("round", inside.join("round")).unwrap();
        symlink("sub/made", inside.join("good")).unwrap();
        let told = taken_out(&at(&inside), &at(&out), &before, MOST).unwrap();
        assert_eq!(told.len(), 4, "{told:?}");
        for name in ["straight", "new", "a", "round"] {
            assert!(fs::symlink_metadata(out.join(name)).is_err(), "{name}");
        }
        assert_eq!((fs::read_link(out.join("good")).unwrap(), fs::read_link(out.join("y")).unwrap()), ("sub/made".into(), "sub".into()));
        assert_eq!(fs::read_link(out.join("docs")).unwrap(), notes, "the link of the person stays");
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
        taken_out(&at(&inside), &at(&out), &before, MOST).unwrap();
        assert_eq!(fs::read_dir(base.join("elsewhere")).unwrap().count(), 0);
        assert_eq!((fs::read(base.join("key")).unwrap(), fs::read(out.join("name")).unwrap()), (b"secret".to_vec(), b"mine".to_vec()));
    }

    #[test]
    fn between_two_steps_the_files_go_both_ways() {
        let (_base, out, inside, _) = begun("between");
        let (known, before) = (all_below(&at(&out), 99).unwrap(), all_below(&at(&inside), 99).unwrap());
        // the first step takes a file away and makes one
        fs::remove_file(inside.join("sub/program")).unwrap();
        fs::remove_dir(inside.join("sub")).unwrap();
        fs::write(inside.join("made"), "by the step").unwrap();
        assert_eq!(taken_out(&at(&inside), &at(&out), &before, MOST), Ok(Vec::new()));
        taken_away(&at(&inside), &at(&out), &before).unwrap();
        assert!(!out.join("sub").exists() && out.join("made").exists());
        // azci writes the script of the next one, and changes and takes away files
        drop(known);
        let known = all_below(&at(&out), 99).unwrap();
        fs::create_dir(out.join(".azci-job")).unwrap();
        fs::write(out.join(".azci-job/step.2.sh"), "exit 0").unwrap();
        fs::write(out.join("kept"), "other text").unwrap();
        fs::remove_file(out.join("made")).unwrap();
        carried_in(&at(&out), &at(&inside), &known, Opens::ForGroup).unwrap();
        assert_eq!((fs::read(inside.join(".azci-job/step.2.sh")).unwrap(), fs::read(inside.join("kept")).unwrap()), (b"exit 0".to_vec(), b"other text".to_vec()));
        assert!(!inside.join("made").exists());
        assert_eq!(fs::metadata(inside.join("kept")).unwrap().permissions().mode() & 0o777, 0o660);
    }

    #[test]
    fn a_link_of_the_job_leads_azci_nowhere_between_two_steps() {
        let (base, out, inside, _) = begun("trap");
        let known = all_below(&at(&out), 99).unwrap();
        let person = base.join("person");
        fs::create_dir(&person).unwrap();
        fs::write(person.join("program"), "of the person").unwrap();
        // a folder of the job became a link to a folder of the person
        fs::remove_dir_all(inside.join("sub")).unwrap();
        symlink(&person, inside.join("sub")).unwrap();
        fs::write(out.join("sub/program"), "of azci").unwrap();
        assert!(carried_in(&at(&out), &at(&inside), &known, Opens::No).unwrap_err().contains("it is a link"));
        fs::remove_file(out.join("sub/program")).unwrap();
        assert!(carried_in(&at(&out), &at(&inside), &known, Opens::No).is_err());
        assert_eq!(fs::read(person.join("program")).unwrap(), b"of the person");
        // a file that became a link is made anew, and what it leads to stays
        fs::write(out.join("sub/program"), "x").unwrap();
        fs::remove_file(inside.join("kept")).unwrap();
        symlink(person.join("program"), inside.join("kept")).unwrap();
        fs::remove_file(inside.join("sub")).unwrap();
        fs::write(out.join("kept"), "of azci").unwrap();
        carried_in(&at(&out), &at(&inside), &all_below(&at(&inside), 99).unwrap(), Opens::No).unwrap();
        assert_eq!((fs::read(person.join("program")).unwrap(), fs::read(inside.join("kept")).unwrap()), (b"of the person".to_vec(), b"of azci".to_vec()));
    }

    #[test]
    fn a_link_in_the_place_of_the_whole_folder_leads_azci_nowhere() {
        let (base, out, inside, before) = begun("whole");
        // azci opened it before the job ran
        let (outside, own) = (at(&out), at(&inside));
        let known = all_below(&outside, 99).unwrap();
        let person = base.join("person");
        fs::create_dir(&person).unwrap();
        fs::write(person.join("diary"), "of the person").unwrap();
        fs::write(inside.join("made"), "by the job").unwrap();
        fs::rename(&inside, base.join("old")).unwrap();
        symlink(&person, &inside).unwrap();
        assert!(own.still_there().is_err() && Foreign::open(&inside, azlin_beneath::Who::Job).is_err());
        assert_eq!(taken_out(&own, &outside, &before, MOST), Ok(Vec::new()));
        assert_eq!((fs::read(out.join("made")).unwrap(), out.join("diary").exists()), (b"by the job".to_vec(), false));
        // and in the other direction: what azci writes goes to the folder that it opened
        fs::write(out.join("next"), "of azci").unwrap();
        carried_in(&outside, &own, &known, Opens::No).unwrap();
        assert!(base.join("old/next").exists() && fs::read_dir(&person).unwrap().count() == 1);
    }

    #[test]
    fn too_many_or_too_large_files_are_an_error() {
        let (_base, out, inside, before) = begun("much");
        fs::write(inside.join("big"), vec![1u8; 2 << 20]).unwrap();
        assert!(taken_out(&at(&inside), &at(&out), &before, MOST).is_err());
        fs::remove_file(inside.join("big")).unwrap();
        (0..60).for_each(|number| fs::write(inside.join(format!("f{number}")), "").unwrap());
        assert!(taken_out(&at(&inside), &at(&out), &before, MOST).is_err());
    }
}
