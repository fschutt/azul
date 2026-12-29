use std::time::Instant;

use super::*;
use crate::{
    hostile::{self, touch, write, Bed},
    place::NoPlace,
};

/// Enough time for a loaded machine.
const LONG: Limits = Limits { files: 150_000, time: Duration::from_secs(60), listed: 20_000, commits: 1_000 };

fn open(at: &Path) -> Repository {
    Repository::around(at).unwrap_or_else(|why| panic!("{}: {why}", at.display()))
}

fn changes(at: &Path) -> Changes {
    open(at).changes(&LONG, New::ByFolder, Renames::Found).unwrap_or_else(|why| panic!("{}: {why}", at.display()))
}

/// The changes as `git status` prints them.
fn theirs(bed: &Bed, top: &Path) -> Vec<Change> {
    let text = bed.git(top, &["--no-optional-locks", "status", "--porcelain", "-z", "--untracked-files=normal"]);
    let mut parts = text.split('\0').filter(|part| !part.is_empty());
    let mut list = Vec::new();
    while let Some(part) = parts.next() {
        let (signs, path) = (&part[..2], part[3..].to_string());
        if signs == "??" {
            list.push(Change { path, between: Between::IndexAndFiles, how: How::New });
            continue;
        }
        let from = signs.starts_with('R').then(|| parts.next().expect("the old name").to_string());
        for (sign, between) in signs.chars().zip([Between::CommitAndIndex, Between::IndexAndFiles]) {
            let how = match (sign, &from) {
                (' ', _) => continue,
                ('A', _) => How::Added,
                ('M', _) => How::Modified,
                ('D', _) => How::Deleted,
                ('T', _) => How::OtherKind,
                ('R', Some(from)) => How::Renamed { from: from.clone() },
                other => panic!("{other:?} in {part}"),
            };
            list.push(Change { path: path.clone(), between, how });
        }
    }
    list.sort_by(|a, b| ((a.how == How::New), &a.path, a.between).cmp(&((b.how == How::New), &b.path, b.between)));
    list
}

/// Every name below a folder with its size and time.
fn listing(folder: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let mut all = Vec::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(folder) = open.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                open.push(entry.path());
            }
            all.push((entry.path(), meta.len(), meta.modified().unwrap()));
        }
    }
    all.sort();
    all
}

#[cfg(unix)]
#[test]
fn a_look_starts_no_program_that_the_repository_names() {
    let bed = Bed::new();
    for act in hostile::repositories(&bed) {
        assert!(act.springs(), "{}: git itself starts no program, so this proves little", act.name);
        match Repository::around(&act.folder) {
            Ok(repository) => {
                // the answer may be an error, for the one without all its objects
                let _ = repository.changes(&LONG, New::ByFolder, Renames::Found);
                let _ = repository.tips(&LONG);
                if let Some(commit) = repository.head.commit() {
                    let _ = repository.differing(None, commit, &LONG);
                }
            }
            Err(why) => assert!(["another name", "files in itself"].contains(&act.name) && matches!(why, NoPlace::None(_)), "{}: {why}", act.name),
        }
        assert!(!act.started(), "{}", act.name);
        // also when the person says that it is a repository
        act.set();
        if let Ok(repository) = Repository::named(&act.folder) {
            assert_eq!(repository.changes(&LONG, New::ByFolder, Renames::Found), Err(NotKnown::NoFiles), "{}", act.name);
            let _ = repository.tips(&LONG);
        }
        assert!(!act.started(), "{}", act.name);
    }
}

/// Why this crate exists: gix, opened in the usual way, starts what the settings of a folder name. `true`: the program ran.
#[cfg(unix)]
#[test]
fn gix_starts_the_programs_when_it_opens_the_folder_itself() {
    let look = |repository: gix::Repository| {
        let items = repository.status(gix::progress::Discard).map_err(failed)?.into_iter(Vec::<BString>::new()).map_err(failed)?;
        items.map(|item| item.map(drop).map_err(failed)).collect::<Result<Vec<()>, NotKnown>>()
    };
    let bed = Bed::new();
    let mut found = Vec::new();
    for act in hostile::repositories(&bed) {
        act.set();
        let _ = gix::discover(&act.folder).map_err(failed).and_then(look);
        let usual = act.started();
        act.set();
        // `isolated` leaves out the settings of the person and of the machine, and not those of the folder
        let _ = gix::open_opts(&act.folder, gix::open::Options::isolated()).map_err(failed).and_then(look);
        found.push((act.name, usual, act.started()));
    }
    let want = [
        ("clean", true, true), ("process", true, true), ("attributes", true, true), ("include", true, false), ("fsmonitor", false, false), ("lazy", false, false), ("another name", true, true), ("files in itself", true, true),
        ("submodule", true, true),
    ];
    assert_eq!(found, want);
}

