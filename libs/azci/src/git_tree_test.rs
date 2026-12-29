use gix::objs::Write as _;

use super::*;
use crate::git_wire::tests::{commit, id, Bed};

/// Writes the entries of a folder as they are given, good or bad.
fn folder(objects: &Objects, entries: &[(&str, &[u8], Id)]) -> Id {
    let mut data = Vec::new();
    for (mode, name, id) in entries {
        data.extend([mode.as_bytes(), b" ", name, b"\0", id.raw().as_bytes()].concat());
    }
    Id::of(objects.0.write_buf(ObjectKind::Tree, &data).unwrap())
}

fn blob(objects: &Objects, text: &[u8]) -> Id {
    Id::of(objects.0.write_buf(ObjectKind::Blob, text).unwrap())
}

fn empty(bed: &Bed) -> Objects {
    Objects::at(&bed.bare("repository").join("objects"), 1 << 20).unwrap()
}

fn read(objects: &Objects, top: Id) -> Result<Tree, Refused> {
    Tree::below(objects, top, &Limits::default(), false)
}

#[test]
fn names_that_lead_elsewhere_are_refused() {
    use BadName::*;
    let everywhere: [(&[u8], BadName); 16] = [
        (b"", Empty), (b".", Dots), (b"..", Dots), (b"a/b", Sign), (b"/etc", Sign), (b"a\0b", Sign), (b"\xff", NotUtf8), (b".git", Repository), (b".GIT", Repository), (b".Git ", Repository),
        (b".git...", Repository), (b"git~1", Repository), (b"GIT~2", Repository), (b".git::$INDEX_ALLOCATION", Repository), (b".g\xe2\x80\x8cit", Repository), (b"a\\.git\\config", Repository),
    ];
    for (name, what) in everywhere {
        for is_windows in [false, true] {
            assert_eq!(judged(name, is_windows), Err(what), "{:?}", String::from_utf8_lossy(name));
        }
    }
    for name in ["con", "NUL.txt", "com1", "a:b", "a ", "a.", "a\\b", "what?"] {
        assert_eq!(judged(name.as_bytes(), true), Err(NotOnWindows), "{name}");
        assert_eq!(judged(name.as_bytes(), false), Ok(name));
    }
    assert_eq!(judged(b"a\\..\\..\\b", true), Err(Dots));
    for name in [".gitignore", ".github", "git", "git~", "a.git", "..a", "console", "com10", "\u{e4}"] {
        assert_eq!(judged(name.as_bytes(), true), Ok(name));
    }
}

#[test]
fn a_commit_with_such_a_name_is_refused_as_a_whole() {
    let bed = Bed::new("tree-names");
    let objects = empty(&bed);
    let file = blob(&objects, b"x");
    let hooks = folder(&objects, &[("100755", b"post-checkout", file)]);
    for name in [b"..".as_slice(), b".git", b".GIT", b"git~1", b"a/../../b"] {
        for top in [folder(&objects, &[("40000", name, hooks)]), folder(&objects, &[("100644", name, file)])] {
            let below = folder(&objects, &[("100644", b"good", file), ("40000", b"sub", top)]);
            assert!(matches!(read(&objects, below), Err(Refused::Name { .. })), "{:?}", String::from_utf8_lossy(name));
        }
    }
    assert_eq!(read(&objects, folder(&objects, &[("120000", b"a", file), ("40000", b"a", hooks)])), Err(Refused::Twice("a".to_string())));
    assert!(matches!(read(&objects, folder(&objects, &[("20644", b"device", file)])), Err(Refused::Mode { .. } | Refused::Unreadable { .. })));
    // a folder that says it is a file, and an object that is not there
    assert!(matches!(read(&objects, folder(&objects, &[("100644", b"a", hooks)])), Err(Refused::Unreadable { .. })));
    let gone = id("09723a514ca0a1908283d5c160e6d0596942d8c2");
    assert_eq!(read(&objects, folder(&objects, &[("100644", b"a", gone)])), Err(Refused::Lacks { id: gone, path: "a".to_string() }));
}

