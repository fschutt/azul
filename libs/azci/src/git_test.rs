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
    assert_eq!(folder_in(&address_of(Path::new("/srv/\u{fc} b%#"))), Some(PathBuf::from("/srv/\u{fc} b%#")));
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
    let file = |path: &str| Place::File(path.to_string());
    let of_windows = |helper: Helper| cfg!(windows).then_some(helper);
    for (value, helper) in [
        ("", Some(Helper::Reset)),
        ("osxkeychain", Some(Helper::Known("osxkeychain", Place::Named))),
        ("/usr/local/share/gcm-core/git-credential-manager", (!cfg!(windows)).then(|| Helper::Known("manager", file("/usr/local/share/gcm-core/git-credential-manager")))),
        ("C:/Program\\ Files/Git/mingw64/bin/git-credential-manager.exe", of_windows(Helper::Known("manager", file("C:/Program Files/Git/mingw64/bin/git-credential-manager.exe")))),
        ("/mnt/c/Program\\ Files/Git/bin/git-credential-manager.exe", (!cfg!(windows)).then(|| Helper::Known("manager", file("/mnt/c/Program Files/Git/bin/git-credential-manager.exe")))),
        ("C:/Git/mingw64/bin/git-credential-manager.exe", of_windows(Helper::Known("manager", file("C:/Git/mingw64/bin/git-credential-manager.exe")))),
        ("store --file ~/.logins", Some(Helper::Keeps("store", "--file ~/.logins".to_string()))),
        ("cache --timeout=3600", Some(Helper::Keeps("cache", "--timeout=3600".to_string()))),
        ("!gh auth git-credential", Some(Helper::Gh(Place::Named))),
        ("!/opt/homebrew/bin/gh auth git-credential", (!cfg!(windows)).then(|| Helper::Gh(file("/opt/homebrew/bin/gh")))),
        ("!'C:\\Program Files\\GitHub CLI\\gh.exe' auth git-credential", of_windows(Helper::Gh(file("C:\\Program Files\\GitHub CLI\\gh.exe")))),
        // a way that begins in the folder of the repository
        ("./osxkeychain", None),
        ("!bin/gh auth git-credential", None),
        ("!\"$(id)/gh\" auth git-credential", None),
        ("store; touch /tmp/x", None),
        ("store --file `id`", None),
        ("!touch /tmp/x; gh auth git-credential", None),
        ("/tmp/helper", None),
        ("!f() { echo password=x; }; f", None),
    ] {
        assert_eq!(Helper::of(value), helper, "{value}");
    }
    let gh = Helper::Gh(file("/opt/homebrew/bin/gh"));
    assert_eq!(gh.written(), "!'/opt/homebrew/bin/gh' auth git-credential");
    assert_eq!((gh.is_in(&[Path::new("/opt/homebrew")]), gh.is_in(&[Path::new("/opt/home")])), (true, false));
    assert_eq!(Helper::Known("manager", file("/a b/git-credential-manager")).written(), "!'/a b/git-credential-manager'");
}

/// The note is printed, and the watcher writes it into its log.
#[test]
fn what_was_left_out_is_named_without_a_login() {
    for (line, word) in [("!f() { echo password=t0ken; }; f", "!f()"), ("!T=t0ken /bin/x", "!T"), ("/opt/x --with t0ken", "/opt/x"), ("", "")] {
        assert_eq!(LeftOut::helper(line), LeftOut::Helper(word.to_string()));
    }
    for (part, name) in [(Some("https://a:t0ken@h.example/x@y"), "http.https://h.example/x@y.extraheader"), (Some("a:t0ken@h.example"), "http.h.example.extraheader"), (None, "http.extraheader")] {
        let mut settings = Settings::default();
        settings.put("http", part, "extraheader", "t0ken");
        assert_eq!(LeftOut::in_repository(&settings.0[0]), LeftOut::InRepository(name.to_string()));
    }
}

