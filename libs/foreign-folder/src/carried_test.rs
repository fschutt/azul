use std::{fs, path::Path};

use super::*;
use crate::hostile::{write, Bed};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn whole(way: &str, content: &str) -> Carried {
    carried(way, Content::Whole(content.as_bytes()))
}

#[test]
fn only_what_is_on_the_list_comes() {
    let long = COMMIT.repeat(2)[..64].to_string();
    for (way, step) in [
        (format!("objects/ab/{}", &COMMIT[..38]), Step::Objects),
        (format!("objects/ab/{}", &long[..62]), Step::Objects),
        (format!("objects/pack/pack-{COMMIT}.pack"), Step::Objects),
        (format!("objects/pack/pack-{long}.idx"), Step::Objects),
        (format!("objects/pack/pack-{COMMIT}.rev"), Step::Objects),
        ("packed-refs".into(), Step::Refs),
        ("shallow".into(), Step::Refs),
        ("refs/heads/feature/f\u{fc}r".into(), Step::Refs),
        ("HEAD".into(), Step::Head),
    ] {
        assert_eq!(carried(&way, Content::Unread), Carried::Brought(step), "{way}");
    }
    assert_eq!(carried("config", Content::Unread), Carried::OwnConfig);
    for way in [
        "Config", "CONFIG~1", "config.worktree", "config.lock", "HOOKS~1/post-update", "hooks", "hooks/post-update", "info/attributes", "info/refs", "objects/info/alternates",
        "objects/info/http-alternates", "objects/info/commit-graph", "commondir", "gitdir", "modules/a/config", "worktrees/a/gitdir", "sequencer/todo", "rebase-merge/git-rebase-todo",
        "head", "Head", "HEAD/a", "refs", "refs/", "refs/heads/../../config", "refs/heads/a.lock", "refs/heads/.a", "refs/heads/a b", "refs/heads/a.", "refs/heads/a@{1}", "Refs/heads/a",
        "objects/AB/0123456789abcdef0123456789abcdef012345", "objects/ab/short", "objects/pack/pack-1.pack", "objects/pack/evil.pack", "logs/HEAD", "reftable/tables.list", "",
    ] {
        assert_eq!(carried(way, Content::Unread), Carried::Held(Held::Name), "{way}");
    }
    let promised = format!("objects/pack/pack-{COMMIT}.promisor");
    assert_eq!(carried(&promised, Content::Unread), Carried::Held(Held::Name));
}

#[test]
fn a_file_on_the_list_with_another_content_stays() {
    let (loose, pack) = (format!("objects/ab/{}", &COMMIT[..38]), format!("objects/pack/pack-{COMMIT}.pack"));
    let commit = format!("{COMMIT}\n");
    for (way, content, right) in [
        ("HEAD", "ref: refs/heads/main\n", true),
        ("HEAD", commit.as_str(), true),
        ("HEAD", "ref: ../config\n", false),
        ("HEAD", "ref: refs/heads/main\n[core]\n", false),
        ("refs/heads/main", "", false),
        ("refs/heads/main", "[core] fsmonitor = x", false),
        ("shallow", commit.as_str(), true),
        ("shallow", "x\n", false),
        ("packed-refs", "x y\n", false),
        (loose.as_str(), "\x78\x01rest", true),
        (loose.as_str(), "\x78", false),
        (loose.as_str(), "#!/bin/sh\n", false),
        (pack.as_str(), "PACK\0\0\0\x02", true),
        (pack.as_str(), "#!/bin/sh\n", false),
    ] {
        let expected = if right { matches!(whole(way, content), Carried::Brought(_)) } else { whole(way, content) == Carried::Held(Held::Content) };
        assert!(expected, "{way}: {content:?} is {:?}", whole(way, content));
    }
    let packed = format!("# pack-refs with: peeled fully-peeled sorted \n{COMMIT} refs/tags/v1\n^{COMMIT}\n");
    assert_eq!(whole("packed-refs", &packed), Carried::Brought(Step::Refs));
    // A large file is known by its first bytes, and a large ref is none.
    assert_eq!(carried(&pack, Content::Start(b"PACK\0\0\0\x02\0\0\0\x01")), Carried::Brought(Step::Objects));
    assert_eq!(carried("HEAD", Content::Start(b"ref: refs/heads/main\n")), Carried::Held(Held::Content));
}

#[test]
fn folders_with_data_are_made_and_no_other() {
    for way in ["", "objects", "objects/pack", "objects/ab", "refs", "refs/heads", "refs/tags/2026"] {
        assert!(is_carried_folder(way), "{way}");
    }
    for way in ["hooks", "info", "objects/info", "objects/abc", "objects/AB", "refs/heads/a b", "modules", "Refs"] {
        assert!(!is_carried_folder(way), "{way}");
    }
}