#[test]
fn links_stay_inside_of_the_commit() {
    let bed = Bed::new("tree-links");
    let objects = empty(&bed);
    let link = |path: &str, target: &str| {
        let mut parts: Vec<&str> = path.split('/').collect();
        let mut at = folder(&objects, &[("120000", parts.pop().unwrap().as_bytes(), blob(&objects, target.as_bytes()))]);
        while let Some(part) = parts.pop() {
            at = folder(&objects, &[("40000", part.as_bytes(), at)]);
        }
        read(&objects, at)
    };
    for (path, target) in [("a", "b"), ("d/a", "./../d/../c"), ("d/a", "../b"), ("d/e/a", "../../x"), ("a", "a"), ("a", ".")] {
        assert!(link(path, target).is_ok(), "{path} -> {target}");
    }
    for (path, target) in [("a", "/etc/passwd"), ("a", ".."), ("a", "../b"), ("d/a", "../../b"), ("a", "b/../../c"), ("a", ".git/config"), ("d/a", "../.GIT/hooks")] {
        assert_eq!(link(path, target), Err(Refused::LinkOut { path: path.to_string(), target: target.to_string() }), "{path} -> {target}");
    }
    // `d/x` is the first folder itself, so `d/y` is the one above it
    let (up, over) = (blob(&objects, b".."), blob(&objects, b"x/.."));
    let two = folder(&objects, &[("40000", b"d", folder(&objects, &[("120000", b"x", up), ("120000", b"y", over)]))]);
    assert_eq!(read(&objects, two), Err(Refused::LinkOut { path: "d/y".to_string(), target: "x/..".to_string() }));
    assert_eq!(link(".gitmodules", "a"), Err(Refused::LinkedSettings(".gitmodules".to_string())));
    let tree = Tree::default();
    for target in ["C:\\Windows", "\\\\server\\share", "..\\a", "a\\..\\..\\b"] {
        assert_eq!(tree.leads("a", target, &mut 100, true), Leads::Out, "{target}");
    }
}

/// A Mac and Windows find `D` also by the name `d`. When `D` is a link to its own folder, `d/d/../../secret` lies two folders above the commit.
#[test]
fn a_link_goes_up_only_out_of_a_folder_that_the_commit_spells_so() {
    let bed = Bed::new("tree-spelling");
    let objects = empty(&bed);
    let (file, own) = (blob(&objects, b"x"), blob(&objects, b"."));
    let below = folder(&objects, &[("100644", b"f", file)]);
    let module = id("09723a514ca0a1908283d5c160e6d0596942d8c2");
    let with = |name: &str, target: &str| {
        let link = blob(&objects, target.as_bytes());
        read(&objects, folder(&objects, &[("120000", name.as_bytes(), own), ("40000", b"folder", below), ("160000", b"module", module), ("100644", b"plain", file), ("120000", b"x", link)]))
    };
    // the last three are one name for a Mac: a long s, the sign for Kelvin, a letter with its accent apart
    for (name, target) in [("D", "d/d/../../secret"), ("d", "D/D/../../secret"), ("s", "\u{17f}/.."), ("k", "\u{212a}/.."), ("\u{e4}", "a\u{308}/..")] {
        assert_eq!(with(name, target), Err(Refused::LinkOut { path: "x".to_string(), target: target.to_string() }), "{name}, {target}");
    }
    for target in ["Folder/../plain", "gone/../plain", "plain/../folder", "module/inside/../../plain"] {
        assert!(matches!(with("l", target), Err(Refused::LinkOut { .. })), "{target}");
    }
    for target in ["folder/../plain", "module/../plain", "l/folder/../plain", "l/gone", "Folder/f"] {
        assert!(with("l", target).is_ok(), "{target}");
    }
}