#[test]
fn the_changes_are_those_of_git_status() {
    let bed = Bed::new();
    let long = "a line of the text that a rename keeps\n".repeat(20);
    let files = [
        ("same", "same\n"), ("staged", "one\n"), ("both", "one\n"), ("written", "one\n"), ("gone", "one\n"), ("taken", "one\n"), ("old name", long.as_str()), ("deep/in/a", "one\n"), ("deep/in/b", "one\n"),
        (".gitignore", "*.log\nout/\n!keep.log\n"), ("size", "123\n"), ("ünï", "one\n"),
    ];
    let top = bed.repository("shop", &files);
    assert_eq!(changes(&top), Changes::default());
    write(&top, "staged", "two\n");
    write(&top, "both", "two\n");
    write(&top, "added", "new\n");
    fs::rename(top.join("old name"), top.join("new name")).unwrap();
    fs::remove_file(top.join("taken")).unwrap();
    bed.git(&top, &["add", "-A"]);
    write(&top, "both", "three\n");
    write(&top, "written", "two\n");
    write(&top, "size", "124\n");
    touch(&top.join("size"));
    // another time and the same text
    touch(&top.join("same"));
    fs::remove_file(top.join("gone")).unwrap();
    for (name, text) in [("fresh", ""), ("notes/a", ""), ("notes/b/c", ""), ("deep/new", ""), ("x.log", ""), ("keep.log", ""), ("out/a", ""), ("deep/out/a", "")] {
        write(&top, name, text);
    }
    fs::create_dir(top.join("empty")).unwrap();
    let ours = changes(&top);
    assert_eq!(ours.list, theirs(&bed, &top));
    // staged, both, added, new name, taken, written, size, gone
    assert_eq!((ours.known, ours.new, ours.more), (8, 4, 0));

    let known = open(&top).changes(&LONG, New::LeftOut, Renames::AsTwo).unwrap();
    // the rename counts as two
    assert_eq!((known.known, known.new), (9, 0));
    let few = open(&top).changes(&Limits { listed: 3, ..LONG }, New::ByFolder, Renames::Found).unwrap();
    assert_eq!((few.list.len(), few.list.len() + few.more, few.known), (3, ours.list.len(), 8));
}

#[cfg(unix)]
#[test]
fn rights_and_links_are_changes_as_for_git() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let bed = Bed::new();
    let top = bed.repository("shop", &[("run", ""), ("becomes-link", "a"), ("target", "")]);
    symlink("target", top.join("link")).unwrap();
    symlink("target", top.join("moved")).unwrap();
    bed.git(&top, &["add", "-A"]);
    bed.git(&top, &["commit", "-q", "-m", "links"]);
    fs::set_permissions(top.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(top.join("becomes-link")).unwrap();
    symlink("target", top.join("becomes-link")).unwrap();
    fs::remove_file(top.join("moved")).unwrap();
    symlink("elsewhere", top.join("moved")).unwrap();
    assert_eq!(changes(&top).list, theirs(&bed, &top));
    assert_eq!(changes(&top).known, 3);
    // a disk that keeps no rights
    bed.git(&top, &["config", "core.filemode", "false"]);
    assert_eq!(changes(&top).list, theirs(&bed, &top));
    assert_eq!(changes(&top).known, 2);
}

#[test]
fn the_ends_of_lines_count_as_the_settings_say() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "one\ntwo\n"), ("b.bin", "one\ntwo\n"), (".gitattributes", "*.bin -text\n")]);
    bed.git(&top, &["config", "core.autocrlf", "true"]);
    // git writes the file with the ends of Windows now
    fs::remove_file(top.join("a")).unwrap();
    bed.git(&top, &["checkout", "-q", "--", "a"]);
    assert_eq!(fs::read(top.join("a")).unwrap(), b"one\r\ntwo\r\n");
    touch(&top.join("a"));
    assert_eq!(changes(&top), Changes::default());
    write(&top, "b.bin", "one\r\ntwo\r\n");
    assert_eq!(changes(&top).list, theirs(&bed, &top));
    assert_eq!(changes(&top).known, 1);
}

