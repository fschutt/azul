use std::{
    cell::Cell,
    fs,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use super::*;
use crate::{
    check::Finding,
    lock,
    lock::Turn,
};

/// A folder of a test, gone with this value.
pub(crate) struct Folder(PathBuf);

impl Folder {
    pub(crate) fn new(name: &str) -> Folder {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!("azlin-update-flow-{name}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A program in a file: `old`, `new`, or `half` while it is replaced. What lies on the disk outlives a cut; the counter of steps does not.
struct Program<'a> {
    folder: &'a Path,
    /// The new version does not work.
    broken: bool,
    alone: BackAlone,
    /// The power goes at this step.
    cut_at: Option<u32>,
    steps: &'a Cell<u32>,
    keep_fails: bool,
    back_fails: bool,
}

impl<'a> Program<'a> {
    fn new(folder: &'a Path, steps: &'a Cell<u32>) -> Program<'a> {
        fs::write(folder.join("program"), "old").unwrap();
        Program { folder, broken: false, alone: BackAlone::Yes, cut_at: None, steps, keep_fails: false, back_fails: false }
    }

    fn step(&self) {
        let now = self.steps.get();
        self.steps.set(now + 1);
        if self.cut_at == Some(now) {
            std::panic::panic_any("cut");
        }
    }

    fn runs(&self) -> String {
        fs::read_to_string(self.folder.join("program")).unwrap()
    }

    fn put(&self, text: &str) {
        fs::write(self.folder.join("program"), "half").unwrap();
        self.step();
        fs::write(self.folder.join("program"), text).unwrap();
        self.step();
    }
}

impl Hands for Program<'_> {
    fn test(&mut self, _when: When) -> Findings {
        self.step();
        let runs = self.runs();
        let mut out = Findings::default();
        out.note("job", if runs == "old" || (runs == "new" && !self.broken) { Finding::Works } else { Finding::Bad(format!("{runs} does not run")) });
        out.note("always bad", Finding::Bad("x".into()));
        out
    }

    fn keep(&mut self) -> Result<String, String> {
        self.step();
        if self.keep_fails {
            return Err("no room".into());
        }
        fs::copy(self.folder.join("program"), self.folder.join("copy")).unwrap();
        self.step();
        Ok("copy".into())
    }

    fn put_in(&mut self) -> Result<(), String> {
        self.step();
        self.put("new");
        Ok(())
    }

    fn take_back(&mut self) -> Result<(), String> {
        self.step();
        if self.back_fails {
            return Err("the disk is gone".into());
        }
        let kept = fs::read_to_string(self.folder.join("copy")).unwrap();
        self.put(&kept);
        Ok(())
    }

    fn back_alone(&mut self) -> BackAlone {
        self.alone.clone()
    }

    fn tidy(&mut self, _end: &End) {}
}

fn task() -> Task {
    Task { part: "p".into(), from: "old".into(), to: "new".into() }
}

fn with<T>(folder: &Path, go: impl FnOnce(&Turn, &mut Bench<'_>) -> T) -> (T, Vec<Stage>) {
    let place = Place::new(&folder.join("state"));
    let turn = lock::take(&folder.join("state")).unwrap();
    let time = Cell::new(0);
    let clock = || {
        time.set(time.get() + 10);
        time.get()
    };
    let mut heard = Vec::new();
    let out = go(&turn, &mut Bench { place: &place, clock: &clock, on: &mut |stage| heard.push(stage) });
    (out, heard)
}

#[test]
fn a_good_version_stays() {
    let (folder, steps) = (Folder::new("good"), Cell::new(0));
    let mut program = Program::new(folder.path(), &steps);
    let (report, heard) = with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench).unwrap());
    assert!(matches!(&report.end, End::Done { tests, .. } if tests.good == 1 && tests.bad_before == ["always bad"]), "{report:?}");
    assert_eq!(program.runs(), "new");
    assert_eq!(heard, [Stage::Known, Stage::TestedBefore, Stage::CopyKept, Stage::PuttingIn, Stage::PutIn]);
    assert_eq!(report.took.iter().map(|(_, ms)| *ms).collect::<Vec<_>>(), [10; 5]);
    // nothing is left to take up
    let (left, _) = with(folder.path(), |turn, bench| resume(turn, &mut program, bench).unwrap());
    assert_eq!(left, None);
}

#[test]
fn a_broken_version_goes_back_by_itself() {
    let (folder, steps) = (Folder::new("broken"), Cell::new(0));
    let mut program = Program::new(folder.path(), &steps);
    program.broken = true;
    let (report, heard) = with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench).unwrap());
    assert!(matches!(&report.end, End::WentBack { why: Why::Worse(worse), .. } if worse.len() == 1), "{report:?}");
    assert_eq!(program.runs(), "old");
    assert_eq!(heard.last(), Some(&Stage::GoingBack));
}

#[test]
fn without_a_copy_nothing_is_changed() {
    let (folder, steps) = (Folder::new("nocopy"), Cell::new(0));
    let mut program = Program::new(folder.path(), &steps);
    program.keep_fails = true;
    let (report, _) = with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench).unwrap());
    assert_eq!(report.end, End::StayedOld { why: "no room".into() });
    assert_eq!(program.runs(), "old");
}

