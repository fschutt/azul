use std::{fs, path::PathBuf};

use super::*;
use crate::git_wire::tests::{commit, git, id, word, Bed};

/// The repository of a checkout, as it lies on the disk. The settings in these beds are those of `git init`.
fn open(at: &Path) -> Reader {
    Reader::of(&at.join(".git"), Some(at)).unwrap()
}

fn lines(at: &Path, words: &[&str]) -> Vec<String> {
    String::from_utf8(git(at, words, b"")).unwrap().split(['\n', '\0']).filter(|line| !line.is_empty()).map(str::to_string).collect()
}

/// A commit with these ones before it and these files, made without a checkout.
fn made(at: &Path, before: &[Id], files: &[(&str, &str)]) -> Id {
    let mut list = String::new();
    for (name, text) in files {
        let blob = String::from_utf8(git(at, &["hash-object", "-w", "--stdin"], text.as_bytes())).unwrap();
        list.push_str(&format!("100644 blob {}\t{name}\n", blob.trim()));
    }
    let tree = String::from_utf8(git(at, &["mktree"], list.as_bytes())).unwrap();
    let parents: Vec<String> = before.iter().map(Id::to_string).collect();
    let mut words = vec!["commit-tree", tree.trim(), "-m", "a"];
    parents.iter().for_each(|parent| words.extend(["-p", parent.as_str()]));
    id(&word(at, &words))
}

#[test]
fn a_name_means_the_commit_that_git_says() {
    let bed = Bed::new("read-names");
    let at = bed.folder("a");
    let (first, second) = (id(&commit(&at, &[("a", "1")])), id(&commit(&at, &[("a", "2"), ("folder/b", "3")])));
    git(&at, &["tag", "light", "HEAD~1"], b"");
    git(&at, &["tag", "-a", "-m", "x", "heavy", "HEAD"], b"");
    git(&at, &["tag", "-a", "-m", "x", "twice", "heavy"], b"");
    git(&at, &["branch", "side/way", "HEAD~1"], b"");
    let reader = open(&at);
    for (name, commit) in [("HEAD", second), ("main", second), ("HEAD~1", first), ("light", first), ("heavy", second), ("twice", second), ("refs/heads/side/way", first), ("side/way", first)] {
        assert_eq!(reader.commit(name), Ok(Named::Commit(commit)), "{name}");
    }
    assert_eq!(reader.commit(&second.to_string()), Ok(Named::Commit(second)));
    assert_eq!(reader.commit(&second.to_string()[..12]), Ok(Named::Commit(second)));
    let folder = id(&word(&at, &["rev-parse", "HEAD:folder"]));
    assert_eq!(reader.commit("HEAD:folder"), Ok(Named::NoCommit { id: folder, kind: Kind::Folder }));
    let nobody = "09723a514ca0a1908283d5c160e6d0596942d8c2";
    assert_eq!(reader.commit(nobody), Ok(Named::Missing(id(nobody))));
    for name in ["none", "", "HEAD~9", "-x", "../HEAD", "refs/heads/none", "a b"] {
        assert!(matches!(reader.commit(name), Ok(Named::Nothing(_))), "{name:?} {:?}", reader.commit(name));
    }
    assert_eq!(reader.commit(&"a".repeat(64)), Err(NotRead::Sha256));
    assert_eq!((reader.title(second), reader.author(second)), (Ok("a".to_string()), Ok("a".to_string())));
    assert!(second.to_string().starts_with(&reader.short(second)));
}