#[test]
fn a_file_that_both_sides_changed_is_a_conflict() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "one\n")]);
    bed.git(&top, &["checkout", "-q", "-b", "other"]);
    write(&top, "a", "two\n");
    bed.git(&top, &["commit", "-q", "-a", "-m", "two"]);
    bed.git(&top, &["checkout", "-q", "main"]);
    write(&top, "a", "three\n");
    bed.git(&top, &["commit", "-q", "-a", "-m", "three"]);
    let merge = std::process::Command::new("git").arg("-C").arg(&top).args(["-c", "user.name=a", "-c", "user.email=a@example.org", "merge", "-q", "other"]).output().unwrap();
    assert!(!merge.status.success());
    let ours = changes(&top);
    assert!(ours.list.iter().any(|change| change.path == "a" && change.how == How::Conflict), "{ours:?}");
    assert_eq!(ours.known, 1);
}

#[test]
fn a_look_writes_only_in_our_folder() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "one\n"), ("b", "")]);
    touch(&top.join("a"));
    write(&top, "b", "two");
    let before = listing(&top);
    let repository = open(&top);
    assert_eq!(repository.changes(&LONG, New::ByFolder, Renames::Found).unwrap().known, 1);
    repository.tips(&LONG).unwrap();
    assert_eq!(listing(&top), before);
}

#[test]
fn a_worktree_a_submodule_and_a_short_history_are_looked_at() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "one\n")]);
    bed.git(&top, &["commit", "-q", "--allow-empty", "-m", "second"]);
    bed.git(&top, &["worktree", "add", "-q", "../second"]);
    let second = bed.path().join("second");
    write(&second, "b", "");
    write(&second, "a", "two\n");
    assert_eq!(changes(&second).list, theirs(&bed, &second));
    assert_eq!(changes(&top), Changes::default());

    let from = format!("file://{}", top.display());
    bed.git(&bed.path(), &["clone", "-q", "--depth", "1", &from, "short"]);
    let short = bed.path().join("short");
    write(&short, "a", "two\n");
    assert_eq!(changes(&short).list, theirs(&bed, &short));
    assert_eq!(open(&short).tips(&LONG).unwrap().len(), 1);

    // the objects stay in the other repository
    bed.git(&bed.path(), &["clone", "-q", "--shared", "shop", "shared"]);
    let shared = bed.path().join("shared");
    write(&shared, "a", "two\n");
    assert_eq!(changes(&shared).list, theirs(&bed, &shared));

    bed.git(&short, &["reset", "-q", "--hard"]);
    bed.git(&short, &["submodule", "--quiet", "add", "../shop", "part"]);
    bed.git(&short, &["commit", "-q", "-m", "part"]);
    // what is in the submodule is a matter of the submodule
    write(&short, "part/a", "two\n");
    assert_eq!(changes(&short), Changes::default());
    assert_eq!(changes(&short.join("part")).known, 1);
}

#[test]
fn an_index_in_parts_is_read() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "one\n"), ("b", "one\n")]);
    bed.git(&top, &["update-index", "--split-index"]);
    write(&top, "c", "");
    bed.git(&top, &["add", "c"]);
    write(&top, "a", "two\n");
    assert_eq!(changes(&top).list, theirs(&bed, &top));
}

#[test]
fn the_branches_have_the_times_of_git() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&top, &["branch", "old"]);
    bed.git(&top, &["-c", "user.name=b", "commit", "-q", "--allow-empty", "-m", "second", "--date=1800000000 +0000"]);
    let ours: Vec<String> = open(&top).tips(&LONG).unwrap().into_iter().map(|tip| format!("{} {}", tip.name, tip.time)).collect();
    assert_eq!(ours.join("\n"), bed.git(&top, &["for-each-ref", "--format=%(refname:short) %(committerdate:unix)", "refs/heads"]));
}

#[test]
fn two_branches_are_as_far_apart_as_git_counts() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&top, &["checkout", "-q", "-b", "side"]);
    for text in ["1", "2", "3"] {
        write(&top, text, "");
        bed.git(&top, &["add", "-A"]);
        bed.git(&top, &["commit", "-q", "-m", text]);
    }
    bed.git(&top, &["checkout", "-q", "main"]);
    bed.git(&top, &["commit", "-q", "--allow-empty", "-m", "x"]);
    bed.git(&top, &["merge", "-q", "--no-edit", "side~1"]);
    let repository = open(&top);
    let (main, side) = (repository.branch("main").unwrap(), repository.branch("side").unwrap());
    let apart = repository.apart(main, side, &LONG).unwrap();
    assert_eq!(format!("{}\t{}", apart.ahead, apart.behind), bed.git(&top, &["rev-list", "--left-right", "--count", "main...side"]));
    assert!(!apart.capped);
    assert_eq!(repository.apart(main, main, &LONG).unwrap(), Apart { ahead: 0, behind: 0, capped: false });
    assert!(repository.apart(main, side, &Limits { commits: 1, ..LONG }).unwrap().capped);

    let names = bed.git(&top, &["diff", "--name-only", "main", "side"]);
    assert_eq!(repository.differing(Some(main), side, &LONG).unwrap().into_iter().collect::<Vec<_>>(), names.lines().collect::<Vec<_>>());
    assert_eq!(repository.differing(None, side, &LONG).unwrap().len(), 4);
}