/// The settings that count for some repositories only: by the way to the repository and by the address of a remote.
#[test]
fn the_settings_of_the_person_for_this_repository_count_and_those_for_another_one_do_not() {
    let bench = Bench::new("include-if");
    let (work, other, home) = (bench.0.join("work/shop"), bench.0.join("other/shop"), bench.0.join("home"));
    for folder in [&work, &other, &home] {
        fs::create_dir_all(folder).unwrap();
    }
    let all = format!(
        "[user]\n\tname = a\n[includeIf \"gitdir:{0}/work/\"]\n\tpath = work.inc\n[includeIf \"gitdir:{0}/elsewhere/\"]\n\tpath = elsewhere.inc\n[includeIf \"hasconfig:remote.*.url:https://git.example/**\"]\n\tpath = host.inc\n",
        bench.0.display().to_string().replace('\\', "/")
    );
    fs::write(home.join(".gitconfig"), all).unwrap();
    for name in ["work", "elsewhere"] {
        fs::write(home.join(format!("{name}.inc")), format!("[credential]\n\tusername = {name}\n")).unwrap();
    }
    fs::write(home.join("host.inc"), "[user]\n\temail = a@git.example\n").unwrap();
    let said = |repo: &Path| {
        repository(repo);
        if repo == work {
            plain_git(repo, &["remote", "add", "second", "https://git.example/shop"]);
        }
        // a program in the settings of the repository is no setting of the person, and git does not see it here
        plain_git(repo, &["config", "credential.helper", "!false"]);
        let open = Repository::at(repo).unwrap();
        let (_shadow, mut command) = question_of_the_person(&open.folder, &open.settings).unwrap();
        for name in ["GIT_CONFIG_GLOBAL", "XDG_CONFIG_HOME"] {
            command.env_remove(name);
        }
        Settings::listed(&String::from_utf8_lossy(&out(command.env("HOME", &home).env("USERPROFILE", &home).env("GIT_CONFIG_NOSYSTEM", "1")).unwrap()))
    };
    let (of_work, of_other) = (said(&work), said(&other));
    assert_eq!((of_work.last("user", None, "name"), of_work.last("credential", None, "username"), of_work.last("credential", None, "helper")), (Some("a"), Some("work"), None));
    assert_eq!((of_other.last("user", None, "name"), of_other.last("credential", None, "username")), (Some("a"), None));
    // git hears no name of a remote: it would print a long one before each address
    assert_eq!(of_work.parts("remote"), ["any"]);
    // the address of the second remote counts too; git knows this condition since 2.36
    let knows = version().unwrap().number >= Some((2, 36));
    assert_eq!((of_work.last("user", None, "email"), of_other.last("user", None, "email")), (knows.then_some("a@git.example"), None));
}

#[test]
fn a_repository_with_too_many_addresses_is_refused() {
    let bench = Bench::new("addresses");
    let repo = bench.0.join("repo");
    repository(&repo);
    let opened = |count: usize| {
        fs::write(repo.join(".git/config"), format!("[remote \"a\"]\n{}", "url=a\n".repeat(count))).unwrap();
        Repository::at(&repo).map(|_| ())
    };
    assert_eq!(opened(MOST_ADDRESSES), Ok(()));
    assert!(matches!(opened(MOST_ADDRESSES + 1), Err(Trouble::Broken { .. })));
}

/// Of two values for one remote the later one counts, and each remote is asked.
#[test]
fn a_clone_without_its_folders_is_known_by_any_of_its_remotes() {
    let bench = Bench::new("filter");
    let repo = bench.0.join("repo");
    repository(&repo);
    let lacks = |of_b: &str| {
        fs::write(repo.join(".git/config"), format!("[remote \"a\"]\npartialclonefilter = blob:none\npromisor = no\n[remote \"b\"]\n{of_b}")).unwrap();
        let open = Repository::at(&repo).unwrap();
        (open.lacks_folders(), open.is_partial())
    };
    assert_eq!(lacks("partialclonefilter = tree:0\npromisor\n"), (true, true));
    assert_eq!(lacks("partialclonefilter = tree:0\npartialclonefilter = blob:none\npromisor\npromisor = false\n"), (false, false));
    assert_eq!(lacks(""), (false, false));
}