/// The system stops after 32 or 40 links. A program that follows them itself goes on.
#[test]
fn a_long_row_of_links_hides_no_way_out() {
    let bed = Bed::new("tree-row");
    let objects = empty(&bed);
    let below = folder(&objects, &[("100644", b"f", blob(&objects, b"x"))]);
    let row = |target: &str| {
        let links: Vec<(String, Id)> = (0..=MOST_HOPS).map(|n| (format!("l{n}"), blob(&objects, if n == MOST_HOPS { "folder".to_string() } else { format!("l{}", n + 1) }.as_bytes()))).collect();
        let mut entries: Vec<(&str, &[u8], Id)> = links.iter().map(|(name, id)| ("120000", name.as_bytes(), *id)).collect();
        entries.extend([("40000", b"folder".as_slice(), below), ("120000", b"x", blob(&objects, target.as_bytes()))]);
        read(&objects, folder(&objects, &entries))
    };
    for target in ["l0/../../secret", "l0/.git/config"] {
        assert_eq!(row(target), Err(Refused::LinkOut { path: "x".to_string(), target: target.to_string() }));
    }
    assert!(row("l0/f").is_ok());
}

/// Each link here is short, and each leads over a long one: the work grows with both.
#[test]
fn the_links_of_a_commit_are_followed_for_so_many_bytes_and_no_more() {
    let bed = Bed::new("tree-work");
    let objects = empty(&bed);
    let (short, long) = (blob(&objects, b"long"), blob(&objects, "n/".repeat(2_000).as_bytes()));
    let many = |count: usize, links: usize| {
        let names: Vec<String> = (0..count).map(|n| format!("s{n}")).collect();
        let mut entries: Vec<(&str, &[u8], Id)> = names.iter().map(|name| ("120000", name.as_bytes(), short)).collect();
        entries.push(("120000", b"long", long));
        Tree::below(&objects, folder(&objects, &entries), &Limits { links, ..Limits::default() }, false).map(|_| ())
    };
    // each short one takes its 4 bytes and the 4000 of the long one
    assert_eq!(many(10, 44_040), Ok(()));
    assert_eq!(many(10, 44_039), Err(Refused::LinksTooLong(44_039)));
    assert_eq!(many(2_000, Limits::default().links), Err(Refused::LinksTooLong(4 << 20)));
    // a way stops at the first name that the commit does not have, however many follow
    let far = blob(&objects, format!("{}..", "n/".repeat(2_000)).as_bytes());
    assert!(matches!(read(&objects, folder(&objects, &[("120000", b"far", far)])), Err(Refused::LinkOut { .. })));
}

#[test]
fn a_commit_over_a_limit_is_refused() {
    let bed = Bed::new("tree-limits");
    let objects = empty(&bed);
    let (small, large) = (blob(&objects, b"x"), blob(&objects, &[b'x'; 1000]));
    let limits = Limits { entries: 50, depth: 3, list: 1_000, path: 20, file: 900, files: 5, links: 100, time: Duration::from_secs(60) };
    let judge = |top| Tree::below(&objects, top, &limits, false);
    let one = folder(&objects, &[("100644", b"a", small)]);
    let mut deep = one;
    for _ in 0..4 {
        deep = folder(&objects, &[("40000", b"d", deep)]);
    }
    assert_eq!(judge(deep), Err(Refused::TooDeep { path: "d/d/d/d".to_string(), most: 3 }));
    assert_eq!(judge(folder(&objects, &[("100644", b"a", large)])), Err(Refused::TooLarge { path: "a".to_string(), most: 900 }));
    assert!(matches!(judge(folder(&objects, &[("100644", &[b'n'; 21], small)])), Err(Refused::TooLong { .. })));
    // few objects that name each other many times: 10 folders of 10 folders
    let names: Vec<String> = (0..10).map(|n| n.to_string()).collect();
    let ten = |of: Id, mode: &'static str| folder(&objects, &names.iter().map(|name| (mode, name.as_bytes(), of)).collect::<Vec<_>>());
    assert_eq!(judge(ten(small, "100644")), Err(Refused::AllTooLarge(5)));
    let nothing = folder(&objects, &[]);
    assert_eq!(judge(ten(ten(nothing, "40000"), "40000")), Err(Refused::TooMany(50)));
}