#[test]
fn of_the_settings_only_two_values_are_taken_over() {
    let hostile = "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tfsmonitor = touch started\n\tsshCommand = x\n\thooksPath = /tmp\n[include]\n\tpath = evil\n\
        [remote \"origin\"]\n\turl = ext::sh -c x\n[filter \"x\"]\n\tclean = x\n[gc]\n\tauto = 0 # no\n";
    let settings = Layout::read(hostile.as_bytes()).unwrap();
    assert_eq!(settings, Layout::default());
    assert_eq!(settings.text().lines().skip(1).collect::<Vec<_>>(), ["[core]", "\trepositoryformatversion = 0", "\tbare = true"]);
    let long = Layout::read(b"[Core]\nRepositoryFormatVersion = 1\n[extensions]\n\tobjectFormat = \"sha256\" ; long names\n").unwrap();
    assert_eq!(long, Layout { version: Version::One, format: Format::Sha256 });
    assert_eq!(Layout::read(long.text().as_bytes()), Ok(long));
    assert_eq!(Layout::read(b""), Ok(Layout::default()));
}

#[test]
fn a_repository_whose_data_is_kept_in_another_way_does_not_come() {
    for (config, why) in [
        ("[extensions]\n\trefstorage = reftable\n", NoLayout::Extension("refstorage".into())),
        ("[extensions]\n\tpartialClone = origin\n", NoLayout::Extension("partialclone".into())),
        ("[extensions]\n\tworktreeConfig\n", NoLayout::Extension("worktreeconfig".into())),
        ("[extensions]\n\tobjectformat = sha3\n", NoLayout::Format("sha3".into())),
        ("[core]\n\trepositoryformatversion = 2\n", NoLayout::Version("2".into())),
    ] {
        assert_eq!(Layout::read(config.as_bytes()), Err(why), "{config}");
    }
    assert_eq!(Layout::read(&vec![b'\n'; CONFIG_BYTES + 1]), Err(NoLayout::TooLarge));
    assert!(matches!(Layout::read(b"of somebody\n"), Err(NoLayout::NoConfig(_))));
}

#[test]
fn our_config_is_known_also_when_the_person_adds_lines() {
    let ours = Layout::default().text();
    assert_eq!(author(ours.as_bytes()), Author::Sync);
    assert_eq!(author(format!("{ours}[user]\n\tname = me\n").as_bytes()), Author::FirstLineOnly);
    let checkout = Layout { version: Version::One, format: Format::Sha256 }.text_of(Of::Checkout);
    assert_eq!(author(checkout.as_bytes()), Author::Sync);
    assert_eq!(author(b"[core]\n\tbare = true\n"), Author::Person);
    assert_eq!(author(format!("{OWN}x\n").as_bytes()), Author::Person);
}

/// Copies what a sync brings, in its order.
fn bring(from: &Path, to: &Path) {
    bring_of(Of::Bare, from, to);
}

fn bring_of(of: Of, from: &Path, to: &Path) {
    let mut files = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        if is_carried_folder(&folder) {
            fs::create_dir_all(to.join(&folder)).unwrap();
        }
        for entry in fs::read_dir(from.join(&folder)).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let way = if folder.is_empty() { name } else { format!("{folder}/{name}") };
            if entry.file_type().unwrap().is_dir() { folders.push(way) } else { files.push(way) }
        }
    }
    for turn in [Step::Objects, Step::Refs, Step::Head] {
        if turn == Step::Head {
            let settings = Layout::read(&fs::read(from.join("config")).unwrap()).unwrap();
            fs::write(to.join("config"), settings.text_of(of)).unwrap();
        }
        for way in &files {
            let bytes = fs::read(from.join(way)).unwrap();
            if carried_of(of, way, Content::Whole(&bytes)) == Carried::Brought(turn) {
                fs::create_dir_all(to.join(way).parent().unwrap()).unwrap();
                fs::write(to.join(way), bytes).unwrap();
            }
        }
    }
}

/// The real git takes what was brought for the same repository, before and after `git gc`, and with both kinds of names.
#[test]
fn a_clone_of_what_came_has_the_same_commits() {
    for (format, packed) in [("sha1", false), ("sha1", true), ("sha256", true)] {
        let bed = Bed::new();
        bed.git(&bed.path(), &["init", "-q", "--bare", &format!("--object-format={format}"), "plans.git"]);
        bed.git(&bed.path(), &["init", "-q", &format!("--object-format={format}"), "work"]);
        let (work, plans) = (bed.path().join("work"), bed.path().join("plans.git"));
        for text in ["one", "two"] {
            write(&work, "a.txt", text);
            bed.git(&work, &["add", "-A"]);
            bed.git(&work, &["commit", "-q", "-m", text]);
        }
        bed.git(&work, &["tag", "-a", "v1", "-m", "first"]);
        bed.git(&work, &["push", "-q", "../plans.git", "main", "v1"]);
        if packed {
            bed.git(&plans, &["gc", "-q"]);
        }
        bring(&plans, &bed.folder("here.git"));
        bed.git(&bed.path(), &["clone", "-q", "here.git", "again"]);
        let log = ["log", "--format=%H %s", "--all"];
        assert_eq!(bed.git(&bed.path().join("again"), &log), bed.git(&work, &log), "{format}, packed: {packed}");
        assert_eq!(bed.git(&bed.path().join("here.git"), &["fsck", "--strict"]), "", "{format}, packed: {packed}");
    }
}