/// git writes the times of files into the index when it only looks at them.
#[test]
fn a_look_at_the_files_does_not_change_the_index_of_the_person() {
    let bench = Bench::new("index");
    let repo = bench.0.join("repo");
    let head = repository(&repo);
    for split in ["false", "true"] {
        plain_git(&repo, &["config", "core.splitIndex", split]);
        plain_git(&repo, &["config", "splitIndex.maxPercentChange", "0"]);
        fs::write(repo.join("c.txt"), split).unwrap();
        plain_git(&repo, &["add", "c.txt"]);
        // the same text at another time: each git has to read the file
        std::thread::sleep(Duration::from_millis(1100));
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        let state = |repo: &Path| (fs::read(repo.join(".git/index")).unwrap(), fs::metadata(repo.join(".git/index")).unwrap().modified().unwrap(), fs::read_dir(repo.join(".git")).unwrap().count());
        let before = state(&repo);
        for words in [&["diff", "--name-only", NOT_IN_SUBMODULES][..], &["status", "--porcelain", "-uno", NOT_IN_SUBMODULES], &["diff", "--name-only", "HEAD", NOT_IN_SUBMODULES]] {
            let open = Repository::at(&repo).unwrap();
            let mut twice = [open.line(words).unwrap(), open.line(words).unwrap()];
            twice.sort();
            assert_eq!(twice[0], twice[1], "{words:?}");
        }
        assert!(state(&repo) == before, "split {split}: the index was written");
        assert_eq!(plain_git(&repo, &["status", "--porcelain"]), "A  c.txt", "split {split}");
    }
    // a worktree gets an index of its own, where every git finds it
    let tree = bench.0.join("tree");
    let open = Repository::at(&repo).unwrap();
    open.add_worktree(&tree, &head).unwrap();
    assert_eq!(plain_git(&tree, &["status", "--porcelain"]), "");
    open.forget_worktree(&tree).unwrap();
}

/// The time of the index says which files git has to read again: a copy with a later time would call a changed file unchanged.
#[test]
fn a_copy_of_an_index_has_the_time_of_the_index() {
    let bench = Bench::new("index-time");
    let (from, to) = (bench.0.join("index"), bench.0.join("copy"));
    fs::write(&from, "x").unwrap();
    let then = std::time::SystemTime::now() - Duration::from_secs(100);
    fs::File::options().write(true).open(&from).unwrap().set_modified(then).unwrap();
    lent(&from, &to).unwrap();
    assert_eq!(fs::metadata(&to).unwrap().modified().unwrap(), fs::metadata(&from).unwrap().modified().unwrap());
    // the way of the copy, which a link has taken the place of above
    copy_index(&from, &bench.0.join("true copy")).unwrap();
    assert_eq!(fs::metadata(bench.0.join("true copy")).unwrap().modified().unwrap(), fs::metadata(&from).unwrap().modified().unwrap());
    lent(&bench.0.join("none"), &bench.0.join("copy of none")).unwrap();
    assert!(!bench.0.join("copy of none").exists());
    assert!(matches!(lent(&bench.0, &bench.0.join("folder")), Err(Trouble::Broken { .. })));
}

#[test]
fn a_repository_of_a_kind_that_is_not_known_is_refused() {
    let bench = Bench::new("newer");
    let repo = bench.0.join("repo");
    repository(&repo);
    for (settings, known) in [
        ("[core]\n\trepositoryformatversion = 0\n", true),
        ("[core]\n\trepositoryformatversion = 1\n[extensions]\n\tnoop = true\n\tpartialClone = origin\n", true),
        ("[core]\n\trepositoryformatversion = 1\n[extensions]\n\tsomethingNew = true\n", false),
        ("[core]\n\trepositoryformatversion = 2\n", false),
    ] {
        fs::write(repo.join(".git/config"), settings).unwrap();
        let opened = Repository::at(&repo);
        assert!(if known { opened.is_ok() } else { matches!(opened, Err(Trouble::Newer { .. })) }, "{settings}");
    }
}

