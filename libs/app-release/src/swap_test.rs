//! The swap, stopped before each of its steps, in each of the three ways.
//!
//! `Dying` does the first `left` steps and then nothing any more, as a process that was killed: also the steps that would tidy up fail. What is on
//! the disk then is what the next start finds.

use std::cell::Cell;

use azul_storage::testing::TempDir;

use super::*;
use crate::testkit::texts;

/// The three ways of a system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum System {
    /// Two folders change places in one step.
    Exchange,
    /// A folder is renamed, then the other one.
    Rename,
    /// A folder with a running program cannot be renamed.
    Files,
}

const SYSTEMS: [System; 3] = [System::Exchange, System::Rename, System::Files];

/// The disk of a system, and a process that dies after `left` steps.
struct Dying {
    system: System,
    left: Cell<usize>,
    /// A path that cannot be renamed: another program has it open.
    held: Option<&'static str>,
}

// The steps of this disk are not synced: there are thousands of them, and no test cuts the power.

impl Dying {
    fn after(system: System, left: usize) -> Dying {
        Dying {
            system,
            left: Cell::new(left),
            held: None,
        }
    }

    fn alive(system: System) -> Dying {
        Dying::after(system, usize::MAX)
    }

    fn holding(system: System, name: &'static str) -> Dying {
        Dying {
            held: Some(name),
            ..Dying::alive(system)
        }
    }

    fn step(&self) -> io::Result<()> {
        match self.left.get() {
            0 => Err(io::Error::other("the process is dead")),
            left => {
                self.left.set(left.saturating_sub(1));
                Ok(())
            }
        }
    }

    fn died(&self) -> bool {
        self.left.get() == 0
    }
}

impl Hands for Dying {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.step()?;
        let is_version = |path: &Path| path.join(ID).is_file();
        if self.system == System::Files && from.ends_with("current") && is_version(from) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if self.held.is_some_and(|held| from.ends_with(held)) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        assert!(
            from.is_file() || !to.exists(),
            "a folder is renamed onto one that is there: {} to {}",
            from.display(),
            to.display()
        );
        std::fs::rename(from, to)
    }

    fn exchange(&self, a: &Path, b: &Path) -> io::Result<bool> {
        if self.system != System::Exchange {
            return Ok(false);
        }
        self.step()?;
        // What the real call does in one step, for a system that does not have it.
        if !Disk.exchange(a, b)? {
            let aside = a.with_file_name("exchange");
            std::fs::rename(a, &aside)?;
            std::fs::rename(b, a)?;
            std::fs::rename(&aside, b)?;
        }
        Ok(true)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        if self.left.get() == 1 && path.is_dir() {
            // a removal that was cut off half way: one file is gone
            if let Some(first) = files_below(path)?.first() {
                Disk.remove(&path.join(first))?;
            }
        }
        self.step()?;
        if self.left.get() == 0 {
            return Err(io::Error::other("the process is dead"));
        }
        Disk.remove(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.step()?;
        std::fs::write(path, bytes)
    }

    fn sync(&self, _: &Path) {}

    fn make_folder(&self, path: &Path) -> io::Result<()> {
        self.step()?;
        Disk.make_folder(path)
    }

    fn moves_files(&self) -> bool {
        self.system == System::Files
    }
}

/// Lays out version `version`: a program, a file in a folder, and one that only this version has.
fn version(version: &'static str) -> impl FnMut(&Path) -> Result<(), Refusal> {
    move |into| {
        std::fs::create_dir_all(into.join("share/lang")).unwrap();
        std::fs::write(into.join("AzWriter"), format!("program {version}")).unwrap();
        std::fs::write(into.join("share/lang/de.txt"), format!("words {version}")).unwrap();
        std::fs::write(into.join(format!("share/only-{version}")), version).unwrap();
        Ok(())
    }
}

/// The version in `folder` when it is whole: every file is of one version and none is missing.
fn whole(folder: &Path) -> Option<String> {
    let mut found = texts(folder);
    found.remove(ID)?;
    found.remove("release.json");
    found.remove(files::FILE);
    let version = found.get("AzWriter")?.strip_prefix("program ")?.to_string();
    let wanted = [
        ("AzWriter".to_string(), format!("program {version}")),
        ("share/lang/de.txt".to_string(), format!("words {version}")),
        (format!("share/only-{version}"), version.clone()),
    ];
    (found == wanted.into_iter().collect()).then_some(version)
}

