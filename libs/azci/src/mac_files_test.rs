use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-mac-files-{}-{name}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path.canonicalize().unwrap())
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