/// `HEAD` as a link is read for old repositories. One that leads out of the repository would let azci read a file of the person.
#[cfg(unix)]
#[test]
fn a_head_that_leads_elsewhere_makes_no_repository() {
    let bench = Bench::new("head-link");
    let repo = bench.0.join("repo");
    let head = repository(&repo);
    let link = |to: &str| {
        fs::remove_file(repo.join(".git/HEAD")).unwrap();
        std::os::unix::fs::symlink(to, repo.join(".git/HEAD")).unwrap();
        Repository::at(&repo)
    };
    assert_eq!(link("refs/heads/main").unwrap().line(&["rev-parse", "HEAD"]).unwrap(), head);
    fs::write(bench.0.join("secret"), "ref: refs/heads/main\n").unwrap();
    for to in ["../../secret", &bench.0.join("secret").display().to_string()] {
        assert!(matches!(link(to), Err(Trouble::NoRepository(_))), "{to}");
    }
}

#[test]
fn the_names_of_what_was_fetched_or_checked_out_before_are_known() {
    let bench = Bench::new("names");
    let repo = bench.0.join("repo");
    let first = repository(&repo);
    fs::write(repo.join("a.txt"), "two\n").unwrap();
    plain_git(&repo, &["commit", "-q", "-am", "second"]);
    let second = plain_git(&repo, &["rev-parse", "HEAD"]);
    plain_git(&repo, &["checkout", "-q", "-b", "other"]);
    fs::write(repo.join("a.txt"), "three\n").unwrap();
    plain_git(&repo, &["stash", "-q"]);
    let stash = plain_git(&repo, &["rev-parse", "refs/stash"]);
    let fetched = format!("{first}\t\t'refs/pull/5/head' of https://github.com/alice/shop\n{second}\tnot-for-merge\tbranch 'x' of y\n");
    fs::write(repo.join(".git/FETCH_HEAD"), &fetched).unwrap();
    fs::write(repo.join(".git/ORIG_HEAD"), format!("{first}\n")).unwrap();
    for (name, id) in [("FETCH_HEAD", &first), ("ORIG_HEAD", &first), ("main@{1}", &first), ("@{-1}", &second), ("stash@{0}", &stash), ("HEAD", &second)] {
        assert_eq!(&Repository::at(&repo).unwrap().commit_of(name).unwrap(), id, "{name}");
    }
    // where HEAD was before is another commit than where its branch was before
    plain_git(&repo, &["checkout", "-q", "-B", "third", &first]);
    fs::write(repo.join("a.txt"), "four\n").unwrap();
    plain_git(&repo, &["commit", "-q", "-am", "third"]);
    plain_git(&repo, &["checkout", "-q", "main"]);
    let was = plain_git(&repo, &["rev-parse", "third"]);
    assert_eq!([plain_git(&repo, &["rev-parse", "HEAD@{1}"]), Repository::at(&repo).unwrap().commit_of("HEAD@{1}").unwrap()], [was.clone(), was]);
    plain_git(&repo, &["checkout", "-q", "--detach", &first]);
    assert_eq!(Repository::at(&repo).unwrap().commit_of("HEAD@{1}").unwrap(), second);
    plain_git(&repo, &["checkout", "-q", "main"]);
    fs::write(repo.join(".git/FETCH_HEAD"), &fetched).unwrap();
    fs::write(repo.join(".git/ORIG_HEAD"), format!("{first}\n")).unwrap();
    let open = Repository::at(&repo).unwrap();
    assert_eq!((open.commit_of("FETCH_HEAD").unwrap(), open.commit_of("ORIG_HEAD").unwrap()), (first.clone(), first));
    assert!(open.commit_of("--all").is_err() && open.commit_of("nothing").is_err());
    assert_eq!(fs::read_to_string(repo.join(".git/FETCH_HEAD")).unwrap(), fetched);
}