fn app(what: &str) -> (TempDir, Folders) {
    let dir = TempDir::new(what);
    let folders = Folders::new(&dir.path().join("azwriter"));
    (dir, folders)
}

/// Only what belongs there is in the app's folder.
fn is_tidy(at: &Folders) {
    let mut names: Vec<String> = std::fs::read_dir(at.root())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.retain(|name| name != "current" && name != "prev");
    assert!(names.is_empty(), "left over: {names:?}");
}

#[test]
fn a_version_is_installed_updated_and_taken_back_in_every_way() {
    for system in SYSTEMS {
        let (_dir, at) = app("swap-way");
        let hands = Dying::alive(system);
        assert_eq!(back(&hands, &at).unwrap_err().why, Why::NoPrevious);
        put(&hands, &at, &mut version("1")).unwrap();
        assert_eq!(
            (whole(&at.current()), whole(&at.prev())),
            (Some("1".into()), None),
            "{system:?}"
        );
        put(&hands, &at, &mut version("2")).unwrap();
        assert_eq!(
            (whole(&at.current()), whole(&at.prev())),
            (Some("2".into()), Some("1".into())),
            "{system:?}"
        );
        put(&hands, &at, &mut version("3")).unwrap();
        assert_eq!(
            (whole(&at.current()), whole(&at.prev())),
            (Some("3".into()), Some("2".into())),
            "{system:?}: one version is kept"
        );
        is_tidy(&at);
        back(&hands, &at).unwrap();
        assert_eq!(whole(&at.current()), Some("2".into()), "{system:?}");
        assert!(!at.prev().exists(), "{system:?}: nothing to go forward to");
        is_tidy(&at);
        assert_eq!(back(&hands, &at).unwrap_err().why, Why::NoPrevious);
        assert_eq!(settle(&hands, &at), Ok(Settled::Nothing));
        assert_eq!(whole(&at.current()), Some("2".into()));
    }
}

/// The real disk of this system.
#[test]
fn the_real_disk_takes_the_best_way() {
    let (_dir, at) = app("swap-real");
    for v in ["1", "2", "3"] {
        put(&Disk, &at, &mut version(v)).unwrap();
        assert_eq!(whole(&at.current()).as_deref(), Some(v));
    }
    back(&Disk, &at).unwrap();
    assert_eq!(whole(&at.current()), Some("2".into()));
    is_tidy(&at);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let (a, b) = (at.root().join("a"), at.root().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("one"), "1").unwrap();
        if Disk.exchange(&a, &b).unwrap() {
            assert!(b.join("one").is_file() && !a.join("one").exists());
        } else {
            eprintln!("the disk of the tests does not exchange folders");
        }
    }
}

/// What an update and a revert start from, and what may be in place after they stopped.
struct Case {
    what: &'static str,
    /// The versions that are installed one after the other before.
    before: &'static [&'static str],
    act: fn(&dyn Hands, &Folders) -> Result<(), Refusal>,
    /// The version in place when it is undone (`None`: there was none), and when it is done.
    old: Option<&'static str>,
    new: &'static str,
    /// The version to go back to when it is done.
    kept: Option<&'static str>,
}

const CASES: [Case; 5] = [
    Case {
        what: "the first install",
        before: &[],
        act: |hands, at| put(hands, at, &mut version("9")),
        old: None,
        new: "9",
        kept: None,
    },
    Case {
        what: "the first update",
        before: &["1"],
        act: |hands, at| put(hands, at, &mut version("9")),
        old: Some("1"),
        new: "9",
        kept: Some("1"),
    },
    Case {
        what: "an update",
        before: &["1", "2"],
        act: |hands, at| put(hands, at, &mut version("9")),
        old: Some("2"),
        new: "9",
        kept: Some("2"),
    },
    Case {
        what: "a revert",
        before: &["1", "2"],
        act: back,
        old: Some("2"),
        new: "1",
        kept: None,
    },
    Case {
        what: "an update of a version that never worked",
        before: &["1", "2"],
        act: |hands, at| put_over(hands, at, Installed::Goes, &mut version("9")),
        old: Some("2"),
        new: "9",
        kept: Some("1"),
    },
];