#[test]
fn folders_that_are_one_object_count_each_with_its_paths() {
    let bed = Bed::new("tree-list");
    let objects = empty(&bed);
    let one = folder(&objects, &[("120000", b"l", blob(&objects, b"f"))]);
    let top = folder(&objects, &[("40000", b"a", one), ("40000", b"b", one)]);
    let below = |list: usize| Tree::below(&objects, top, &Limits { list, ..Limits::default() }, false).map(|tree| tree.0.len());
    // `a`, `a/l`, `b`, `b/l`, and the target `f` of both links
    assert_eq!(below(10), Ok(2));
    assert_eq!(below(9), Err(Refused::ListTooLarge(9)));
}

#[test]
fn the_time_counts_at_each_folder_each_file_and_each_link() {
    let late = |time: Duration| Err(Refused::TooLate(time));
    let bed = Bed::new("tree-time");
    let objects = empty(&bed);
    let below = |top: Id, time: Duration| Tree::below(&objects, top, &Limits { time, ..Limits::default() }, false).map(|_| ());
    assert_eq!(below(folder(&objects, &[]), Duration::ZERO), late(Duration::ZERO));
    // one folder, and no disk looks up 5000 files in a millisecond
    let file = blob(&objects, b"x");
    let names: Vec<String> = (0..5_000).map(|n| format!("f{n}")).collect();
    let files: Vec<(&str, &[u8], Id)> = names.iter().map(|name| ("100644", name.as_bytes(), file)).collect();
    assert_eq!(below(folder(&objects, &files), Duration::from_millis(1)), late(Duration::from_millis(1)));
    let tree = Tree(BTreeMap::from([("a".to_string(), What::Link("b".to_string()))]));
    assert_eq!(tree.links_stay_inside(100, &|| late(Duration::ZERO), false), late(Duration::ZERO));
}

#[test]
fn a_usual_commit_is_read_with_its_submodules() {
    let bed = Bed::new("tree-usual");
    let from = bed.folder("from");
    let own = "[submodule \"n\"]\n\tpath = lib/n\n\turl = ../n.git\n[submodule \"t\"]\n\tpath = t\n\turl = https://example.org/t\n\tupdate = none\n[submodule \"gone\"]\n\tpath = gone\n\turl = https://example.org/g\n";
    commit(&from, &[("a.txt", "1"), ("b/c", "2"), (".gitmodules", own)]);
    let at = "09723a514ca0a1908283d5c160e6d0596942d8c2";
    for path in ["lib/n", "t", "unnamed"] {
        crate::git_wire::tests::git(&from, &["update-index", "--add", "--cacheinfo", &format!("160000,{at},{path}")], b"");
    }
    crate::git_wire::tests::git(&from, &["commit", "-q", "-m", "b"], b"");
    let head = id(&crate::git_wire::tests::word(&from, &["rev-parse", "HEAD"]));
    let objects = Objects::at(&from.join(".git/objects"), 1 << 20).unwrap();
    let tree = Tree::of(&objects, head, &Limits::default()).unwrap();
    assert_eq!(tree.0.keys().map(String::as_str).collect::<Vec<_>>(), [".gitmodules", "a.txt", "b/c", "lib/n", "t", "unnamed"]);
    let here = Address::read("https://github.com/o/r").unwrap();
    let found = modules(&objects, &tree, &here).unwrap();
    assert_eq!(found, [Module { path: "lib/n".to_string(), address: Address::read("https://github.com/o/n.git").unwrap(), commit: id(at) }]);
}