/// A `.git` that has no files of its own, only worktrees beside it.
#[test]
fn a_repository_without_files_that_is_called_git_has_none() {
    let bench = Bench::new("bare-git");
    let (from, repo) = (bench.0.join("from"), bench.0.join("repo"));
    let head = repository(&from);
    fs::create_dir(&repo).unwrap();
    plain_git(&repo, &["clone", "-q", "--bare", &from.display().to_string(), ".git"]);
    let open = Repository::at(&repo).unwrap();
    assert_eq!((open.top.clone(), open.main_checkout(), open.line(&["rev-parse", "HEAD"]).unwrap()), (None, None, head));
    plain_git(&repo, &["worktree", "add", "-q", "tree", "main"]);
    let tree = Repository::at(&repo.join("tree")).unwrap();
    assert_eq!((tree.top.as_deref(), tree.main_checkout()), (Some(repo.join("tree").as_path()), None));
    assert_eq!(tree.line(&["status", "--porcelain", NOT_IN_SUBMODULES]).unwrap(), "");
}

#[test]
fn a_login_of_the_person_goes_to_git_and_into_no_file() {
    let bench = Bench::new("login");
    let repo = bench.0.join("repo");
    repository(&repo);
    let open = Repository::at(&repo).unwrap();
    let mut of_the_person = Settings::default();
    of_the_person.put("http", Some("https://a.example.org/"), "extraheader", "AUTHORIZATION: bearer t0ken");
    of_the_person.put("credential", None, "helper", "");
    of_the_person.put("credential", None, "helper", "store");
    let reached = Reached { repository: &open, source: Source::Person("https://a.example.org/x".to_string()), left_out: Vec::new(), of_the_person };
    let said = |name: &str| line(reached.command().args(["config", "--get-all", name])).unwrap();
    assert_eq!(said("http.https://a.example.org/.extraheader"), "AUTHORIZATION: bearer t0ken");
    assert_eq!(said("credential.helper"), "store", "the empty one is printed as an empty line");
    assert_eq!(said("core.fsmonitor"), "false");
    assert!(!fs::read_to_string(open.shadow.0.join("config")).unwrap().contains("t0ken"));
    // without a remote nothing of it is there
    assert!(open.line(&["config", "--get-all", "credential.helper"]).is_err());
}

#[test]
fn a_repository_of_another_user_is_safe_when_the_settings_of_the_person_name_it() {
    let bench = Bench::new("safe");
    let at = bench.0.join("shared/shop");
    fs::create_dir_all(&at).unwrap();
    let text = |path: &Path| path.display().to_string();
    let (own, above, far) = (text(&at), format!("{}/*", text(&bench.0.join("shared"))), text(&bench.0.join("shared")));
    for (names, safe) in [
        (vec![], false),
        (vec!["*"], true),
        (vec![own.as_str()], true),
        (vec![above.as_str()], true),
        (vec![far.as_str()], false),
        (vec!["shared/shop"], false),
        (vec!["*", ""], false),
        (vec!["*", "", own.as_str()], true),
        (vec![own.as_str(), far.as_str()], true),
    ] {
        let mut person = Settings::default();
        names.iter().for_each(|name| person.put("safe", None, "directory", name));
        assert_eq!(is_safe(&person, &at), safe, "{names:?}");
    }
    // one of this user needs no such setting
    repository(&at);
    assert!(owned(&found(&at).unwrap()).is_ok());
}