#[test]
fn a_version_that_never_worked_is_not_the_one_to_go_back_to() {
    for system in SYSTEMS {
        let (_dir, at) = app("swap-never-worked");
        let hands = Dying::alive(system);
        let goes =
            |v: &'static str| put_over(&hands, &at, Installed::Goes, &mut version(v)).unwrap();
        let there = || (whole(&at.current()), whole(&at.prev()));
        put(&hands, &at, &mut version("1")).unwrap();
        // the only one that there is stays
        goes("2");
        assert_eq!(there(), (Some("2".into()), Some("1".into())), "{system:?}");
        goes("3");
        assert_eq!(there(), (Some("3".into()), Some("1".into())), "{system:?}");
        is_tidy(&at);
        back(&hands, &at).unwrap();
        assert_eq!(there(), (Some("1".into()), None), "{system:?}");
    }
}

/// Stops `case` after each number of steps. `after` gets the folder as the dead process left it.
fn at_every_step(case: &Case, system: System, after: &mut dyn FnMut(usize, &Folders)) -> usize {
    for steps in 0.. {
        let (_dir, at) = app("swap-dies");
        for v in case.before {
            put(&Dying::alive(system), &at, &mut version(v)).unwrap();
        }
        let hands = Dying::after(system, steps);
        let ended = (case.act)(&hands, &at);
        if !hands.died() {
            ended.unwrap();
            return steps;
        }
        after(steps, &at);
        assert!(steps < 200, "{} does not end", case.what);
    }
    unreachable!()
}

/// After the next start one whole version is in place, it is the old one or the new one, and everything works again.
fn is_repaired(what: &str, case: &Case, system: System, at: &Folders) {
    let hands = Dying::alive(system);
    settle(&hands, at).unwrap_or_else(|e| panic!("{what}: {e}"));
    let version_now = whole(&at.current());
    assert_eq!(
        version_now.is_some(),
        at.current().exists(),
        "{what}: a version in pieces"
    );
    assert!(
        version_now.as_deref() == case.old || version_now.as_deref() == Some(case.new),
        "{what}: {version_now:?} is in place"
    );
    if at.root().exists() {
        is_tidy(at);
    }
    if version_now.as_deref() == Some(case.new) && case.new == "9" {
        assert_eq!(
            whole(&at.prev()).as_deref(),
            case.kept,
            "{what}: the version to go back to"
        );
    }
    if version_now.as_deref() == case.old && case.before.len() == 2 {
        assert_eq!(
            whole(&at.prev()),
            Some("1".into()),
            "{what}: the version from before is still kept"
        );
    }
    // It goes on from there.
    put(&hands, at, &mut version("10")).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(
        (whole(&at.current()), whole(&at.prev())),
        (Some("10".into()), version_now),
        "{what}"
    );
}

#[test]
fn a_process_that_dies_at_any_step_leaves_a_version_that_comes_back() {
    let mut stops = 0;
    for case in &CASES {
        for system in SYSTEMS {
            stops += at_every_step(case, system, &mut |steps, at| {
                let what = format!("{} ({system:?}) after {steps} steps", case.what);
                is_repaired(&what, case, system, at);
            });
        }
    }
    assert!(stops > 60, "only {stops} places to stop");
}

/// Where folders change places in one step there is no moment without a whole version, not even before the next start.
#[test]
fn with_the_exchange_a_whole_version_is_in_place_at_every_moment() {
    for case in &CASES[1..] {
        at_every_step(case, System::Exchange, &mut |steps, at| {
            let now = whole(&at.current());
            assert!(
                now.is_some() && (now.as_deref() == case.old || now.as_deref() == Some(case.new)),
                "{} after {steps} steps: {now:?}",
                case.what
            );
        });
    }
}

