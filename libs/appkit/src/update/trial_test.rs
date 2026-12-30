//! The trial of a new version, seen from the app and from AzWorkspace, with programs that are only played.

use std::{cell::Cell, rc::Rc};

use azul_storage::testing::TempDir;

use super::*;

/// A computer where 1.1.0 was just put in place of 1.0.0.
fn updated(what: &str) -> (TempDir, AppPaths) {
    let dir = TempDir::new(what);
    let home = dir.path().join(".azlin");
    let paths = AppPaths::new(&home, &home.join("apps"), "azwriter");
    prepare(&paths, "1.1.0", Some("1.0.0")).unwrap();
    for (folder, version) in [(paths.current(), "1.1.0"), (paths.prev(), "1.0.0")] {
        let release = Release {
            version: version.into(),
            ..Release::default()
        };
        write_json(&folder.join(RELEASE_FILE), &release).unwrap();
    }
    (dir, paths)
}

/// What a played program does, and at which look of AzWorkspace.
#[derive(Clone, Copy, Default)]
struct Plan {
    window: Option<u32>,
    ends: Option<(u32, Ended)>,
}

/// A program that is played. It shows its window as the app does ([`InApp`]).
struct Played {
    plan: Plan,
    paths: AppPaths,
    looks: u32,
    app: InApp,
    was_ended: Rc<Cell<bool>>,
}

impl Started for Played {
    fn pid(&self) -> u32 {
        7
    }

    fn ended(&mut self) -> Option<Ended> {
        self.looks += 1;
        if let Some((at, ended)) = self.plan.ends {
            if self.looks > at {
                return Some(ended);
            }
        }
        let frames = u64::from(self.plan.window.is_some_and(|at| self.looks >= at));
        self.app = self.app.look(&self.paths, "1.1.0", frames);
        None
    }

    fn end(&mut self) {
        self.was_ended.set(true);
    }
}

/// Watches a program that does what `plan` says: the verdict, at which look it came, and whether AzWorkspace ended the program.
fn watched(paths: &AppPaths, plan: Plan) -> (Verdict, u32, bool) {
    let was_ended = Rc::new(Cell::new(false));
    let app = Played {
        plan,
        paths: paths.clone(),
        looks: 0,
        app: InApp::NoWindow,
        was_ended: Rc::clone(&was_ended),
    };
    let trial = open(paths).expect("a trial");
    let mut watch = Watch::start(paths, &trial, || Ok(Box::new(app))).unwrap();
    for look in 1..=10 * LASTS {
        match watch.step(paths) {
            Verdict::GoOn => {}
            verdict => return (verdict, look, was_ended.get()),
        }
    }
    panic!("no verdict");
}

#[test]
fn a_version_whose_window_came_stays_after_60_seconds() {
    let (_dir, paths) = updated("trial-up");
    assert!(
        !is_accepted(&paths, "1.1.0"),
        "the files of the person keep their form until then"
    );
    let (verdict, look, was_ended) = watched(
        &paths,
        Plan {
            window: Some(5),
            ends: None,
        },
    );
    assert_eq!((verdict, was_ended), (Verdict::Stays, false));
    assert!((LASTS..LASTS + 10).contains(&look), "{look}");
    assert!(is_accepted(&paths, "1.1.0"));
    assert_eq!(open(&paths), None);
}

#[test]
fn a_version_that_ends_at_once_hangs_or_crashes_fails() {
    let at_once = Plan {
        window: None,
        ends: Some((0, Ended::Well)),
    };
    let crashes_first = Plan {
        window: None,
        ends: Some((3, Ended::Crashed)),
    };
    let crashes_after_30_seconds = Plan {
        window: Some(2),
        ends: Some((60, Ended::Crashed)),
    };
    let given_up = Plan {
        window: None,
        ends: Some((40, Ended::Killed)),
    };
    for (number, plan) in [at_once, crashes_first, crashes_after_30_seconds, given_up]
        .into_iter()
        .enumerate()
    {
        let (_dir, paths) = updated("trial-fails");
        let (verdict, _, was_ended) = watched(&paths, plan);
        assert_eq!((verdict, was_ended), (Verdict::Fails, false), "{number}");
        assert!(!is_accepted(&paths, "1.1.0"), "{number}");
    }
    // One that hangs without a window is ended, or its files could not be replaced.
    let (_dir, paths) = updated("trial-hangs");
    assert_eq!(
        watched(&paths, Plan::default()),
        (Verdict::Fails, LASTS, true)
    );
}

