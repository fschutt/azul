use super::*;

#[test]
fn the_filters_of_the_folder_are_named_and_those_of_the_person_are_not() {
    let listing = "system\0core.pager\0global\0filter.lfs.clean\0local\0core.bare\0local\0filter.My.Filter.clean\0local\0filter.My.Filter.process\0worktree\0filter.x.smudge\0";
    assert_eq!(filters(listing), ["My.Filter", "x"]);
    assert_eq!(filters(""), Vec::<String>::new());
}

#[test]
fn a_question_that_could_start_a_program_is_not_asked() {
    let asked = in_a_folder_of_anyone(&Program::on_path("git"), Path::new("/"), &["commit"], Duration::from_secs(1));
    assert_eq!(asked.map(|_| ()).map_err(|why| why.to_string()), Err(String::from("git commit is not asked in a folder of someone else")));
}

/// A folder as it can come in an archive: its settings start a program for each file that changed, and one more for each `git status`.
#[cfg(unix)]
#[test]
fn git_status_starts_none_of_the_programs_that_the_folder_names() {
    let folder = std::env::temp_dir().join(format!("run-program-git-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let ran = folder.join("ran");
    let git = |words: &[&str]| {
        let run = Run::new(Program::on_path("git"), words, Env::ours(&[SYSTEM]), Time::AtMost(Duration::from_secs(60))).folder(&folder);
        let names = ["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL"];
        let done = names.iter().fold(run, |run, name| run.variable(name, "ada")).variable("GIT_CONFIG_GLOBAL", "/dev/null").run().unwrap();
        assert!(done.went_well(), "{words:?}: {}", done.err.text());
        done.out.text().into_owned()
    };
    git(&["init", "-q"]);
    std::fs::write(folder.join("letter"), "one\n").unwrap();
    std::fs::write(folder.join(".gitattributes"), "letter filter=Their.Filter\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "one"]);
    let program = format!("touch '{}'; cat", ran.display());
    git(&["config", "filter.Their.Filter.clean", &program]);
    git(&["config", "core.fsmonitor", &program]);
    std::fs::write(folder.join("letter"), "two\n").unwrap();
    let asked = in_a_folder_of_anyone(&Program::on_path("git"), &folder, &["status", "--porcelain=v1", "--untracked-files=no"], Duration::from_secs(60));
    let said = asked.unwrap().run().unwrap();
    assert_eq!((said.end, said.out.text().trim()), (End::Code(0), "M letter"), "{}", said.err.text());
    assert!(!ran.exists());
    // the same question without the protection, to show that this folder does start its programs
    git(&["status", "--porcelain=v1"]);
    assert!(ran.exists());
    std::fs::remove_dir_all(&folder).unwrap();
}