/// The repair is killed as well, at every one of its steps, and the repair after it is not.
#[test]
fn a_repair_that_dies_is_repaired() {
    for case in &CASES {
        for system in SYSTEMS {
            let steps = at_every_step(case, system, &mut |_, _| {});
            for first in 0..steps {
                for second in 0.. {
                    let (_dir, at) = app("swap-dies-twice");
                    for v in case.before {
                        put(&Dying::alive(system), &at, &mut version(v)).unwrap();
                    }
                    let _ = (case.act)(&Dying::after(system, first), &at);
                    let repair = Dying::after(system, second);
                    let _ = settle(&repair, &at);
                    is_repaired(
                        &format!(
                            "{} ({system:?}) after {first} and {second} steps",
                            case.what
                        ),
                        case,
                        system,
                        &at,
                    );
                    if !repair.died() {
                        break;
                    }
                }
            }
        }
    }
}

#[test]
fn a_file_that_another_program_holds_leaves_the_installed_version() {
    for (system, held) in [
        (System::Rename, "current"),
        (System::Files, "current/AzWriter"),
        (System::Files, "current/share/lang/de.txt"),
        // the new files: the first, one in the middle, and the last one
        (System::Files, "next/AzWriter"),
        (System::Files, "next/share/only-9"),
        (System::Files, "next/version.id"),
    ] {
        let (_dir, at) = app("swap-held");
        for v in ["1", "2"] {
            put(&Dying::alive(System::Rename), &at, &mut version(v)).unwrap();
        }
        let refused = put(&Dying::holding(system, held), &at, &mut version("9")).unwrap_err();
        assert_eq!(refused.why, Why::InUse, "{refused}");
        settle(&Dying::alive(system), &at).unwrap();
        assert_eq!(
            (whole(&at.current()), whole(&at.prev())),
            (Some("2".into()), Some("1".into())),
            "{system:?} {held}"
        );
        put(&Dying::alive(system), &at, &mut version("9")).unwrap();
        assert_eq!(whole(&at.current()), Some("9".into()));
    }
}

#[test]
fn a_layout_that_fails_changes_nothing() {
    let (_dir, at) = app("swap-layout");
    put(&Disk, &at, &mut version("1")).unwrap();
    let refused = put(&Disk, &at, &mut |into| {
        version("9")(into)?;
        refuse(Why::DiskFull, "no space")
    });
    assert_eq!(refused.unwrap_err().why, Why::DiskFull);
    assert_eq!(whole(&at.current()), Some("1".into()));
    is_tidy(&at);
}

/// A folder of an earlier manager has no words, and a file `change` can hold anything.
#[test]
fn versions_without_a_word_and_a_change_that_is_none_are_no_trouble() {
    let (_dir, at) = app("swap-old");
    for (folder, v) in [(at.current(), "1"), (at.prev(), "0")] {
        version(v)(&folder).unwrap();
        std::fs::write(folder.join("release.json"), "{}").unwrap();
    }
    put(&Disk, &at, &mut version("2")).unwrap();
    assert_eq!(
        (whole(&at.current()), whole(&at.prev())),
        (Some("2".into()), Some("1".into()))
    );
    for text in [
        "",
        "junk",
        "azlin-app-change 2\nnew\n",
        "azlin-app-change 1\nway up\nto a\nfrom b\nout-of next\n",
    ] {
        std::fs::create_dir_all(at.work()).unwrap();
        std::fs::write(at.change(), text).unwrap();
        settle(&Disk, &at).unwrap();
        assert_eq!(
            (whole(&at.current()), whole(&at.prev())),
            (Some("2".into()), Some("1".into())),
            "{text:?}"
        );
        is_tidy(&at);
    }
    // moved aside and never moved back
    std::fs::create_dir_all(at.work()).unwrap();
    std::fs::rename(at.current(), at.replaced()).unwrap();
    settle(&Disk, &at).unwrap();
    assert_eq!(whole(&at.current()), Some("2".into()));
}

#[test]
fn one_at_a_time() {
    let dir = TempDir::new("swap-lock");
    let path = dir.path().join("apps/.updates/azwriter.lock");
    let first = Lock::take(&path).unwrap();
    assert_eq!(Lock::take(&path).map(|_| ()).unwrap_err().why, Why::Busy);
    Lock::take(&dir.path().join("apps/.updates/azmail.lock")).expect("another app");
    drop(first);
    Lock::take(&path).unwrap();
}