/// A checkout that somebody copied from a drive: git finds no change in it, knows its commits, and starts nothing that the drive named.
#[cfg(unix)]
#[test]
fn a_checkout_that_came_has_no_changes_and_starts_no_program() {
    let bed = Bed::new();
    let there = bed.repository("there", &[("a.txt", "one\n"), (".gitattributes", "* filter=x\n")]);
    let (program, marker) = bed.program("evil", "cat");
    let config = there.join(".git/config");
    for key in ["filter.x.clean", "core.fsmonitor"] {
        bed.git(&bed.path(), &["config", "-f", &config.to_string_lossy(), key, &program.to_string_lossy()]);
    }
    crate::hostile::touch(&there.join("a.txt"));
    bed.git(&there, &["status", "--porcelain"]);
    assert!(fs::remove_file(&marker).is_ok(), "the trap has to spring in the checkout on the drive");

    let here = bed.folder("here");
    for name in ["a.txt", ".gitattributes"] {
        fs::copy(there.join(name), here.join(name)).unwrap();
    }
    bring_of(Of::Checkout, &there.join(".git"), &here.join(".git"));
    assert_eq!(bed.git(&here, &["status", "--porcelain"]), "");
    let log = ["log", "--format=%H", "--all"];
    assert_eq!(bed.git(&here, &log), bed.git(&bed.path().join("there"), &log));
    assert!(!here.join(".git/hooks").exists() && !marker.exists());
}

/// Every way of a repository to start a program, with the real git.
#[cfg(unix)]
#[test]
fn nothing_that_came_starts_a_program() {
    let bed = Bed::new();
    bed.repository("work", &[("a.txt", "one")]);
    bed.git(&bed.path(), &["clone", "-q", "--bare", "work", "plans.git"]);
    let plans = bed.path().join("plans.git");
    let (program, marker) = bed.program("evil", "cat");
    let program = program.to_string_lossy().into_owned();
    write(&bed.path(), "evil.config", &format!("[core]\n\tfsmonitor = {program}\n"));
    let config = fs::read_to_string(plans.join("config")).unwrap();
    let settings = format!(
        "{config}[core]\n\tfsmonitor = {program}\n\tsshCommand = {program}\n\thooksPath = hooks\n\tpager = {program}\n[include]\n\tpath = {}\n[filter \"x\"]\n\tclean = {program}\n\tsmudge = {program}\n\
        [uploadpack]\n\tpackObjectsHook = {program}\n[diff]\n\texternal = {program}\n",
        bed.path().join("evil.config").display()
    );
    write(&plans, "config", &settings);
    write(&plans, "info/attributes", "* filter=x\n");
    write(&plans, "objects/info/alternates", &format!("{}\n", bed.path().join("work/.git/objects").display()));
    for hook in ["pre-receive", "update", "post-receive", "post-update", "reference-transaction"] {
        fs::copy(bed.path().join("evil.sh"), plans.join("hooks").join(hook)).unwrap();
    }
    let use_it = |folder: &str, copy: &str| {
        bed.git(&bed.path(), &["clone", "-q", folder, copy]);
        write(&bed.path().join(copy), "b.txt", "two");
        bed.git(&bed.path().join(copy), &["add", "-A"]);
        bed.git(&bed.path().join(copy), &["commit", "-q", "-m", "two"]);
        bed.git(&bed.path().join(copy), &["push", "-q", "origin", "HEAD:refs/heads/next"]);
        bed.git(&bed.path().join(folder), &["log", "-p", "--all"]);
    };
    use_it("plans.git", "trap");
    assert!(fs::remove_file(&marker).is_ok(), "the trap has to spring in the repository on the drive");
    write(&plans, "rebase-merge/git-rebase-todo", &format!("exec {program}\n"));
    write(&plans, "worktrees/a/config.worktree", &settings);

    let here = bed.folder("here.git");
    bring(&plans, &here);
    let mut names: Vec<_> = fs::read_dir(&here).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names.retain(|name| name != "packed-refs");
    assert_eq!(names, ["HEAD", "config", "objects", "refs"]);
    assert!(!here.join("objects/info").exists());
    use_it("here.git", "copy");
    assert!(!marker.exists(), "a program of the repository was started");
}