/// An archive that a person unpacks beside a private repository can hold a `.git` that names it. A worktree and a submodule are named back.
#[test]
fn a_folder_that_names_a_repository_which_does_not_know_it_is_refused() {
    let bench = Bench::new("away-from-here");
    let (private, sent) = (bench.0.join("private"), bench.0.join("sent"));
    repository(&private);
    let away = |to: PathBuf| Trouble::LeadsAway { made: sent.clone(), to };
    let own = private.join(".git");
    // the file in the place of .git
    fs::create_dir_all(sent.join("sub")).unwrap();
    fs::write(sent.join(".git"), "gitdir: ../private/.git\n").unwrap();
    assert_eq!(plain_git(&sent, &["log", "-1", "--format=%s"]), "first", "git goes there, or this shows nothing");
    let trouble = Repository::at(&sent.join("sub")).unwrap_err();
    assert_eq!(trouble, away(own.clone()));
    assert!(trouble.to_string().contains("safe.directory"));
    // a worktree of the person, named by a folder that is not this worktree
    let tree = bench.0.join("tree");
    plain_git(&private, &["worktree", "add", "-q", "--detach", tree.to_str().unwrap()]);
    assert_eq!(Repository::at(&tree).unwrap().common, own);
    fs::write(sent.join(".git"), "gitdir: ../private/.git/worktrees/tree\n").unwrap();
    assert_eq!(Repository::at(&sent).unwrap_err(), away(own.join("worktrees/tree")));
    // a folder .git with the objects of another one
    fs::remove_file(sent.join(".git")).unwrap();
    plain_git(&sent, &["init", "-q"]);
    Repository::at(&sent).unwrap();
    fs::write(sent.join(".git/commondir"), "../../private/.git\n").unwrap();
    assert_eq!(Repository::at(&sent).unwrap_err(), away(own.clone()));
    fs::remove_file(sent.join(".git/commondir")).unwrap();
    // the person said that it is safe: `stays` asks for nothing else
    let place = Found { top: Some(sent.clone()), folder: own.clone(), common: own.clone() };
    assert_eq!(stays(&place, &Settings::default(), &|named| Ok(named == sent)), Ok(()));
    assert_eq!(stays(&place, &Settings::default(), &|_| Ok(false)), Err(away(own)));
    // a submodule lies in the repository around it, which names its folder
    let other = bench.0.join("other");
    repository(&other);
    plain_git(&private, &["submodule", "--quiet", "add", &other.display().to_string(), "part"]);
    let part = Repository::at(&private.join("part")).unwrap();
    assert_eq!((part.top, part.common), (Some(private.join("part")), private.join(".git/modules/part")));
    // and `--separate-git-dir` into the checkout itself
    let apart = bench.0.join("apart");
    plain_git(&bench.0, &["init", "-q", &format!("--separate-git-dir={}", apart.join("own").display()), apart.to_str().unwrap()]);
    assert_eq!(Repository::at(&apart).unwrap().folder, apart.join("own"));
}

/// A pipe where git has a file: nobody writes into it, and azci does not wait for that.
#[cfg(unix)]
#[test]
fn a_pipe_in_a_repository_keeps_nobody_waiting() {
    let bench = Bench::new("pipe");
    let (pipe, copy) = (bench.0.join("pipe"), bench.0.join("copy"));
    crate::step_read::tests::pipe(&pipe);
    let not_a_file = || Trouble::Broken { at: pipe.clone(), why: "not a file".to_string() };
    assert_eq!(small(&pipe, LARGEST_NAME), Err(not_a_file()));
    assert_eq!(first_line(&pipe), Err(not_a_file()));
    assert_eq!(copy_index(&pipe, &copy), Err(not_a_file()));
    assert_eq!(lent(&pipe, &copy), Err(not_a_file()));
    // a file of the largest size is read, and one byte more is too much
    fs::write(bench.0.join("text"), "four").unwrap();
    assert_eq!(small(&bench.0.join("text"), 4), Ok(Some("four".to_string())));
    assert!(matches!(small(&bench.0.join("text"), 3), Err(Trouble::Broken { why, .. }) if why == "larger than 3 bytes"));
}

/// The links that an archive can hold: `.git` itself, and any folder in it that git reads objects and refs from.
#[cfg(unix)]
#[test]
fn a_link_in_a_repository_leads_nowhere_else() {
    let bench = Bench::new("links");
    let (private, sent) = (bench.0.join("private"), bench.0.join("sent"));
    repository(&private);
    repository(&sent);
    let (theirs, own) = (private.join(".git"), sent.join(".git"));
    for part in ["objects", "objects/pack", "refs", "refs/heads", "refs/heads/main", "config"] {
        let (at, kept) = (own.join(part), bench.0.join("kept"));
        fs::rename(&at, &kept).unwrap();
        std::os::unix::fs::symlink(theirs.join(part), &at).unwrap();
        assert_eq!(Repository::at(&sent).unwrap_err(), Trouble::LeadsAway { made: sent.clone(), to: theirs.join(part) }, "{part}");
        fs::remove_file(&at).unwrap();
        fs::rename(&kept, &at).unwrap();
    }
    // one that stays in the repository is followed, and one that leads to a folder above itself ends
    std::os::unix::fs::symlink("..", own.join("refs/around")).unwrap();
    std::os::unix::fs::symlink("heads/main", own.join("refs/same")).unwrap();
    Repository::at(&sent).unwrap();
    fs::rename(&own, bench.0.join("kept")).unwrap();
    std::os::unix::fs::symlink(&theirs, &own).unwrap();
    assert_eq!(Repository::at(&sent).unwrap_err(), Trouble::LeadsAway { made: sent, to: theirs });
}