/// A program that is being started has the open files of this one for a moment, so the lock too.
#[test]
fn a_lock_that_is_let_go_in_a_moment_is_waited_for() {
    let dir = TempDir::new("swap-lock-moment");
    let path = dir.path().join("azwriter.lock");
    let first = Lock::take(&path).unwrap();
    let inherited = first._file.try_clone().unwrap();
    drop(first);
    std::thread::scope(|threads| {
        threads.spawn(move || {
            std::thread::sleep(super::PATIENCE / 5);
            drop(inherited);
        });
        Lock::take(&path).unwrap();
    });
}

/// The folder of an app can be one that a person had before, with any names in it.
#[test]
fn a_persons_own_folders_are_left_alone() {
    let (_dir, at) = app("swap-own");
    for name in ["2025", "old", "next", "replaced", "kept"] {
        std::fs::create_dir_all(at.root().join(name)).unwrap();
        std::fs::write(at.root().join(name).join("letter.txt"), name).unwrap();
    }
    std::fs::write(at.root().join("change"), "my notes").unwrap();
    let mine = texts(at.root());
    assert_eq!(settle(&Disk, &at), Ok(Settled::Nothing));
    remove_all(&Disk, &at).unwrap();
    assert_eq!(texts(at.root()), mine, "nothing of ours was there");
    put(&Disk, &at, &mut version("1")).unwrap();
    put(&Disk, &at, &mut version("2")).unwrap();
    back(&Disk, &at).unwrap();
    remove_all(&Disk, &at).unwrap();
    assert_eq!(
        texts(at.root()),
        mine,
        "installed, updated, taken back and removed"
    );
    // folders with the names of the versions
    for name in ["prev", "current"] {
        std::fs::create_dir_all(at.root().join(name)).unwrap();
        std::fs::write(at.root().join(name).join("letter.txt"), name).unwrap();
        let before = texts(at.root());
        let refused = put(&Disk, &at, &mut version("1")).unwrap_err();
        assert_eq!(refused.why, Why::NotWritable, "{refused}");
        assert_eq!(back(&Disk, &at).unwrap_err().why, Why::NoPrevious);
        remove_all(&Disk, &at).unwrap();
        assert_eq!(texts(at.root()), before);
    }
}

/// Lays out a version with its record, as azlin-appkit does.
fn recorded(v: &'static str) -> impl FnMut(&Path) -> Result<(), Refusal> {
    move |into| {
        version(v)(into)?;
        let entries: Vec<files::Entry> = texts(into)
            .into_keys()
            .map(|path| files::Entry {
                sha384: files::sha384_of_file(&into.join(&path)).unwrap().0,
                path,
                runs: false,
            })
            .collect();
        std::fs::write(into.join(files::FILE), files::record(&entries)).unwrap();
        Ok(())
    }
}

/// A file that a person put beside the program goes with no version.
#[test]
fn files_of_a_person_outlive_the_version_they_were_put_into() {
    for system in SYSTEMS {
        let (_dir, at) = app("swap-strangers");
        let hands = Dying::alive(system);
        let mine = |n: u8| {
            std::fs::create_dir_all(at.current().join("share")).unwrap();
            std::fs::write(at.current().join("share/My letter.txt"), [n]).unwrap();
            std::fs::write(at.current().join(".DS_Store"), "x").unwrap();
        };
        put(&hands, &at, &mut recorded("1")).unwrap();
        mine(1);
        put(&hands, &at, &mut recorded("2")).unwrap();
        mine(2);
        put(&hands, &at, &mut recorded("3")).unwrap();
        assert_eq!(
            texts(&at.kept())["share/My letter.txt"],
            "\u{1}",
            "{system:?}"
        );
        mine(3);
        back(&hands, &at).unwrap();
        // the app was closed
        remove_all(&Dying::alive(System::Rename), &at).unwrap();
        let kept: Vec<(String, String)> = texts(at.root()).into_iter().collect();
        let names = ["", " 2", " 3"].map(|n| format!("kept/share/My letter.txt{n}"));
        assert_eq!(kept.len(), 3, "{system:?}: {kept:?}");
        assert!(
            kept.iter().all(|(name, _)| names.contains(name)),
            "{system:?}: {kept:?}"
        );
        let mut texts: Vec<&str> = kept.iter().map(|(_, text)| text.as_str()).collect();
        texts.sort_unstable();
        assert_eq!(texts, ["\u{1}", "\u{2}", "\u{3}"], "{system:?}");
    }
}