#[test]
fn a_way_back_that_fails_is_said_and_stays_open() {
    let (folder, steps) = (Folder::new("noback"), Cell::new(0));
    let mut program = Program::new(folder.path(), &steps);
    program.broken = true;
    program.back_fails = true;
    let (report, _) = with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench).unwrap());
    assert!(matches!(&report.end, End::Broken { back, .. } if back.contains("disk is gone")), "{report:?}");
    // the next update is refused until this one is over
    let (again, _) = with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench));
    assert!(matches!(again, Err(NotBegun::Unfinished(_))));
    program.back_fails = false;
    let (report, _) = with(folder.path(), |turn, bench| resume(turn, &mut program, bench).unwrap().unwrap());
    assert!(matches!(report.end, End::WentBack { why: Why::Decided(_), .. }), "{report:?}");
    assert_eq!(program.runs(), "old");
}

/// The power goes at every step once, for a good and for a broken version, and once more at every step while it is taken up.
#[test]
fn a_cut_at_any_moment_leaves_a_version_that_works() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut cuts = 0;
    for broken in [false, true] {
        for first in 0..40 {
            for second in std::iter::once(None).chain((0..12).map(Some)) {
                let (folder, steps) = (Folder::new("cut"), Cell::new(0));
                let mut program = Program::new(folder.path(), &steps);
                program.broken = broken;
                program.cut_at = Some(first);
                let done = catch_unwind(AssertUnwindSafe(|| with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench).unwrap())));
                if done.is_ok() {
                    continue;
                }
                cuts += 1;
                if second.is_some() {
                    program.steps.set(0);
                    program.cut_at = second;
                    let _ = catch_unwind(AssertUnwindSafe(|| with(folder.path(), |turn, bench| resume(turn, &mut program, bench).unwrap())));
                }
                program.cut_at = None;
                let (report, _) = with(folder.path(), |turn, bench| resume(turn, &mut program, bench).unwrap());
                assert!(report.as_ref().is_none_or(|report| report.end.is_over()), "cut at {first} and {second:?}: {report:?}");
                let runs = program.runs();
                assert!(runs == "old" || (runs == "new" && !broken), "cut at {first} and {second:?}, broken {broken}: {runs} is in place, {report:?}");
                assert_eq!(Place::new(&folder.path().join("state")).read().unwrap(), None);
            }
        }
    }
    std::panic::set_hook(hook);
    assert!(cuts > 200, "only {cuts} cuts");
}

#[test]
fn a_version_that_was_used_is_not_taken_back_alone() {
    let (folder, steps) = (Folder::new("used"), Cell::new(0));
    let mut program = Program::new(folder.path(), &steps);
    program.broken = true;
    // the test after the new version was put in: before, keep, keep, put in, half, whole
    program.cut_at = Some(6);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let cut = catch_unwind(AssertUnwindSafe(|| with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench).unwrap())));
    std::panic::set_hook(hook);
    assert!(cut.is_err());
    program.cut_at = None;
    program.alone = BackAlone::AskFirst("3 orders".into());
    let (report, _) = with(folder.path(), |turn, bench| resume(turn, &mut program, bench).unwrap().unwrap());
    assert!(matches!(&report.end, End::Undecided { loses, .. } if loses == "3 orders"), "{report:?}");
    assert_eq!(program.runs(), "new");
    // it still waits, and the person goes back
    let (report, _) = with(folder.path(), |turn, bench| back_by_hand(turn, &mut program, bench).unwrap().unwrap());
    assert!(matches!(report.end, End::WentBack { .. }), "{report:?}");
    assert_eq!(program.runs(), "old");
}

#[test]
fn a_person_can_stay_with_the_new_version() {
    let (folder, steps) = (Folder::new("stay"), Cell::new(0));
    let mut program = Program::new(folder.path(), &steps);
    fs::write(folder.path().join("program"), "new").unwrap();
    program.broken = true;
    let place = Place::new(&folder.path().join("state"));
    let mut before = Findings::default();
    before.note("job", Finding::Works);
    let journal = Journal { format: FORMAT, part: "p".into(), from: "old".into(), to: "new".into(), stage: Stage::PutIn, began_ms: 0, times: Vec::new(), before, copy: Some("copy".into()), why: None };
    place.write(&journal).unwrap();
    let (report, _) = with(folder.path(), |turn, bench| stay_by_hand(turn, &mut program, bench).unwrap().unwrap());
    assert!(matches!(&report.end, End::Done { tests, .. } if tests.worse.len() == 1), "{report:?}");
    assert_eq!((program.runs().as_str(), place.read().unwrap()), ("new", None));
}

#[test]
fn a_record_that_cannot_be_read_stops_the_next_update() {
    let (folder, steps) = (Folder::new("unread"), Cell::new(0));
    let mut program = Program::new(folder.path(), &steps);
    fs::create_dir_all(folder.path().join("state")).unwrap();
    fs::write(folder.path().join("state/update.json"), "?").unwrap();
    let (got, _) = with(folder.path(), |turn, bench| run(turn, &task(), &mut program, bench));
    assert!(matches!(got, Err(NotBegun::Unreadable(_))));
    let (got, _) = with(folder.path(), |turn, bench| resume(turn, &mut program, bench));
    assert!(matches!(got, Err(NotBegun::Unreadable(_))));
    assert_eq!(program.runs(), "old");
}