/// The same on every system: another user made the repository, or a part of it, or the system does not say who did.
#[test]
fn a_repository_whose_owner_is_another_one_or_cannot_be_read_is_refused() {
    let bench = Bench::new("owner");
    let at = bench.0.join("shop");
    fs::create_dir_all(&at).unwrap();
    repository(&at);
    let place = found(&at).unwrap();
    let top = place.top.clone().unwrap();
    let (me, other) = (Account::named("me"), Account::named("other"));
    let judged = |owner: &dyn Fn(&Path) -> io::Result<Account>, is_named: bool| owned_by(&place, &[me.clone()], owner, &|named| Ok(named == top && is_named));
    assert_eq!(judged(&|_| Ok(me.clone()), false), Ok(()));
    let strange = Trouble::OfAnother { at: top.clone(), owner: other.clone() };
    assert_eq!(judged(&|_| Ok(other.clone()), false), Err(strange.clone()));
    // the folder is mine, and its `.git` came from somebody else
    let only_git = |at: &Path| Ok(if at.ends_with(".git") { other.clone() } else { me.clone() });
    assert_eq!(judged(&only_git, false), Err(strange));
    let unread = judged(&|_| Err(io::Error::from(io::ErrorKind::PermissionDenied)), false);
    assert!(matches!(&unread, Err(Trouble::OwnerNotRead { at, .. }) if *at == top), "{unread:?}");
    assert!(unread.unwrap_err().to_string().contains("safe.directory"));
    // the person named it
    assert_eq!(judged(&only_git, true), Ok(()));
    assert_eq!(judged(&|_| Err(io::Error::from(io::ErrorKind::Unsupported)), true), Ok(()));
}

#[test]
fn a_folder_that_an_azci_left_goes_after_a_while() {
    let bench = Bench::new("left");
    let folder = |name: &str| {
        fs::create_dir(bench.0.join(name)).unwrap();
        bench.0.join(name)
    };
    let (new, other) = (folder("azci-git-1-1-1"), folder("work"));
    sweep(&bench.0);
    assert!(new.exists() && other.exists());
    #[cfg(unix)]
    {
        let old = folder("azci-git-2-2-2");
        fs::write(old.join("config"), "x").unwrap();
        for at in [&old, &other] {
            fs::File::open(at).unwrap().set_modified(std::time::SystemTime::now() - LEFT - Duration::from_secs(60)).unwrap();
        }
        sweep(&bench.0);
        assert!(!old.exists() && new.exists() && other.exists());
    }
}

#[cfg(unix)]
#[test]
fn a_git_that_hangs_is_ended() {
    let bench = Bench::new("hangs");
    let repo = bench.0.join("repo");
    repository(&repo);
    let open = Repository::at(&repo).unwrap();
    let mut asks = open.command();
    asks.args(["-c", "alias.wait=!sleep 600", "wait"]);
    let why = read_within(&asks, Input::Closed, Duration::from_millis(200)).unwrap_err();
    assert!(matches!(&why, Trouble::Ended { code: None, said, .. } if said.starts_with("it did not end within")), "{why:?}");
}