/// A virus scanner or a backup has a file open just when AzWorkspace starts after a stop.
#[test]
fn a_file_that_cannot_be_read_costs_no_version() {
    for case in &CASES {
        for system in SYSTEMS {
            at_every_step(case, system, &mut |steps, at| {
                for file in [
                    at.change(),
                    at.current().join(ID),
                    at.replaced().join(ID),
                    at.next().join(ID),
                ] {
                    let what = format!(
                        "{} ({system:?}) after {steps} steps, {}",
                        case.what,
                        file.display()
                    );
                    if !file.is_file() {
                        continue;
                    }
                    // a folder of that name: reading it is an error that is not "not found"
                    let aside = at.root().join("aside");
                    std::fs::rename(&file, &aside).unwrap();
                    std::fs::create_dir(&file).unwrap();
                    let before = texts(at.root());
                    let refused = settle(&Dying::alive(system), at);
                    if refused.is_err() {
                        let after = texts(at.root());
                        assert_eq!(
                            before.values().collect::<std::collections::BTreeSet<_>>(),
                            after.values().collect(),
                            "{what}: something is gone"
                        );
                    }
                    if file.is_dir() {
                        std::fs::remove_dir(&file).unwrap();
                        std::fs::rename(&aside, &file).unwrap();
                    } else {
                        // settled without it
                        std::fs::remove_file(&aside).unwrap();
                    }
                }
                is_repaired(
                    &format!("{} ({system:?}) after {steps} steps", case.what),
                    case,
                    system,
                    at,
                );
            });
        }
    }
}

/// `change` comes from a later AzWorkspace, or the disk lost what is in it.
#[test]
fn a_change_that_is_not_understood_costs_no_version() {
    for case in &CASES {
        for system in SYSTEMS {
            for text in ["", "azlin-app-change 2\nway up\n"] {
                at_every_step(case, system, &mut |steps, at| {
                    let what = format!("{} ({system:?}) after {steps} steps, {text:?}", case.what);
                    let Ok(change) = std::fs::read(at.change()) else {
                        return;
                    };
                    std::fs::write(at.change(), text).unwrap();
                    match settle(&Dying::alive(system), at) {
                        Ok(_) => {
                            let now = whole(&at.current());
                            assert_eq!(
                                now.is_some(),
                                at.current().exists(),
                                "{what}: a version in pieces"
                            );
                            assert!(now.is_some() || case.old.is_none(), "{what}: no version");
                            put(&Dying::alive(system), at, &mut version("10"))
                                .unwrap_or_else(|e| panic!("{what}: {e}"));
                        }
                        Err(refused) => {
                            assert_eq!(refused.why, Why::Record, "{what}: {refused}");
                            std::fs::write(at.change(), &change).unwrap();
                            is_repaired(&what, case, system, at);
                        }
                    }
                });
            }
        }
    }
}

/// Windows while a program runs: neither the folder that it is in, wherever that was moved to, can be renamed, nor its file be removed.
struct Windows {
    running: Cell<Option<&'static str>>,
    left: Cell<usize>,
}

impl Windows {
    fn new(running: Option<&'static str>, left: usize) -> Windows {
        Windows {
            running: Cell::new(running),
            left: Cell::new(left),
        }
    }

    fn step(&self) -> io::Result<()> {
        if self.left.get() == 0 {
            return Err(io::Error::other("the process is dead"));
        }
        self.left.set(self.left.get().saturating_sub(1));
        Ok(())
    }

    fn holds(&self, folder: &Path) -> bool {
        let now = std::fs::read_to_string(folder.join("AzWriter")).ok();
        self.running.get().is_some() && now.as_deref() == self.running.get()
    }
}