#[test]
fn a_look_has_limits() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", ""), ("b", ""), ("c", "")]);
    let look = |limits| open(&top).changes(&limits, New::ByFolder, Renames::Found);
    assert_eq!(look(Limits { files: 2, ..LONG }), Err(NotKnown::TooManyFiles(3)));
    assert_eq!(look(Limits { time: Duration::ZERO, ..LONG }), Err(NotKnown::OutOfTime));
    assert!(look(Limits { files: 3, ..LONG }).is_ok());
}

#[test]
fn a_repository_with_other_names_for_its_objects_says_so() {
    let bed = Bed::new();
    let top = bed.folder("shop");
    bed.git(&top, &["init", "-q", "--object-format=sha256"]);
    assert_eq!(open(&top).changes(&LONG, New::ByFolder, Renames::Found), Err(NotKnown::Sha256));
}

#[cfg(unix)]
#[test]
fn a_pipe_in_the_checkout_keeps_nobody_waiting() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    assert!(std::process::Command::new("mkfifo").arg(top.join(".gitignore")).status().unwrap().success());
    let start = Instant::now();
    let _ = open(&top).changes(&Limits { time: Duration::from_secs(2), ..LONG }, New::ByFolder, Renames::Found);
    assert!(start.elapsed() < Duration::from_secs(30), "{:?}", start.elapsed());
}

#[cfg(unix)]
#[test]
fn a_link_among_the_objects_is_refused() {
    use std::os::unix::fs::symlink;
    let bed = Bed::new();
    let private = bed.repository("private", &[("secret", "text")]);
    for name in ["zz", "pack", "info"] {
        let top = bed.repository(&format!("with-{name}"), &[("a", "")]);
        let place = top.join(".git/objects").join(name);
        // pack and info are there and empty
        let _ = fs::remove_dir(&place);
        symlink(private.join(".git/objects"), &place).unwrap();
        assert_eq!(open(&top).changes(&LONG, New::ByFolder, Renames::Found), Err(NotKnown::Fault(Fault::Link(place))), "{name}");
    }
}

#[test]
fn folders_of_objects_that_lead_to_one_another_come_to_an_end() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    write(&top, ".git/objects/info/alternates", "../../.git/objects\n");
    assert!(matches!(open(&top).changes(&LONG, New::ByFolder, Renames::Found), Err(NotKnown::Fault(Fault::TooMany { .. }))));
    write(&top, ".git/objects/info/alternates", "\"/quoted\"\n");
    assert!(matches!(open(&top).changes(&LONG, New::ByFolder, Renames::Found), Err(NotKnown::ObjectsElsewhere(_))));
}

/// Every setting that is not on the list stays out, whatever it is.
#[test]
fn only_the_settings_on_the_list_reach_gix() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    let text = "[core]\n\tfilemode = false\n\tautocrlf = \"input\"\n\teol = \"lf; x\"\n\tfsmonitor = /x\n\tworktree = /\n\thooksPath = /x\n\tsshCommand = /x\n\texcludesFile = /x\n\tattributesFile = /x\n\tsymlinks\n\
                [filter \"x\"]\n\tclean = /x\n\tprocess = /x\n[diff]\n\texternal = /x\n[include]\n\tpath = /x\n[extensions]\n\tpartialClone = origin\n[remote \"origin\"]\n\turl = x\n\tpromisor = true\n[credential]\n\thelper = /x\n";
    write(&top, ".git/config", text);
    let own = open(&top).told(&Settings::read("[core]\n\teol = crlf\n\tfsmonitor = /y\n[filter \"y\"]\n\tclean = /y\n").unwrap());
    let told: Vec<String> = own.0.iter().map(|one| format!("{}.{}={}", one.section, one.name, one.value.as_deref().unwrap_or(""))).collect();
    // the word of the repository for `eol` is none, so that of the person counts
    assert_eq!(told, ["core.repositoryformatversion=0", "core.bare=false", "core.filemode=false", "core.symlinks=true", "core.autocrlf=input", "core.eol=crlf"]);
}