#[test]
fn a_commit_that_would_fill_the_disk_is_not_written() {
    let bench = Bench::new("fills");
    let repo = bench.0.join("repo");
    repository(&repo);
    fs::write(repo.join("large"), vec![0u8; 100_000]).unwrap();
    // one file, kept once, under forty names
    let id = plain_git(&repo, &["hash-object", "-w", "large"]);
    for number in 0..40 {
        plain_git(&repo, &["update-index", "--add", "--cacheinfo", &format!("100644,{id},many/{number}")]);
    }
    let commit = plain_git(&repo, &["commit-tree", &plain_git(&repo, &["write-tree"]), "-m", "many"]);
    let (open, tree) = (Repository::at(&repo).unwrap(), bench.0.join("tree"));
    let files = open.files_of(&commit, &["many/"]).unwrap();
    assert!(files.len() == 40 && files.iter().all(|file| file.bytes == Some(100_000) && file.id == id && file.path.starts_with("many/")), "{files:?}");
    let why = open.add_worktree_on(&tree, &commit, 8_000_000).unwrap_err();
    assert!(matches!(&why, Trouble::NoRoom { bytes: 4_000_008, .. }), "{why:?}");
    assert!(!tree.exists() && !repo.join(".git/worktrees").exists());
    open.add_worktree_on(&tree, &commit, 8_000_016).unwrap();
    assert_eq!(fs::read_dir(tree.join("many")).unwrap().count(), 40);
}

#[test]
fn a_clone_that_lacks_files_says_so() {
    let bench = Bench::new("partial");
    let repo = bench.0.join("repo");
    let head = repository(&repo);
    let lost = plain_git(&repo, &["rev-parse", "HEAD:a.txt"]);
    let (folder, file) = lost.split_at(2);
    let object = repo.join(".git/objects").join(folder).join(file);
    #[cfg(windows)]
    #[allow(clippy::permissions_set_readonly_false)]
    {
        let mut may = fs::metadata(&object).unwrap().permissions();
        may.set_readonly(false);
        fs::set_permissions(&object, may).unwrap();
    }
    fs::remove_file(object).unwrap();
    let tree = bench.0.join("tree");
    let ended = |partial: bool| {
        let open = Repository::at(&repo).unwrap();
        let (look, made) = (open.line(&["cat-file", "blob", &lost]).unwrap_err(), open.add_worktree(&tree, &head).unwrap_err());
        assert!(!tree.exists() && fs::read_dir(repo.join(".git/worktrees")).unwrap().next().is_none());
        for one in [look, made] {
            assert_eq!(matches!(one, Trouble::EndedInPartialClone { .. }), partial, "{one}");
        }
    };
    ended(false);
    plain_git(&repo, &["config", "remote.origin.promisor", "true"]);
    ended(true);
}

/// Who may read what azci writes for a repository of several users is said by that repository.
#[test]
fn a_shared_repository_stays_shared() {
    let bench = Bench::new("shared");
    let repo = bench.0.join("repo");
    repository(&repo);
    plain_git(&repo, &["config", "core.sharedRepository", "group"]);
    assert_eq!(line_in(&repo, &["config", "core.sharedRepository"]).unwrap(), "group");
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

#[cfg(unix)]
#[test]
fn a_program_that_is_fed_is_read_at_the_same_time_and_is_ended_when_it_never_ends() {
    let child = |words: &[&str]| {
        let mut command = Command::new(azul_testroom::child());
        command.args(words);
        command
    };
    let much = vec![b'x'; 4 << 20];
    assert!(fed(&child(&["copy"]), &much).unwrap() == much);
    let hangs = read_within(&child(&["copy", "wait", "600000"]), Input::Bytes(Zeroizing::new(much.clone())), Duration::from_millis(200)).unwrap_err();
    assert!(matches!(&hangs, Trouble::Ended { code: None, said, .. } if said.starts_with("it did not end within")), "{hangs:?}");
    let failed = fed(&child(&["swallow", "err", "why", "code", "3"]), b"x").unwrap_err();
    assert!(matches!(&failed, Trouble::Ended { code: Some(3), said, .. } if said == "why"), "{failed:?}");
}

#[test]
fn a_list_of_names_is_read_whole_or_not_at_all() {
    assert_eq!(file_names(b"a b\0c\nd\0\xc3\xa9\0").unwrap(), ["a b", "c\nd", "\u{e9}"]);
    assert_eq!(file_names(b"").unwrap(), Vec::<&str>::new());
    let why = file_names(b"a\0b/\xff\0c\0").unwrap_err();
    assert!(why.contains("\"b/\\xff\" is not UTF-8"), "{why}");
}