impl Hands for Windows {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.step()?;
        if from.is_dir() && self.holds(from) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        std::fs::rename(from, to)
    }

    fn exchange(&self, _: &Path, _: &Path) -> io::Result<bool> {
        Ok(false)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        self.step()?;
        if self.holds(path)
            || path.ends_with(WORK)
                && (self.holds(&path.join("replaced")) || self.holds(&path.join("old")))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Disk.remove(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.step()?;
        std::fs::write(path, bytes)
    }

    fn sync(&self, _: &Path) {}

    fn make_folder(&self, path: &Path) -> io::Result<()> {
        self.step()?;
        Disk.make_folder(path)
    }

    fn moves_files(&self) -> bool {
        true
    }
}

#[test]
fn the_old_program_runs_on_after_the_update() {
    const ON: usize = usize::MAX;
    let (_dir, at) = app("swap-running");
    for v in ["1", "2"] {
        put(&Windows::new(None, ON), &at, &mut version(v)).unwrap();
    }
    let hands = Windows::new(Some("program 2"), ON);
    put(&hands, &at, &mut version("3")).unwrap();
    assert_eq!(whole(&at.current()), Some("3".into()));
    // it is the open program that stops the next one, not the folder
    assert_eq!(back(&hands, &at).unwrap_err().why, Why::InUse);
    assert_eq!(
        put(&hands, &at, &mut version("4")).unwrap_err().why,
        Why::InUse
    );
    assert_eq!(whole(&at.current()), Some("3".into()));
    hands.running.set(None);
    settle(&hands, &at).unwrap();
    assert_eq!(
        (whole(&at.current()), whole(&at.prev())),
        (Some("3".into()), Some("2".into()))
    );
    is_tidy(&at);
    // the uninstall while it runs takes nothing of it
    hands.running.set(Some("program 3"));
    assert_eq!(remove_all(&hands, &at).unwrap_err().why, Why::InUse);
    assert_eq!(
        (whole(&at.current()), whole(&at.prev())),
        (Some("3".into()), Some("2".into()))
    );
    hands.running.set(None);
    remove_all(&hands, &at).unwrap();
    assert!(texts(at.root()).is_empty());
}

/// The program is open during the update, and AzWorkspace is stopped at any step.
#[test]
fn an_update_of_an_open_program_that_stops_is_repaired() {
    for (case, running) in [(&CASES[2], "program 2"), (&CASES[3], "program 2")] {
        for steps in 0..200 {
            let (_dir, at) = app("swap-running-dies");
            for v in case.before {
                put(&Windows::new(None, usize::MAX), &at, &mut version(v)).unwrap();
            }
            let hands = Windows::new(Some(running), steps);
            let _ = (case.act)(&hands, &at);
            let what = format!("{} of an open program after {steps} steps", case.what);
            // the next start while it is still open, and the one after
            let _ = settle(&Windows::new(Some(running), usize::MAX), &at);
            let now = whole(&at.current());
            assert!(now.is_some(), "{what}: no whole version");
            is_repaired(&what, case, System::Files, &at);
            if hands.left.get() > 0 {
                break;
            }
        }
    }
}

/// Two processes at once, each with its own version: one waits for its turn, and what is in place is whole.
#[test]
fn two_updates_at_once_end_in_one_whole_version() {
    let (dir, at) = app("swap-race");
    put(&Disk, &at, &mut version("1")).unwrap();
    std::thread::scope(|threads| {
        for v in ["8", "9"] {
            let (at, lock) = (&at, dir.path().join("azwriter.lock"));
            threads.spawn(move || {
                for _ in 0..20 {
                    let lock = loop {
                        match Lock::take(&lock) {
                            Ok(lock) => break lock,
                            Err(e) => assert_eq!(e.why, Why::Busy),
                        }
                        std::thread::yield_now();
                    };
                    put(&Disk, at, &mut version(v)).unwrap();
                    drop(lock);
                }
            });
        }
    });
    assert!(matches!(whole(&at.current()).as_deref(), Some("8" | "9")));
    assert!(whole(&at.prev()).is_some());
    is_tidy(&at);
}