#[test]
fn a_person_who_closes_the_app_after_5_seconds_keeps_the_new_version() {
    let (_dir, paths) = updated("trial-closed");
    let (verdict, look, _) = watched(
        &paths,
        Plan {
            window: Some(2),
            ends: Some((10, Ended::Well)),
        },
    );
    assert_eq!((verdict, look), (Verdict::Stays, 11));
    assert!(is_accepted(&paths, "1.1.0"));
}

/// The message about a crash holds the program until the person closes it. That takes longer than the 60 seconds here.
#[test]
fn a_crash_whose_message_is_read_later_is_still_a_crash() {
    let (_dir, paths) = updated("trial-message");
    let mut app = Played {
        plan: Plan {
            window: Some(1),
            ends: None,
        },
        paths: paths.clone(),
        looks: 0,
        app: InApp::NoWindow,
        was_ended: Rc::default(),
    };
    // its window came, and then it takes no more steps
    assert_eq!(app.ended(), None);
    assert_eq!(
        judge(None, word_of(&paths, "1.1.0"), LASTS + 20),
        Verdict::GoOn
    );
    assert_eq!(
        judge(Some(Ended::Crashed), word_of(&paths, "1.1.0"), LASTS + 21),
        Verdict::Fails
    );
    assert_eq!(
        judge(None, word_of(&paths, "1.1.0"), 2 * LASTS),
        Verdict::Stays,
        "a window that hangs is no failure"
    );
}

#[test]
fn a_shutdown_in_the_middle_leaves_the_trial_to_the_next_start() {
    for ended in [Ended::Told, Ended::Killed] {
        let (_dir, paths) = updated("trial-shutdown");
        let (verdict, _, _) = watched(
            &paths,
            Plan {
                window: Some(2),
                ends: Some((10, ended)),
            },
        );
        assert_eq!(verdict, Verdict::Open);
        assert_eq!(open(&paths).map(|t| t.began), Some(Began::ByNobody));
        assert_eq!(
            unwatched(&paths, |_| false),
            None,
            "AzWorkspace does not open an app that nobody asked for"
        );
        // The person starts it, without AzWorkspace: the 60 seconds begin anew, and the app ends the trial alone.
        let mut app = InApp::NoWindow.look(&paths, "1.1.0", 1);
        assert_eq!(app, InApp::Up(0));
        for _ in 0..LASTS {
            assert!(!is_accepted(&paths, "1.1.0"));
            app = app.look(&paths, "1.1.0", 1);
        }
        assert_eq!(app.look(&paths, "1.1.0", 1), InApp::Over);
        assert!(is_accepted(&paths, "1.1.0"));
    }
}

#[test]
fn a_trial_that_azworkspace_did_not_see_to_its_end_is_begun_once_more() {
    let (_dir, paths) = updated("trial-left");
    let trial = open(&paths).unwrap();
    let app = Played {
        plan: Plan::default(),
        paths: paths.clone(),
        looks: 0,
        app: InApp::NoWindow,
        was_ended: Rc::default(),
    };
    let mut watch = Watch::start(&paths, &trial, || Ok(Box::new(app))).unwrap();
    assert_eq!(watch.step(&paths), Verdict::GoOn);
    drop(watch);
    assert_eq!(unwatched(&paths, |pid| pid == 7), None, "it still runs");
    let left = unwatched(&paths, |_| false).expect("nobody has seen its window");
    assert_eq!(
        (left.version.as_str(), left.began),
        ("1.1.0", Began::ByAzWorkspace { pid: 7 })
    );
    // Its window was seen: the app ends the trial itself.
    let _up = InApp::NoWindow.look(&paths, "1.1.0", 1);
    assert_eq!(unwatched(&paths, |_| false), None);
}

