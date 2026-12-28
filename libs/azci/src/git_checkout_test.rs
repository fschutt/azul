use std::path::PathBuf;

use super::*;
use crate::git_wire::tests::{commit, git, id, word, Bed};

fn open(at: &Path) -> Repository {
    Repository::at(at).unwrap()
}

fn lines(at: &Path, words: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = String::from_utf8(git(at, words, b"")).unwrap().split('\0').filter(|line| !line.is_empty()).map(str::to_string).collect();
    all.sort();
    all
}

/// Compares the folder with the commit that `HEAD` of the repository `at` is on.
fn against(at: &Path, folder: &Path, others: Others) -> Compared {
    open(at).compared(folder, id(&word(at, &["rev-parse", "HEAD"])), others).unwrap()
}

fn other(path: &str) -> Compared {
    Compared::Other(path.to_string())
}

/// The files of `HEAD` in a new folder, as git writes them.
fn copied(bed: &Bed, at: &Path, name: &str) -> PathBuf {
    let to = bed.folder(name);
    git(at, &["checkout-index", "-a", &format!("--prefix={}/", to.display())], b"");
    to
}

#[test]
fn the_files_of_a_folder_are_named_from_there() {
    let bed = Bed::new("checkout-files");
    let at = bed.folder("a");
    commit(&at, &[("top", "x"), ("libs/one/a", "x"), ("libs/one/deep/b", "x"), ("libs/one-more", "x")]);
    fs::write(at.join("libs/one/new"), "x").unwrap();
    fs::write(at.join("new"), "x").unwrap();
    commit(&bed.folder("a/libs/one/other"), &[("c", "x")]);
    for folder in ["", "libs", "libs/one"] {
        let below = at.join(folder);
        assert_eq!(open(&below).files(Which::Tracked).unwrap(), lines(&below, &["ls-files", "-z"]), "{folder}");
        assert_eq!(open(&below).files(Which::Loose).unwrap(), lines(&below, &["ls-files", "-z", "--others", "--exclude-standard"]), "{folder}");
        assert_eq!(open(&below).files(Which::Both).unwrap(), lines(&below, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"]), "{folder}");
    }
    assert_eq!(open(&at.join(".git")).files(Which::Both), Err(Trouble::Read(NotRead::NoFiles)));
}

#[test]
fn a_submodule_counts_by_its_commit() {
    let bed = Bed::new("checkout-module");
    let at = bed.folder("a");
    let sub = bed.folder("a/sub");
    let first = commit(&sub, &[("x", "1")]);
    commit(&at, &[("a", "x")]);
    assert!(word(&at, &["ls-files", "--stage", "sub"]).starts_with(&format!("160000 {first}")));
    let changed = || open(&at).changed().unwrap().into_iter().collect::<Vec<_>>();
    let theirs = || lines(&at, &["diff", "--name-only", "-z", "--ignore-submodules=dirty"]);
    assert!(changed().is_empty() && theirs().is_empty());
    // its files are its own business
    fs::write(sub.join("x"), "2").unwrap();
    assert!(changed().is_empty() && theirs().is_empty());
    assert_eq!((against(&at, &at, Others::Overlook), against(&at, &at, Others::Count)), (Compared::Same, other("sub")));
    commit(&sub, &[("x", "3")]);
    assert_eq!((changed(), theirs()), (vec!["sub".to_string()], vec!["sub".to_string()]));
    assert_eq!(against(&at, &at, Others::Overlook), other("sub"));
    // nobody has fetched it: an empty folder, or none
    let bare = copied(&bed, &at, "job");
    fs::remove_dir(bare.join("sub")).unwrap();
    for _ in 0..2 {
        assert_eq!((against(&at, &bare, Others::Overlook), against(&at, &bare, Others::Count)), (Compared::Same, Compared::Same));
        fs::create_dir_all(bare.join("sub")).unwrap();
    }
    fs::write(bare.join("sub/more"), "x").unwrap();
    assert_eq!((against(&at, &bare, Others::Overlook), against(&at, &bare, Others::Count)), (Compared::Same, other("sub")));
}

#[test]
fn a_folder_is_a_commit_when_each_file_is() {
    let bed = Bed::new("checkout-same");
    let at = bed.folder("a");
    commit(&at, &[("a", "one\n"), ("folder/b", "x"), ("folder/c", "x"), ("run.sh", "#!/bin/sh\n"), ("folder-x", "x"), ("Readme", "x")]);
    let changes: [(&str, &dyn Fn(&Path)); 6] = [
        ("a", &|to| fs::write(to.join("a"), "two\n").unwrap()),
        ("folder/b", &|to| fs::remove_file(to.join("folder/b")).unwrap()),
        ("folder/b", &|to| fs::rename(to.join("folder"), to.join("gone")).unwrap()),
        ("more", &|to| fs::write(to.join("more"), "x").unwrap()),
        ("folder/deep/more", &|to| {
            fs::create_dir_all(to.join("folder/deep")).unwrap();
            fs::write(to.join("folder/deep/more"), "x").unwrap();
        }),
        // a repository of somebody else in the folder: git does not see its files
        ("folder/.git/config", &|to| {
            fs::create_dir_all(to.join("folder/.git")).unwrap();
            fs::write(to.join("folder/.git/config"), "x").unwrap();
        }),
    ];
    for (number, (path, change)) in changes.into_iter().enumerate() {
        let to = copied(&bed, &at, &format!("job{number}"));
        assert_eq!(against(&at, &to, Others::Count), Compared::Same);
        // no file of the checkout, and an empty folder is none either
        fs::create_dir_all(to.join(".git/x")).unwrap();
        fs::create_dir_all(to.join("empty")).unwrap();
        assert_eq!(against(&at, &to, Others::Count), Compared::Same);
        change(&to);
        assert_eq!(against(&at, &to, Others::Count), other(path));
        let overlooks = ["more", "folder/deep/more", "folder/.git/config"].contains(&path);
        assert_eq!(against(&at, &to, Others::Overlook), if overlooks { Compared::Same } else { other(path) }, "{path}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_and_a_right_are_part_of_a_file() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let bed = Bed::new("checkout-link");
    let at = bed.folder("a");
    fs::create_dir_all(at.join("folder")).unwrap();
    symlink("folder/b", at.join("link")).unwrap();
    commit(&at, &[("folder/b", "x"), ("run.sh", "x")]);
    let start = |path: PathBuf, mode: u32| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    let changes: [(&str, &dyn Fn(&Path)); 6] = [
        ("run.sh", &|to| start(to.join("run.sh"), 0o755)),
        ("link", &|to| {
            fs::remove_file(to.join("link")).unwrap();
            symlink("folder/c", to.join("link")).unwrap();
        }),
        ("link", &|to| {
            fs::remove_file(to.join("link")).unwrap();
            fs::write(to.join("link"), "folder/b").unwrap();
        }),
        // the same text, and it lies elsewhere
        ("folder/b", &|to| {
            fs::rename(to.join("folder"), to.with_extension("away")).unwrap();
            symlink(to.with_extension("away"), to.join("folder")).unwrap();
        }),
        ("run.sh", &|to| {
            fs::rename(to.join("run.sh"), to.with_extension("file")).unwrap();
            symlink(to.with_extension("file"), to.join("run.sh")).unwrap();
        }),
        // a pipe keeps nobody waiting
        ("run.sh", &|to| {
            fs::remove_file(to.join("run.sh")).unwrap();
            assert!(std::process::Command::new("mkfifo").arg(to.join("run.sh")).status().unwrap().success());
        }),
    ];
    for (number, (path, change)) in changes.into_iter().enumerate() {
        let to = copied(&bed, &at, &format!("job{number}"));
        assert_eq!(against(&at, &to, Others::Count), Compared::Same, "{number}");
        change(&to);
        assert_eq!(against(&at, &to, Others::Overlook), other(path), "{number}");
    }
    // the repository says that its disk keeps no such right
    let to = copied(&bed, &at, "plain");
    start(to.join("run.sh"), 0o755);
    git(&at, &["config", "core.fileMode", "false"], b"");
    assert_eq!(against(&at, &to, Others::Count), Compared::Same);
}

#[test]
fn the_word_of_the_index_does_not_count() {
    let bed = Bed::new("checkout-index");
    let at = bed.folder("a");
    commit(&at, &[("a", "one"), ("b", "one")]);
    git(&at, &["update-index", "--assume-unchanged", "a"], b"");
    fs::write(at.join("a"), "two").unwrap();
    assert!(lines(&at, &["diff", "--name-only", "-z"]).is_empty(), "git believes it");
    assert_eq!(against(&at, &at, Others::Overlook), other("a"));
}

#[test]
fn lines_that_end_as_the_attributes_say_are_the_same() {
    let bed = Bed::new("checkout-lines");
    let at = bed.folder("a");
    commit(&at, &[(".gitattributes", "text eol=crlf\nauto text=auto\nraw -text\n"), ("text", "a\nb\n"), ("auto", "a\nb\n"), ("raw", "a\nb\n"), ("plain", "a\nb\n")]);
    let to = copied(&bed, &at, "job");
    assert_eq!(fs::read(to.join("text")).unwrap(), b"a\r\nb\r\n");
    fs::write(to.join("auto"), "a\r\nb\r\n").unwrap();
    assert_eq!(against(&at, &to, Others::Count), Compared::Same);
    for path in ["raw", "plain"] {
        fs::write(to.join(path), "a\r\nb\r\n").unwrap();
        assert_eq!(against(&at, &to, Others::Count), other(path));
        fs::write(to.join(path), "a\nb\n").unwrap();
    }
    fs::write(to.join("text"), "a\r\nc\r\n").unwrap();
    assert_eq!(against(&at, &to, Others::Count), other("text"));
}

/// Each of these settings names a program that git starts, and each program makes a file.
#[cfg(unix)]
#[test]
fn no_program_that_the_settings_name_is_started() {
    use std::os::unix::fs::PermissionsExt;
    let bed = Bed::new("checkout-programs");
    let at = bed.folder("a");
    let first = id(&commit(&at, &[("a", "one\n"), ("b", "one\n"), (".gitattributes", "* filter=evil diff=evil\n")]));
    let marker = bed.0.join("started");
    let program = bed.0.join("evil.sh");
    fs::write(&program, format!("#!/bin/sh\necho \"$0 $*\" >> '{}'\ncat\n", marker.display())).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let evil = program.display().to_string();
    let more = bed.0.join("more.config");
    fs::write(&more, format!("[core]\n\tfsmonitor = {evil}\n[filter \"evil\"]\n\tclean = {evil}\n\tsmudge = {evil}\n\tprocess = {evil}\n\trequired = true\n")).unwrap();
    let (hooks, own) = (bed.folder("hooks"), bed.folder("a/.git/hooks"));
    for name in ["post-checkout", "post-index-change", "reference-transaction", "pre-commit", "fsmonitor-watchman"] {
        fs::copy(&program, hooks.join(name)).unwrap();
        fs::copy(&program, own.join(name)).unwrap();
    }
    let mut settings = fs::read_to_string(at.join(".git/config")).unwrap();
    settings.push_str(&format!(
        "[core]\n\tfsmonitor = {evil}\n\tsshCommand = {evil}\n\tpager = {evil}\n\teditor = {evil}\n\taskPass = {evil}\n\thooksPath = {}\n\talternateRefsCommand = {evil}\n[diff]\n\texternal = {evil}\n[diff \"evil\"]\n\ttextconv = {evil}\n\tcommand = {evil}\n[filter \"evil\"]\n\tclean = {evil}\n\tsmudge = {evil}\n\tprocess = {evil}\n\trequired = true\n[credential]\n\thelper = !{evil}\n[gpg]\n\tprogram = {evil}\n[include]\n\tpath = {}\n",
        hooks.display(),
        more.display()
    ));
    fs::write(at.join(".git/config"), settings).unwrap();
    fs::write(at.join("a"), "two\n").unwrap();
    fs::write(at.join("new"), "x\n").unwrap();

    let repository = open(&at);
    let reader = repository.reader().unwrap();
    assert_eq!(repository.changed().unwrap().into_iter().collect::<Vec<_>>(), ["a"]);
    assert_eq!(repository.files(Which::Loose).unwrap(), ["new"]);
    assert_eq!(repository.compared(&at, first, Others::Overlook).unwrap(), other("a"));
    assert!(reader.added().unwrap().is_empty() && reader.head().is_ok() && reader.title(first).is_ok());
    assert!(!marker.exists(), "{}", fs::read_to_string(&marker).unwrap_or_default());
    // the bed is a real one: git itself starts them
    let _ = std::process::Command::new("git").arg("-C").arg(&at).args(["status", "--porcelain"]).output().unwrap();
    assert!(marker.exists(), "git started none of them, so this test shows nothing");
}
