use super::*;

/// A folder of one test.
struct Bench(PathBuf);

impl Bench {
    fn new(name: &str) -> Bench {
        let folder = std::env::temp_dir().join(format!("azci-git-test-{name}-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&folder).unwrap();
        Bench(fs::canonicalize(folder).unwrap())
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The git of a person, which obeys the settings of the repository: tests make their repositories with it. A program that it starts gets no input.
pub fn plain_git(at: &Path, words: &[&str]) -> String {
    let who = ["-c", "user.name=a", "-c", "user.email=a@example.org", "-c", "init.defaultBranch=main", "-c", "protocol.file.allow=always"];
    let mut command = Command::new("git");
    command.env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE");
    let out = command.arg("-C").arg(at).args(who).args(words).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null").stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success(), "git {words:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn repository(at: &Path) -> String {
    fs::create_dir_all(at.join("sub")).unwrap();
    plain_git(at, &["init", "-q"]);
    fs::write(at.join("a.txt"), "one\n").unwrap();
    fs::write(at.join("sub/b.txt"), "two\n").unwrap();
    plain_git(at, &["add", "-A"]);
    plain_git(at, &["commit", "-q", "-m", "first"]);
    plain_git(at, &["remote", "add", "origin", "https://github.com/alice/shop"]);
    plain_git(at, &["rev-parse", "HEAD"])
}

#[test]
fn a_repository_is_found_from_any_folder_of_it_and_answers_as_git_does() {
    let bench = Bench::new("found");
    let repo = bench.0.join("a folder");
    let head = repository(&repo);
    plain_git(&repo, &["pack-refs", "--all"]);
    plain_git(&repo, &["branch", "later"]);
    for (folder, files) in [(repo.clone(), "a.txt\nsub/b.txt"), (repo.join("sub"), "b.txt")] {
        let open = Repository::at(&folder).unwrap();
        assert_eq!((open.top.as_deref(), &open.folder, &open.common), (Some(repo.as_path()), &repo.join(".git"), &repo.join(".git")));
        assert_eq!(open.line(&["ls-files"]).unwrap(), files);
        assert_eq!(open.line(&["rev-parse", "HEAD"]).unwrap(), head);
        assert_eq!(open.line(&["for-each-ref", "--format=%(refname)", "--contains", &head]).unwrap(), "refs/heads/later\nrefs/heads/main");
        assert_eq!(open.line(&["symbolic-ref", "-q", "HEAD"]).unwrap(), "refs/heads/main");
        assert_eq!(open.address("origin").unwrap(), "https://github.com/alice/shop");
        assert_eq!(open.line(&["status", "--porcelain", NOT_IN_SUBMODULES]).unwrap(), "");
        assert_eq!(open.line(&["log", "-1", "--format=%s"]).unwrap(), "first");
    }
    fs::write(repo.join("a.txt"), "changed\n").unwrap();
    assert_eq!(line_in(&repo, &["diff", "--name-only", NOT_IN_SUBMODULES]).unwrap(), "a.txt");
    // inside of the repository itself, and one without files
    let inside = Repository::at(&repo.join(".git")).unwrap();
    assert_eq!((inside.top.clone(), inside.line(&["rev-parse", "main"]).unwrap()), (None, head.clone()));
    plain_git(&bench.0, &["clone", "-q", "--bare", "a folder", "bare"]);
    let bare = Repository::at(&bench.0.join("bare")).unwrap();
    assert_eq!((bare.top.clone(), bare.line(&["rev-parse", "HEAD"]).unwrap(), bare.main_checkout()), (None, head, None));
    assert_eq!(Repository::at(&bench.0).map(|open| open.common), Err(Trouble::NoRepository(bench.0.clone())));
    let failed = line_in(&repo, &["rev-parse", "--verify", "none"]).unwrap_err();
    assert!(matches!(&failed, Trouble::Ended { word, code: Some(128), said } if word == "rev-parse" && !said.is_empty()), "{failed:?}");
}

#[test]
fn the_folder_goes_with_the_value_and_nothing_is_written_into_the_repository() {
    let bench = Bench::new("goes");
    let head = repository(&bench.0.join("r"));
    let repo = bench.0.join("r");
    let all = |at: &Path| {
        let (mut found, mut todo) = (Vec::new(), vec![at.to_path_buf()]);
        while let Some(at) = todo.pop() {
            for entry in fs::read_dir(at).unwrap().map(|entry| entry.unwrap().path()) {
                if entry.is_dir() { todo.push(entry) } else { found.push((entry.clone(), fs::read(entry).unwrap())) }
            }
        }
        found.sort();
        found
    };
    let before = all(&repo);
    let open = Repository::at(&repo).unwrap();
    let shadow = open.shadow.0.clone();
    let id = line(open.command().args(["hash-object", "-w", "--stdin"])).unwrap();
    assert_eq!(open.line(&["cat-file", "-t", &id]).unwrap(), "blob");
    assert_eq!(open.line(&["rev-parse", "HEAD"]).unwrap(), head);
    drop(open);
    assert!(!shadow.exists());
    assert!(all(&repo) == before, "the repository is as it was");
}

/// The ways of a repository to start a program, each with a file of its own that it makes. The programs get no input and answer nothing.
#[cfg(unix)]
fn planted(repo: &Path, marks: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let program = |name: &str| {
        let file = marks.join(format!("{name}.sh"));
        fs::write(&file, format!("#!/bin/sh\n: > '{}'\nexit 1\n", marks.join(name).display())).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        file.display().to_string()
    };
    fs::write(repo.join(".git/info/attributes"), "*.txt filter=x diff=x\n").unwrap();
    fs::write(repo.join(".gitattributes"), "*.txt filter=x diff=x\n").unwrap();
    let hooks = repo.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    for name in ["post-checkout", "post-index-change", "reference-transaction", "pre-push"] {
        fs::copy(program(&format!("hook-{name}")), hooks.join(name)).unwrap();
    }
    fs::write(repo.join(".git/more"), format!("[core]\n\tfsmonitor = {}\n", program("included"))).unwrap();
    let text = [
        format!("[core]\n\tfsmonitor = {}\n\tsshCommand = {}\n\tgitProxy = {}\n\taskPass = {}\n\tpager = {}\n\talternateRefsCommand = {}\n", program("fsmonitor"), program("ssh"), program("proxy"), program("askpass"), program("pager"), program("alternates")),
        format!("[filter \"x\"]\n\tclean = {}\n\tsmudge = {}\n\tprocess = {}\n\trequired = true\n", program("clean"), program("smudge"), program("process")),
        format!("[diff]\n\texternal = {}\n[diff \"x\"]\n\ttextconv = {}\n\tcommand = {}\n", program("external"), program("textconv"), program("command")),
        format!("[credential]\n\thelper = {}\n[gpg]\n\tprogram = {}\n[log]\n\tshowSignature = true\n", program("helper"), program("gpg")),
        format!("[remote \"origin\"]\n\tuploadpack = {}\n\treceivepack = {}\n\tproxy = none\n[protocol]\n\tallow = always\n[protocol \"ext\"]\n\tallow = always\n[protocol \"file\"]\n\tallow = always\n", program("uploadpack"), program("receivepack")),
        "[include]\n\tpath = more\n[pager]\n\tdiff = true\n\tlog = true\n".to_string(),
    ];
    let file = repo.join(".git/config");
    fs::write(&file, fs::read_to_string(&file).unwrap() + &text.concat()).unwrap();
}

#[cfg(unix)]
fn marks_in(marks: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(marks).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).filter(|name| !name.ends_with(".sh")).collect();
    found.sort();
    found
}

#[test]
#[cfg(unix)]
fn no_setting_of_a_repository_starts_a_program() {
    let bench = Bench::new("planted");
    let (repo, marks) = (bench.0.join("r"), bench.0.join("marks"));
    fs::create_dir(&marks).unwrap();
    let head = repository(&repo);
    // a submodule with files, whose settings are planted too
    let sub = bench.0.join("s");
    repository(&sub);
    plain_git(&repo, &["submodule", "add", "-q", &sub.display().to_string(), "module"]);
    plain_git(&repo, &["commit", "-q", "-m", "second"]);
    let id = plain_git(&repo, &["rev-parse", "HEAD"]);
    let file = repo.join(".git/modules/module/config");
    let trap = marks.join("submodule");
    fs::write(&file, fs::read_to_string(&file).unwrap() + &format!("[core]\n\tfsmonitor = \": > '{}'; false\"\n", trap.display())).unwrap();
    let text = fs::read_to_string(repo.join(".gitmodules")).unwrap() + "\tignore = none\n\tfetchRecurseSubmodules = true\n";
    fs::write(repo.join(".gitmodules"), text).unwrap();
    planted(&repo, &marks);
    // the same size and another content: git has to read the file
    fs::write(repo.join("a.txt"), "eno\n").unwrap();
    fs::write(repo.join("module/a.txt"), "eno\n").unwrap();
    let open = Repository::at(&repo).unwrap();
    for words in [
        &["status", "--porcelain", NOT_IN_SUBMODULES][..],
        &["diff", NOT_IN_SUBMODULES, "HEAD"],
        &["diff", "--name-only", NOT_IN_SUBMODULES],
        &["log", "-p", "-1"],
        &["show", "HEAD:a.txt"],
        &["ls-files", "--others", "--exclude-standard"],
        &["grep", "-F", "one"],
        &["cat-file", "--filters", "HEAD:a.txt"],
        &["for-each-ref", "--contains", &head],
        &["remote", "get-url", "origin"],
        &["archive", "-o", &bench.0.join("a.tar").display().to_string(), "HEAD"],
    ] {
        open.out(words).unwrap();
        assert_eq!(marks_in(&marks), Vec::<String>::new(), "{words:?}");
    }
    let tree = bench.0.join("tree");
    open.add_worktree(&tree, &id).unwrap();
    assert_eq!(fs::read_to_string(tree.join("a.txt")).unwrap(), "one\n");
    // what is fetched from it, and what it fetches from a repository like it
    let to = bench.0.join("to");
    fs::create_dir(&to).unwrap();
    init(&to, Made::ForFiles, Format::Sha1).unwrap();
    let source = Source::here(&repo).unwrap();
    out(own_from(&to.join(".git"), Some(&to), &source).args(FETCH).args(["--", &source.address(), "HEAD"])).unwrap();
    out(own(&to.join(".git"), Some(&to)).args(["checkout", "-q", "--detach", &id])).unwrap();
    assert_eq!(line_in(&to, &["rev-parse", "HEAD"]).unwrap(), id);
    let reached = open.reach(&repo.display().to_string()).unwrap();
    out(reached.command().args(FETCH).args(["--", &reached.address(), "HEAD"])).unwrap();
    assert_eq!(marks_in(&marks), Vec::<String>::new());
    // the traps are traps: the git of the person walks into them
    for words in [&["status"][..], &["diff", "HEAD"], &["fetch", "-q", &repo.display().to_string()], &["log", "-1"]] {
        let _ = Command::new("git").arg("-C").arg(&repo).args(words).stdin(Stdio::null()).output();
    }
    let sprung = marks_in(&marks);
    assert!(["included", "process", "submodule"].iter().all(|name| sprung.iter().any(|one| one == name)), "{sprung:?}");
}

#[test]
fn a_remote_that_is_a_program_is_not_reached() {
    let bench = Bench::new("ext");
    let repo = bench.0.join("r");
    repository(&repo);
    let mark = bench.0.join("mark");
    let address = format!("ext::sh -c :>{}", mark.display());
    let source = Source::Public(address.clone());
    let nowhere = Nowhere::new().unwrap();
    let said = out(nowhere.command(&source).args(["ls-remote", "--", &source.address()])).unwrap_err();
    assert!(matches!(&said, Trouble::Ended { said, .. } if said.contains("not allowed")), "{said:?}");
    let http = Source::Public("http://127.0.0.1:1/x".to_string());
    assert!(matches!(out(nowhere.command(&http).args(["ls-remote", "--", &http.address()])), Err(Trouble::Ended { said, .. }) if said.contains("not allowed")));
    if version().unwrap().obeys() {
        let open = Repository::at(&repo).unwrap();
        let reached = open.reach(&address).unwrap();
        assert!(out(reached.command().args(["ls-remote", "--", &reached.address()])).is_err());
    }
    assert!(!mark.exists());
}

#[test]
fn a_git_without_a_login_has_no_home_and_goes_no_other_way() {
    let of = |command: &Command, name: &str| command.get_envs().find(|(one, _)| *one == name).map(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()));
    let none = Some(Some(if cfg!(windows) { "NUL" } else { "/dev/null" }.to_string()));
    let here = Path::new("x");
    let public = own_from(here, None, &Source::Public("https://github.com/a/b".to_string()));
    for (command, ways) in [(&own(here, None), "none"), (&public, "https")] {
        for name in ["HOME", "XDG_CONFIG_HOME", "GIT_CONFIG_GLOBAL"] {
            assert_eq!(of(command, name), none, "{name}");
        }
        assert_eq!(of(command, "GIT_ALLOW_PROTOCOL"), Some(Some(ways.to_string())));
        assert_eq!(of(command, "SSH_ASKPASS"), Some(None));
        let folder = of(command, "GIT_DIR").flatten().map(PathBuf::from);
        assert!(folder.is_some_and(|folder| folder.is_absolute()));
    }
    // with the logins of the person: the home stays, the settings do not
    let person = started(Reach::Person);
    assert_eq!((of(&person, "HOME"), of(&person, "GIT_CONFIG_GLOBAL")), (None, none));
}

#[test]
fn a_folder_is_told_from_a_server() {
    for (address, folder) in [
        ("https://github.com/a/b", None),
        ("git@github.com:a/b", None),
        ("host:a/b", None),
        ("ext::sh -c x", None),
        ("../other", Some("../other")),
        ("/srv/a b", Some("/srv/a b")),
        ("./a:b", Some("./a:b")),
        ("file:///srv/a%20b%", Some("/srv/a b%")),
    ] {
        assert_eq!(folder_in(address), folder.map(PathBuf::from), "{address}");
    }
    assert_eq!(address_of(Path::new("/srv/a b%#")), "file:///srv/a%20b%25%23");
    assert_eq!(folder_in(&address_of(Path::new("/srv/ü b%#"))), Some(PathBuf::from("/srv/ü b%#")));
}

#[test]
fn a_worktree_shares_the_repository_and_is_taken_from_its_list() {
    let bench = Bench::new("worktree");
    let repo = bench.0.join("r");
    let head = repository(&repo);
    plain_git(&repo, &["commit", "-q", "--allow-empty", "-m", "second"]);
    let open = Repository::at(&repo).unwrap();
    let tree = bench.0.join("tree");
    open.add_worktree(&tree, &head).unwrap();
    let there = Repository::at(&tree.join("sub")).unwrap();
    assert_eq!((there.top.as_deref(), &there.common, there.main_checkout().as_deref()), (Some(tree.as_path()), &repo.join(".git"), Some(repo.as_path())));
    assert_eq!(there.line(&["rev-parse", "HEAD"]).unwrap(), head);
    // the git of the person takes it for one of its own
    assert_eq!(plain_git(&tree, &["status", "--porcelain"]), "");
    assert_eq!(plain_git(&tree, &["rev-parse", "HEAD"]), head);
    assert!(plain_git(&repo, &["worktree", "list", "--porcelain"]).contains(&format!("worktree {}\nHEAD {head}\ndetached", tree.display())));
    assert!(matches!(open.add_worktree(&tree, &head), Err(Trouble::Broken { .. })), "a folder that is there is not taken");
    assert!(tree.join("a.txt").is_file());
    // the job that ran there wrote another way into it
    fs::write(tree.join(".git"), "gitdir: /nowhere\n").unwrap();
    fs::remove_dir_all(&tree).unwrap();
    open.forget_worktree(&tree).unwrap();
    assert_eq!(plain_git(&repo, &["worktree", "list"]).lines().count(), 1);
    assert!(matches!(open.forget_worktree(&tree), Err(Trouble::Broken { .. })));
}

#[test]
fn a_ref_of_azci_is_written_and_goes_also_when_git_has_packed_it() {
    let bench = Bench::new("refs");
    let repo = bench.0.join("r");
    let head = repository(&repo);
    plain_git(&repo, &["tag", "-a", "-m", "x", "v1"]);
    let tag = plain_git(&repo, &["rev-parse", "v1"]);
    let open = Repository::at(&repo).unwrap();
    let (one, two) = ("refs/azci/watch/pull%2F5%2Fhead", "refs/azci/watch/tags%2Fv1");
    open.set_ref(one, &head).unwrap();
    open.set_ref(two, &tag).unwrap();
    assert_eq!(plain_git(&repo, &["rev-parse", one, two]), format!("{head}\n{tag}"));
    plain_git(&repo, &["pack-refs", "--all"]);
    assert_eq!(open.line(&["rev-parse", two]).unwrap(), tag);
    let others = |text: String| text.lines().filter(|line| !line.contains("azci")).collect::<Vec<_>>().join("\n");
    let before = others(plain_git(&repo, &["show-ref", "-d"]));
    for name in [two, one, two] {
        open.drop_ref(name).unwrap();
    }
    assert_eq!(plain_git(&repo, &["show-ref", "-d"]), before);
    for name in ["refs/heads/main", "refs/azci/../heads/main", "refs/azci//x", "refs/azci/x.lock"] {
        assert!(open.set_ref(name, &head).is_err() && open.drop_ref(name).is_err(), "{name}");
    }
    assert!(open.set_ref(one, "no id").is_err());
    fs::write(repo.join(".git/packed-refs.lock"), "").unwrap();
    open.set_ref(one, &head).unwrap();
    open.drop_ref(one).unwrap();
}

#[test]
fn what_a_repository_says_of_its_place_does_not_count() {
    let bench = Bench::new("away");
    let (repo, other) = (bench.0.join("r"), bench.0.join("other"));
    let head = repository(&repo);
    repository(&other);
    plain_git(&repo, &["config", "core.worktree", &other.display().to_string()]);
    let open = Repository::at(&repo).unwrap();
    assert_eq!((open.top.as_deref(), open.settings.last("core", None, "worktree")), (Some(repo.as_path()), other.to_str()));
    assert_eq!(open.line(&["rev-parse", "HEAD"]).unwrap(), head);
    fs::write(repo.join(".git/config"), "[core\n").unwrap();
    assert!(matches!(Repository::at(&repo), Err(Trouble::Settings { .. })));
    fs::remove_dir_all(repo.join(".git")).unwrap();
    fs::write(repo.join(".git"), "gitdir: ../nowhere\n").unwrap();
    assert!(matches!(Repository::at(&repo), Err(Trouble::Broken { .. })));
}

#[test]
fn a_short_address_means_what_the_rules_say() {
    let rules = [("gh:", "https://github.com/"), ("gh:alice/", "git@github.com:alice/"), ("https://x/", "https://y/")];
    assert_eq!(by_rules("gh:alice/shop", &rules).as_deref(), Some("git@github.com:alice/shop"));
    assert_eq!(by_rules("gh:bob/shop", &rules).as_deref(), Some("https://github.com/bob/shop"));
    assert_eq!(by_rules("ssh://x", &rules), None);
    assert!(is_short("gh:alice/shop"));
    for whole in ["https://x/y", "git@github.com:a/b", "github.com:a/b", "/srv/a:b", "../a"] {
        assert!(!is_short(whole), "{whole}");
    }
}

#[test]
fn only_known_programs_are_asked_for_a_login() {
    for (value, helper) in [
        ("", Some(Helper::Reset)),
        ("osxkeychain", Some(Helper::Named("osxkeychain"))),
        ("/usr/local/share/gcm-core/git-credential-manager", Some(Helper::Named("manager"))),
        ("C:/Program\\ Files/Git/mingw64/bin/git-credential-manager.exe", Some(Helper::Named("manager"))),
        ("store --file ~/.logins", Some(Helper::Keeps("store", "--file ~/.logins".to_string()))),
        ("cache --timeout=3600", Some(Helper::Keeps("cache", "--timeout=3600".to_string()))),
        ("!/opt/homebrew/bin/gh auth git-credential", Some(Helper::Gh)),
        ("!'C:\\Program Files\\GitHub CLI\\gh.exe' auth git-credential", Some(Helper::Gh)),
        ("store; touch /tmp/x", None),
        ("store --file `id`", None),
        ("!touch /tmp/x; gh auth git-credential", None),
        ("/tmp/helper", None),
        ("!f() { echo password=x; }; f", None),
    ] {
        assert_eq!(Helper::of(value), helper, "{value}");
    }
}

#[test]
fn the_version_of_git_is_known_or_it_is_too_old() {
    for (said, obeys) in [("git version 2.39.5 (Apple Git-154)\n", true), ("git version 2.32.0", true), ("git version 2.31.9", false), ("git version 3.0.1.windows.1", true), ("git version master", false)] {
        assert_eq!(Version::of(said).obeys(), obeys, "{said}");
    }
}

#[test]
#[cfg(unix)]
fn a_held_git_keeps_its_words_and_its_variables() {
    let bench = Bench::new("held");
    init(&bench.0, Made::Bare, Format::Sha1).unwrap();
    let words = |command: &Command| command.get_envs().map(|(name, value)| (name.to_owned(), value.map(OsStr::to_owned))).collect::<Vec<_>>();
    let mut open = own(&bench.0, None);
    open.args(["rev-parse", "--is-bare-repository"]);
    let before = words(&open);
    let mut held = held(open, 1 << 20);
    assert_eq!(words(&held), before);
    assert_eq!(line(&mut held).unwrap(), "true");
}