#[test]
fn head_and_the_refs_are_those_of_git() {
    let bed = Bed::new("read-refs");
    let at = bed.folder("a");
    git(&at, &["init", "-q", "-b", "main"], b"");
    assert_eq!(open(&at).head(), Ok(Head::Unborn("refs/heads/main".to_string())));
    let first = id(&commit(&at, &[("a", "1")]));
    git(&at, &["branch", "b/c"], b"");
    git(&at, &["pack-refs", "--all"], b"");
    let second = id(&commit(&at, &[("a", "2")]));
    git(&at, &["update-ref", "refs/remotes/origin/main", &first.to_string()], b"");
    git(&at, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"], b"");
    let reader = open(&at);
    assert_eq!(reader.head(), Ok(Head::Branch { name: "refs/heads/main".to_string(), commit: second }));
    assert_eq!(reader.leads("refs/remotes/origin/HEAD"), Ok(Leads::To("refs/remotes/origin/main".to_string())));
    assert_eq!(reader.leads("refs/heads/b/c"), Ok(Leads::At(first)));
    assert_eq!((reader.leads("main"), reader.leads("refs/heads/none")), (Ok(Leads::Absent), Ok(Leads::Absent)));
    for folder in ["refs/heads/", "refs/remotes/origin/", "refs/tags/"] {
        let ours: Vec<String> = reader.refs(folder).unwrap().into_iter().map(|(name, id)| format!("{id} {name}")).collect();
        assert_eq!(ours, lines(&at, &["for-each-ref", "--format=%(objectname) %(refname)", folder]), "{folder}");
    }
    git(&at, &["checkout", "-q", "--detach", "HEAD~1"], b"");
    assert_eq!(open(&at).head(), Ok(Head::Commit(first)));
}

/// A history with two merges, a second beginning and two sides that were merged into each other.
fn tangle(at: &Path) -> Vec<Id> {
    git(at, &["init", "-q", "-b", "main"], b"");
    let mut all = Vec::new();
    let steps: [(&[usize], &str); 11] = [(&[], "1"), (&[0], "2"), (&[0], "1"), (&[1, 2], "2"), (&[2, 1], "3"), (&[3], "2"), (&[4], "3"), (&[5, 6], "4"), (&[], "9"), (&[7, 8], "4"), (&[8], "9")];
    for (number, (before, text)) in steps.into_iter().enumerate() {
        let before: Vec<Id> = before.iter().map(|at| all[*at]).collect();
        all.push(made(at, &before, &[("azci.json", text), ("other", &number.to_string())]));
    }
    all
}

#[test]
fn the_history_is_the_one_that_git_sees() {
    let bed = Bed::new("read-history");
    let at = bed.folder("a");
    let all = tangle(&at);
    let reader = open(&at);
    for one in &all {
        for other in &all {
            let (a, b) = (one.to_string(), other.to_string());
            let bases = std::process::Command::new("git").arg("-C").arg(&at).args(["merge-base", "--all", &a, &b]).output().unwrap().stdout;
            let bases: Vec<Id> = String::from_utf8(bases).unwrap().lines().map(id).collect();
            assert_eq!(reader.order(*one, *other), Ok(if bases == [*one] { Order::Before } else { Order::NotBefore }), "{a} {b}");
            match reader.common(*one, *other).unwrap() {
                Common::At(id) => assert!(bases.contains(&id), "{a} {b}"),
                Common::None => assert!(bases.is_empty(), "{a} {b}"),
                Common::NotKnown(why) => panic!("{why}"),
            }
            let History::All(ours) = reader.since(*one, *other).unwrap() else { panic!() };
            let mut theirs: Vec<Id> = lines(&at, &["rev-list", &format!("{a}..{b}")]).iter().map(|line| id(line)).collect();
            for (number, commit) in ours.iter().enumerate() {
                assert!(ours[number + 1..].iter().all(|later| reader.order(*later, *commit) == Ok(Order::NotBefore)), "each after those before it");
            }
            let mut ours = ours;
            ours.sort();
            theirs.sort();
            assert_eq!(ours, theirs, "{a}..{b}");
        }
    }
}

#[test]
fn the_changes_of_a_file_are_those_of_git_log() {
    let bed = Bed::new("read-changes");
    let at = bed.folder("a");
    let all = tangle(&at);
    let reader = open(&at);
    let nothing = "0".repeat(40);
    let name = |at: At| match at {
        At::Absent => nothing.clone(),
        At::File(id) => id.to_string(),
        other => panic!("{other:?}"),
    };
    for one in &all {
        for other in &all {
            let History::All(ours) = reader.changes(*one, *other, "azci.json").unwrap() else { panic!() };
            let mut ours: Vec<String> = ours.iter().map(|change| format!("{} {}", name(change.before), name(change.after))).collect();
            let words = ["log", "-m", "--full-history", "--parents", "--raw", "--no-abbrev", "--no-renames", "--format="];
            let range = format!("{one}..{other}");
            let theirs = lines(&at, &words.iter().copied().chain([range.as_str(), "--", "azci.json"]).collect::<Vec<_>>());
            let mut theirs: Vec<String> = theirs.iter().filter(|line| line.starts_with(':')).map(|line| line.split(' ').skip(2).take(2).collect::<Vec<_>>().join(" ")).collect();
            ours.sort();
            theirs.sort();
            assert_eq!(ours, theirs, "{range}");
        }
        let last = lines(&at, &["log", "-1", "--format=%H", &one.to_string(), "--", "azci.json"]);
        assert_eq!(reader.last_change(*one, "azci.json"), Ok(Last::By(id(&last[0]))));
        assert_eq!(reader.last_change(*one, "none"), Ok(Last::Never));
    }
}

/// Whoever makes a commit writes its time. A walk that believed it would end too early.
#[test]
fn a_wrong_time_in_a_commit_changes_no_answer() {
    let bed = Bed::new("read-time");
    let at = bed.folder("a");
    git(&at, &["init", "-q", "-b", "main"], b"");
    let mut all: Vec<Id> = Vec::new();
    for (number, time) in [100, 4_000_000_000_u64, 1, 3_000_000_000, 2].into_iter().enumerate() {
        let blob = String::from_utf8(git(&at, &["hash-object", "-w", "--stdin"], number.to_string().as_bytes())).unwrap();
        let tree = String::from_utf8(git(&at, &["mktree"], format!("100644 blob {}\tazci.json\n", blob.trim()).as_bytes())).unwrap();
        let before = all.last().map(|id| format!("parent {id}\n")).unwrap_or_default();
        let text = format!("tree {}\n{before}author a <a@example.org> {time} +0000\ncommitter a <a@example.org> {time} +0000\n\na\n", tree.trim());
        all.push(id(String::from_utf8(git(&at, &["hash-object", "-t", "commit", "-w", "--stdin"], text.as_bytes())).unwrap().trim()));
    }
    let reader = open(&at);
    for (number, one) in all.iter().enumerate() {
        for (later, other) in all.iter().enumerate() {
            assert_eq!(reader.order(*one, *other), Ok(if number <= later { Order::Before } else { Order::NotBefore }));
            let History::All(since) = reader.since(*one, *other).unwrap() else { panic!() };
            assert_eq!(since, all.get(number + 1..=later).unwrap_or_default());
        }
    }
}

#[test]
fn a_clone_without_its_history_says_that_it_does_not_know() {
    let bed = Bed::new("read-shallow");
    let from = bed.folder("from");
    let all: Vec<Id> = (0..4).map(|number| id(&commit(&from, &[("azci.json", &number.to_string())]))).collect();
    git(&bed.0, &["clone", "-q", "--depth", "2", &format!("file://{}", from.display()), "to"], b"");
    let reader = open(&bed.0.join("to"));
    assert_eq!(reader.order(all[2], all[3]), Ok(Order::Before));
    assert_eq!(reader.order(all[0], all[3]), Ok(Order::NotKnown(Unknown::Cut(all[2]))));
    assert_eq!(reader.order(all[3], all[0]), Ok(Order::NotKnown(Unknown::Missing(all[0]))));
    assert_eq!(reader.since(all[0], all[3]), Ok(History::NotKnown(Unknown::Cut(all[2]))));
    assert_eq!(reader.since(all[2], all[3]), Ok(History::All(vec![all[3]])));
    assert_eq!(reader.changes(all[2], all[3], "azci.json").map(|found| matches!(found, History::All(list) if list.len() == 1)), Ok(true));
    assert_eq!(reader.held(all[0]), Ok(Held::Missing));
    assert_eq!(reader.common(all[3], all[0]), Ok(Common::NotKnown(Unknown::Cut(all[2]))));
}

#[test]
fn a_path_of_a_commit_is_what_git_lists() {
    let bed = Bed::new("read-paths");
    let at = bed.folder("a");
    commit(&at, &[("a.txt", "hello\n"), ("x/y/z", "deep"), ("run", "#!/bin/sh\n")]);
    git(&at, &["update-index", "--chmod=+x", "run"], b"");
    git(&at, &["update-index", "--add", "--cacheinfo", "160000,09723a514ca0a1908283d5c160e6d0596942d8c2,sub"], b"");
    let target = String::from_utf8(git(&at, &["hash-object", "-w", "--stdin"], b"a.txt")).unwrap();
    git(&at, &["update-index", "--add", "--cacheinfo", &format!("120000,{},link", target.trim())], b"");
    git(&at, &["commit", "-q", "-m", "b"], b"");
    let reader = open(&at);
    let head = id(&word(&at, &["rev-parse", "HEAD"]));
    let of = |path: &str| id(&word(&at, &["rev-parse", &format!("HEAD:{path}")]));
    assert_eq!(reader.at(head, "a.txt"), Ok(At::File(of("a.txt"))));
    assert_eq!(reader.at(head, "x/y/z"), Ok(At::File(of("x/y/z"))));
    assert_eq!(reader.at(head, "x/y"), Ok(At::Folder(of("x/y"))));
    assert_eq!(reader.at(head, "run"), Ok(At::Program(of("run"))));
    assert_eq!(reader.at(head, "link"), Ok(At::Link(of("link"))));
    assert_eq!(reader.at(head, "sub"), Ok(At::Module(id("09723a514ca0a1908283d5c160e6d0596942d8c2"))));
    for path in ["none", "a.txt/b", "x/none", "", "x/", "A.TXT"] {
        assert_eq!(reader.at(head, path), Ok(At::Absent), "{path:?}");
    }
    assert_eq!(reader.content(of("a.txt"), 6), Ok(Content::Here(b"hello\n".to_vec())));
    assert_eq!(reader.content(of("a.txt"), 5), Ok(Content::TooLarge(6)));
    assert_eq!(reader.content(of("x"), 100), Err(NotRead::OtherKind { id: of("x"), kind: Kind::Folder, wanted: Kind::File }));
    assert_eq!(reader.content(id("09723a514ca0a1908283d5c160e6d0596942d8c2"), 5), Ok(Content::Missing));
}

/// A checkout with one of each thing that can happen to a file.
fn messy(bed: &Bed) -> PathBuf {
    let at = bed.folder("messy");
    commit(&at, &[
        (".gitignore", "*.log\n/build/\n!keep.log\n"), ("same", "same\n"), ("edited", "one\n"), ("gone", "x"), ("staged", "one\n"), ("moved", "a file that is moved to another name\n"), ("mode", "#!/bin/sh\n"),
        ("dos", "a\nb\n"), ("text", "a\nb\n"), (".gitattributes", "text eol=crlf\n"), ("folder/in", "x"), ("tracked.log", "x"), ("both", "one\n"),
    ]);
    fs::write(at.join("edited"), "two\n").unwrap();
    fs::remove_file(at.join("gone")).unwrap();
    fs::write(at.join("staged"), "two\n").unwrap();
    git(&at, &["add", "staged"], b"");
    git(&at, &["mv", "moved", "moved to"], b"");
    fs::write(at.join("both"), "two\n").unwrap();
    git(&at, &["add", "both"], b"");
    fs::write(at.join("both"), "three\n").unwrap();
    fs::write(at.join("dos"), "a\r\nb\r\n").unwrap();
    // the attribute says that this one has such line ends in the checkout: it is the same file
    fs::write(at.join("text"), "a\r\nb\r\n").unwrap();
    fs::write(at.join("meant"), "x").unwrap();
    git(&at, &["add", "-N", "meant"], b"");
    for (name, text) in [("new", "x"), ("a.log", "x"), ("folder/keep.log", "x"), ("build/out", "x"), ("deep/er/new", "x"), ("name with ü", "x")] {
        fs::create_dir_all(at.join(name).parent().unwrap()).unwrap();
        fs::write(at.join(name), text).unwrap();
    }
    fs::create_dir_all(at.join("empty/folder")).unwrap();
    commit(&bed.folder("messy/nested"), &[("inner", "x")]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(at.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("same", at.join("link")).unwrap();
        fs::remove_file(at.join("folder/in")).unwrap();
        std::os::unix::fs::symlink("../same", at.join("folder/in")).unwrap();
    }
    at
}

#[test]
fn the_files_of_a_checkout_are_those_of_git() {
    let bed = Bed::new("read-files");
    let at = messy(&bed);
    let reader = open(&at);
    let tracked = reader.tracked().unwrap();
    assert_eq!(tracked.iter().map(|file| file.path.clone()).collect::<Vec<_>>(), lines(&at, &["ls-files", "-z"]));
    let staged: Vec<String> = tracked
        .iter()
        .map(|file| match file.at {
            At::File(id) => format!("100644 {id} 0\t{}", file.path),
            At::Program(id) => format!("100755 {id} 0\t{}", file.path),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(staged, lines(&at, &["ls-files", "--stage", "-z"]));
    let loose: Vec<String> = reader
        .loose()
        .unwrap()
        .into_iter()
        .map(|one| match one {
            Loose::File(path) => path,
            Loose::Repository(path) => format!("{path}/"),
        })
        .collect();
    let mut theirs = lines(&at, &["ls-files", "--others", "--exclude-standard", "-z"]);
    theirs.sort();
    assert_eq!(loose, theirs);
    let sorted = |words: &[&str]| lines(&at, words).into_iter().collect::<BTreeSet<String>>();
    assert_eq!(reader.changed().unwrap(), sorted(&["diff", "--name-only", "-z", "--no-renames"]));
    let mut added = sorted(&["diff", "--cached", "--name-only", "-z", "--no-renames"]);
    // git leaves out a file that `git add -N` only announced
    added.insert("meant".to_string());
    assert_eq!(reader.added().unwrap(), added);
}

/// The Mac takes no such name.
#[test]
#[cfg(target_os = "linux")]
fn a_name_that_is_no_text_is_named_and_not_changed() {
    use std::os::unix::ffi::OsStrExt;
    let bed = Bed::new("read-latin");
    let at = bed.folder("a");
    commit(&at, &[("a", "1")]);
    fs::write(at.join(std::ffi::OsStr::from_bytes(b"M\xfcller")), "x").unwrap();
    let bad = NotRead::NotUtf8("M\u{fffd}ller".to_string());
    assert_eq!((open(&at).loose(), open(&at).changed()), (Err(bad.clone()), Ok(BTreeSet::new())));
    git(&at, &["add", "-A"], b"");
    assert_eq!(open(&at).tracked(), Err(bad));
}

#[test]
fn a_file_with_an_open_merge_is_there_once() {
    let bed = Bed::new("read-merge");
    let at = bed.folder("a");
    commit(&at, &[("a", "1\n"), ("b", "1\n")]);
    git(&at, &["checkout", "-q", "-b", "side"], b"");
    commit(&at, &[("a", "2\n")]);
    git(&at, &["checkout", "-q", "main"], b"");
    commit(&at, &[("a", "3\n")]);
    let merge = std::process::Command::new("git").arg("-C").arg(&at).args(["-c", "user.name=a", "-c", "user.email=a@example.org", "merge", "-q", "side"]).output().unwrap();
    assert!(!merge.status.success());
    let reader = open(&at);
    assert_eq!(reader.tracked().unwrap().iter().map(|file| (file.path.as_str(), file.is)).collect::<Vec<_>>(), [("a", Merge::Open), ("b", Merge::Settled)]);
    assert_eq!((reader.changed().unwrap(), reader.added().unwrap()), (BTreeSet::from(["a".to_string()]), BTreeSet::from(["a".to_string()])));
}

#[test]
fn a_sparse_checkout_has_all_files_of_its_index() {
    let bed = Bed::new("read-sparse");
    let at = bed.folder("a");
    commit(&at, &[("top", "1"), ("in/a", "1"), ("out/b", "1"), ("out/deep/c", "1")]);
    let before = lines(&at, &["ls-files", "-z"]);
    git(&at, &["sparse-checkout", "set", "--cone", "--sparse-index", "in"], b"");
    assert!(!at.join("out").exists());
    let reader = open(&at);
    assert_eq!(reader.tracked().unwrap().into_iter().map(|file| file.path).collect::<Vec<_>>(), before);
    assert_eq!((reader.changed().unwrap(), reader.added().unwrap(), reader.loose().unwrap()), (BTreeSet::new(), BTreeSet::new(), Vec::new()));
}

#[test]
fn a_repository_that_names_its_commits_with_sha_256_is_refused() {
    let bed = Bed::new("read-sha256");
    let at = bed.folder("a");
    git(&at, &["init", "-q", "--object-format=sha256"], b"");
    assert_eq!(Reader::of(&at.join(".git"), Some(&at)).err(), Some(NotRead::Sha256));
}

#[test]
fn a_repository_without_files_has_no_checkout() {
    let bed = Bed::new("read-bare");
    let reader = Reader::of(&bed.bare("a"), None).unwrap();
    assert_eq!((reader.loose(), reader.changed()), (Err(NotRead::NoFiles), Err(NotRead::NoFiles)));
    assert_eq!(reader.tracked(), Ok(Vec::new()));
}