#[test]
fn a_trial_needs_the_version_in_place_and_the_one_before() {
    let (_dir, paths) = updated("trial-needs");
    assert!(
        is_accepted(&paths, "1.0.0"),
        "another version is not on trial"
    );
    // the update stopped before the swap
    prepare(&paths, "1.2.0", Some("1.1.0")).unwrap();
    assert_eq!(open(&paths), None);
    prepare(&paths, "1.1.0", Some("1.0.0")).unwrap();
    assert!(open(&paths).is_some());
    // the same version once more, and a first install
    prepare(&paths, "1.1.0", Some("1.1.0")).unwrap();
    assert_eq!(open(&paths), None);
    prepare(&paths, "1.1.0", None).unwrap();
    assert_eq!(open(&paths), None);
    prepare(&paths, "1.1.0", Some("1.0.0")).unwrap();
    std::fs::remove_dir_all(paths.prev()).unwrap();
    assert_eq!(open(&paths), None);
}

#[cfg(unix)]
#[test]
fn how_a_program_ended_is_read_from_the_system() {
    use std::{os::unix::process::ExitStatusExt as _, process::ExitStatus};
    // The low bits are the signal, the next eight the code.
    let of = |raw: i32| Ended::of(ExitStatus::from_raw(raw));
    assert_eq!(of(0), Ended::Well);
    assert_eq!(
        (of(1), of(2), of(15)),
        (Ended::Told, Ended::Told, Ended::Told)
    );
    assert_eq!(of(9), Ended::Killed);
    // SIGABRT, SIGSEGV, and the code 101 of a panic
    assert_eq!(
        (of(6), of(11), of(101 << 8)),
        (Ended::Crashed, Ended::Crashed, Ended::Crashed)
    );
}

/// After an update from the list the person starts the app, and AzWorkspace only looks at what the app wrote.
#[test]
fn an_app_that_did_not_open_after_an_update_from_the_list_is_named() {
    let (_dir, paths) = updated("trial-list");
    let named = |now, runs: bool| did_not_open(&paths, now, |_| runs).map(|trial| trial.version);
    assert_eq!(
        named(1_000, false),
        None,
        "nobody has started it yet, however long ago the update was"
    );
    started(&paths, "1.1.0", 1_000);
    assert_eq!(named(1_060, true), None, "its window may still come");
    assert_eq!(named(1_061, true).as_deref(), Some("1.1.0"), "it hangs");
    assert_eq!(
        named(1_001, false).as_deref(),
        Some("1.1.0"),
        "it has ended"
    );
    assert_eq!(named(900, true), None, "a clock that was set back");
    assert!(
        !is_accepted(&paths, "1.1.0") && !failed_here(&paths, "1.1.0"),
        "the version is not marked yet"
    );

    // It opens at the next try: the line goes.
    started(&paths, "1.1.0", 2_000);
    let _up = InApp::NoWindow.look(&paths, "1.1.0", 1);
    assert_eq!(named(9_000, false), None);
}

/// The trial that AzWorkspace watches itself after an "Update now" is not named beside it.
#[test]
fn an_app_that_azworkspace_has_started_is_not_named() {
    let (_dir, paths) = updated("trial-not-named");
    note(
        &paths,
        &open(&paths).unwrap(),
        Began::ByAzWorkspace { pid: 7 },
    );
    started(&paths, "1.1.0", 1_000);
    assert_eq!(did_not_open(&paths, 9_000, |_| false), None);
    let own = std::process::id();
    assert_eq!(
        unwatched(&paths, |pid| pid == own),
        None,
        "the person has started it since, and it runs"
    );
    assert!(unwatched(&paths, |_| false).is_some());
}
