use super::*;
use crate::{file_worker::Worker, scratch::Scratch};

/// A folder of a job, a folder of the person with a repository, and the folder of one artifact.
fn bed(name: &str) -> Scratch {
    let bed = Scratch::for_test(&format!("artifact-{name}"));
    for folder in ["work/out/deep", "project/.git", "home", "part"] {
        fs::create_dir_all(bed.join(folder)).unwrap();
    }
    for (file, text) in [("work/out/a.txt", "a"), ("work/out/deep/b.txt", "b"), ("work/out/.hidden", "h"), ("project/.git/config", "of the person"), ("home/key", "of the person")] {
        fs::write(bed.join(file), text).unwrap();
    }
    bed
}

#[test]
fn the_files_of_an_artifact_go_from_a_job_into_a_project_and_to_the_next_job() {
    let bed = bed("whole-way");
    let worker = Worker::locked();
    let taken = worker.take(&bed.join("work"), &bed.join("part"), &["out".to_string()], Hidden::LeftOut, Seen::Here).unwrap();
    assert_eq!(taken, Taken { files: 2, hidden: 1, ..Taken::default() });
    // a job can make a repository, and its settings would name programs for the git of the person
    fs::create_dir_all(bed.join("part/sub/.git")).unwrap();
    fs::write(bed.join("part/sub/.git/config"), "of the job").unwrap();
    assert_eq!(worker.move_into(&bed.join("part"), &bed.join("project"), "app", Whose::Person).unwrap(), 1);
    assert_eq!(fs::read_to_string(bed.join("project/app/deep/b.txt")).unwrap(), "b");
    assert!(!bed.join("part/deep/b.txt").exists() && !bed.join("project/app/sub/.git").exists());
    assert_eq!(fs::read_to_string(bed.join("project/.git/config")).unwrap(), "of the person");
    fs::create_dir(bed.join("next")).unwrap();
    worker.give(&bed.join("project/app"), &bed.join("next"), "").unwrap();
    worker.give(&bed.join("project/app"), &bed.join("next"), "in/here").unwrap();
    for place in ["next/deep/b.txt", "next/in/here/deep/b.txt"] {
        assert_eq!(fs::read_to_string(bed.join(place)).unwrap(), "b", "{place}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_an_artifact_is_never_written_through() {
    let bed = bed("links");
    std::os::unix::fs::symlink("../home", bed.join("project/app")).unwrap();
    fs::write(bed.join("part/key"), "of the job").unwrap();
    let why = Worker::locked().move_into(&bed.join("part"), &bed.join("project"), "app", Whose::Person).unwrap_err();
    assert!(why.contains("a symbolic link or a file is where a folder belongs"), "{why}");
    fs::create_dir(bed.join("next")).unwrap();
    std::os::unix::fs::symlink("../home", bed.join("next/app")).unwrap();
    assert!(Worker::locked().give(&bed.join("part"), &bed.join("next"), "app").is_err());
    assert_eq!(fs::read_to_string(bed.join("home/key")).unwrap(), "of the person");
}

#[cfg(unix)]
#[test]
fn an_artifact_with_a_link_or_a_pipe_in_it_is_given_to_nobody() {
    let bed = bed("odd");
    std::os::unix::fs::symlink("../home/key", bed.join("part/link")).unwrap();
    assert_eq!(all_in(&bed.join("part")).unwrap_err(), "link is a link: an artifact holds files and folders only");
    fs::remove_file(bed.join("part/link")).unwrap();
    let pipe = std::ffi::CString::new(bed.join("part/pipe").to_str().unwrap()).unwrap();
    // SAFETY: a C string that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    assert_eq!(all_in(&bed.join("part")).unwrap_err(), "pipe is no file and no folder: an artifact holds files and folders only");
}

#[test]
fn a_folder_comes_before_what_is_in_it() {
    let bed = bed("order");
    let names: Vec<(String, Kind)> = all_in(&bed.join("work")).unwrap();
    let expected = [("out", Kind::Folder), ("out/.hidden", Kind::File), ("out/a.txt", Kind::File), ("out/deep", Kind::Folder), ("out/deep/b.txt", Kind::File)];
    assert_eq!(names, expected.map(|(name, kind)| (name.to_string(), kind)));
}

/// `azci artifacts RUN --to out` for a run whose list names `app/index.html`.
#[test]
fn a_file_is_handed_over_only_as_the_list_of_the_run_knows_it() {
    let bed = bed("handed");
    let digest = |file: &str| crate::replicate::sha384_of(&bed.join(file)).unwrap();
    let row = |from: &str, to: &str, digest: String| Handed { from: from.to_string(), to: to.to_string(), digest };
    let (from, to) = (bed.join("work/out"), bed.join("project"));
    let good = row("deep/b.txt", "build/app/b.txt", digest("work/out/deep/b.txt"));
    let changed = row("a.txt", "build/app/a.txt", digest("work/out/deep/b.txt"));
    let (placed, done) = Worker::locked().hand_over(&from, &to, &[good.clone(), changed]);
    assert_eq!(placed, ["build/app/b.txt"]);
    assert_eq!(done.unwrap_err(), "build/app/a.txt: the file is not the one the job made (its digest differs)");
    assert_eq!(fs::read_to_string(to.join("build/app/b.txt")).unwrap(), "b");
    assert!(!to.join("build/app/a.txt").exists());
    // a name that leads out of its folder, into a part of the project that is not open
    let (placed, done) = Worker::locked().hand_over(&from, &to, &[row("a.txt", "build/../.git/config", digest("work/out/a.txt"))]);
    assert!(placed.is_empty() && done.is_err(), "{done:?}");
    assert_eq!(fs::read_to_string(to.join(".git/config")).unwrap(), "of the person");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../../../home", to.join("build/app/home")).unwrap();
        let (placed, done) = Worker::locked().hand_over(&from, &to, &[row("a.txt", "build/app/home/key", digest("work/out/a.txt"))]);
        assert!(placed.is_empty() && done.is_err(), "{done:?}");
        assert_eq!(fs::read_to_string(bed.join("home/key")).unwrap(), "of the person");
        // the folder that the person names can be a link of his own
        std::os::unix::fs::symlink("project", bed.join("link")).unwrap();
        let through = Handed { to: "web/b.txt".to_string(), ..good };
        assert_eq!(Worker::locked().hand_over(&from, &bed.join("link"), &[through]), (vec!["web/b.txt".to_string()], Ok(())));
        assert_eq!(fs::read_to_string(to.join("web/b.txt")).unwrap(), "b");
    }
}
