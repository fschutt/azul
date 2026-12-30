use std::fs;

use super::*;
use crate::ci_remote::fault_of;
use crate::job::{Spec, Store};
use crate::mesh::net::scratch;

#[cfg(unix)]
#[test]
fn a_link_in_the_work_folder_is_named_in_the_log_and_its_target_stays_out_of_the_out_folder() {
    let keep1 = scratch("remote-copy-store");
    let store = Store::open_at(keep1.join("store")).unwrap();
    let job = store.create(&Spec::default()).unwrap();
    let kept = scratch("remote-copy-secret");
    let secret = kept.join("key");
    fs::write(&secret, "the bytes of a file of this machine").unwrap();
    fs::write(job.work().join("result.txt"), "the output").unwrap();
    std::os::unix::fs::symlink(&secret, job.work().join("door")).unwrap();
    let out = scratch("remote-copy-out");
    copy_out(&Ok(Worker::locked()), &job, &out, &["result.txt".to_string(), "door".to_string()]);
    assert_eq!(fs::read_to_string(out.join("result.txt")).unwrap(), "the output");
    assert!(fs::symlink_metadata(out.join("door")).is_err(), "the link and the bytes behind it stay out of the out folder");
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains("door: a link stays in the work folder"), "{log}");
}

#[test]
fn a_file_that_is_gone_from_the_work_folder_is_named() {
    let keep2 = scratch("remote-gone-store");
    let store = Store::open_at(keep2.join("store")).unwrap();
    let job = store.create(&Spec::default()).unwrap();
    let out = scratch("remote-gone-out");
    // the caller writes the lines into the log, with the files that did not come
    let missing = copy_out(&Ok(Worker::locked()), &job, &out, &["missing.txt".to_string()]);
    assert!(matches!(missing.as_slice(), [line] if line.starts_with("missing.txt:")), "{missing:?}");
    assert!(!out.join("missing.txt").exists());
}

/// This machine cannot read its own key, for example: a job that never left can go elsewhere, one that the other machine has cannot.
#[test]
fn a_follower_that_cannot_start_says_it_in_the_job() {
    let keep3 = scratch("remote-no-follower");
    let store = Store::open_at(keep3.join("store")).unwrap();
    let job = |code: Option<&str>| {
        let job = store.create(&Spec::default()).unwrap();
        remote::write(&job, &Record { node: "box".to_string(), job: code.map(str::to_string), ..Record::default() }).unwrap();
        job
    };
    // a workflow job: only such a one is given to another machine
    let never_left = job(None);
    fs::write(never_left.dir.join("parts"), "").unwrap();
    cannot_follow(&never_left, "the key cannot be read".to_string(), Duration::ZERO).unwrap();
    assert_eq!(never_left.state().status, Status::Failed);
    assert!(matches!(fault_of(&never_left), Some(Fault::TurnedAway(why)) if why.contains("the key cannot be read")));

    // any other job says it in its log
    let plain = job(None);
    cannot_follow(&plain, "the key cannot be read".to_string(), Duration::ZERO).unwrap();
    assert_eq!((plain.state().status, plain.state().exit), (Status::Failed, Some(127)));
    assert!(fs::read_to_string(plain.log_path()).unwrap().contains("the key cannot be read"));

    let there = job(Some("b0x"));
    cannot_follow(&there, "the key cannot be read".to_string(), Duration::ZERO).unwrap();
    assert!(!remote::ended(&there), "the next look at the job asks the box again");
    assert!(remote::read(&there).unwrap().note.contains("the key cannot be read"));

    // another follower has it: this one says nothing
    let followed = job(None);
    let _alone = crate::fsio::lock_file_for(&followed.dir.join("follow.lock"), Duration::ZERO).unwrap().unwrap();
    cannot_follow(&followed, "the key cannot be read".to_string(), Duration::ZERO).unwrap();
    assert!(!remote::ended(&followed));

    // the job has passed meanwhile: the end of a follower that cannot start would be "turned away" here
    let passed = job(None);
    end(&passed, Status::Passed, Some(0), None);
    cannot_follow(&passed, "the key cannot be read".to_string(), Duration::ZERO).unwrap();
    assert_eq!(passed.state().status, Status::Passed);
}

#[cfg(unix)]
#[test]
fn a_file_of_a_job_elsewhere_goes_neither_through_a_link_in_the_out_folder_nor_through_one_in_the_work_folder() {
    let keep = scratch("remote-links-store");
    let store = Store::open_at(keep.join("store")).unwrap();
    let job = store.create(&Spec::default()).unwrap();
    let (out, outside) = (scratch("remote-links-out"), scratch("remote-links-outside"));
    fs::write(outside.join("theirs.txt"), "theirs").unwrap();
    for link in ["agents", "alone"] {
        std::os::unix::fs::symlink(&*outside, out.join(link)).unwrap();
    }
    for folder in ["agents", "plain"] {
        fs::create_dir_all(job.work().join(folder)).unwrap();
        fs::write(job.work().join(folder).join("new.plist"), "of the job").unwrap();
    }
    std::os::unix::fs::symlink(&*outside, job.work().join("inner")).unwrap();
    let missing = copy_out(&Ok(Worker::locked()), &job, &out, &["agents/new.plist", "inner/theirs.txt", "plain/new.plist"].map(str::to_string));
    assert!(!outside.join("new.plist").exists(), "the file went through the link");
    assert!(!out.join("inner").exists(), "a file of this machine came into the out folder");
    assert!(matches!(missing.as_slice(), [line] if line.starts_with("agents/new.plist:") && line.contains("link")), "{missing:?}");
    assert_eq!(fs::read_to_string(out.join("plain/new.plist")).unwrap(), "of the job");
    assert_eq!(fs::read_link(out.join("alone")).unwrap(), *outside);
}

/// The settings of a repository can name programs, and the next `git status` of the person starts them.
#[cfg(unix)]
#[test]
fn the_git_folder_of_a_job_elsewhere_stays_out_of_the_out_folder() {
    let keep = scratch("remote-git-store");
    let store = Store::open_at(keep.join("store")).unwrap();
    let job = store.create(&Spec::default()).unwrap();
    let out = scratch("remote-git-out");
    // the out folder is a checkout with a second one in it
    for repository in ["", "sub/"] {
        fs::create_dir_all(out.join(format!("{repository}.git"))).unwrap();
        fs::write(out.join(format!("{repository}.git/config")), "of the person").unwrap();
    }
    let names = [".git/config", ".GIT/config", "GIT~1/config", "sub/.git/config", "new/.git/config", "sub/new.txt"].map(str::to_string);
    for name in &names {
        let file = job.work().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "of the job").unwrap();
    }
    let missing = copy_out(&Ok(Worker::locked()), &job, &out, &names);
    for settings in [".git/config", "sub/.git/config"] {
        assert_eq!(fs::read_to_string(out.join(settings)).unwrap(), "of the person", "{settings}");
    }
    assert!(!out.join("GIT~1/config").exists() && !out.join("new/.git").exists());
    assert_eq!(fs::read_to_string(out.join("sub/new.txt")).unwrap(), "of the job");
    // they are no files that got lost: the job passes, and the log has one line for all of them
    assert!(missing.is_empty(), "{missing:?}");
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert_eq!(log.matches("5 files of a .git were left out").count(), 1, "{log}");
}
