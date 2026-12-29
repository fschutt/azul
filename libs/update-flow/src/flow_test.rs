use std::{
    cell::Cell,
    fs,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use super::*;
use crate::{
    check::{Finding, Side},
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

/// How the new version is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum New {
    Good,
    /// The test on the machine finds it.
    BadInside,
    /// Only somebody outside sees it.
    BadOutside,
}

/// What the part says when it is opened with the new version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opens {
    Well,
    Never,
    NotKnown,
}

/// A part in files: `program` is `old`, `new`, or `half` while it is replaced; `shut` and `runs` are there or not; `letters` came in from outside and lie in
/// the store, which the copy holds as well. What lies on the disk outlives a cut; the counter of steps does not.
struct Part<'a> {
    folder: &'a Path,
    new: New,
    opens: Opens,
    /// A kind that stays open.
    stays_open: bool,
    /// What `close` and `closed` say in place of the truth.
    says: Option<Closed>,
    alone: BackAlone,
    /// The power goes at this step.
    cut_at: Option<u32>,
    steps: &'a Cell<u32>,
    /// What `may_begin` answers in place of a yes.
    refuses: Option<Said>,
    keep_fails: bool,
    back_fails: bool,
    ends: Vec<End>,
    told: Vec<Trouble>,
}

impl<'a> Part<'a> {
    fn new(folder: &'a Path, steps: &'a Cell<u32>) -> Part<'a> {
        fs::write(folder.join("program"), "old").unwrap();
        fs::write(folder.join("runs"), "").unwrap();
        fs::write(folder.join("letters"), "").unwrap();
        Part { folder, new: New::Good, opens: Opens::Well, stays_open: false, says: None, alone: BackAlone::Yes, cut_at: None, steps, refuses: None, keep_fails: false, back_fails: false, ends: Vec::new(), told: Vec::new() }
    }

    fn step(&self) {
        let now = self.steps.get();
        self.steps.set(now + 1);
        if self.cut_at == Some(now) {
            std::panic::panic_any("cut");
        }
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.folder.join(name), text).unwrap();
    }

    fn has(&self, name: &str) -> bool {
        self.folder.join(name).exists()
    }

    fn take(&self, name: &str) {
        let _ = fs::remove_file(self.folder.join(name));
    }

    fn is_open(&self) -> bool {
        self.has("runs") && !self.has("shut")
    }

    /// Somebody outside writes to whatever answers.
    fn letter(&self) {
        if self.is_open() {
            self.write("letters", &format!("{}x", self.read("letters")));
        }
    }

    fn put(&self, text: &str) {
        self.write("program", "half");
        self.step();
        self.write("program", text);
        self.step();
    }

    fn truth(&self) -> Closed {
        if self.stays_open {
            return Closed::NotNeeded("nothing is written".into());
        }
        self.says.clone().unwrap_or_else(|| if self.is_open() { Closed::Open("port".into()) } else { Closed::Shut("asked".into()) })
    }
}

impl Hands for Part<'_> {
    fn begins(&mut self, journal: &Journal) {
        assert!(!journal.run.is_empty());
    }

    fn limit(&self, _stage: Stage) -> Duration {
        Duration::from_secs(60)
    }

    fn test(&mut self, when: When, before: &Findings) -> Findings {
        self.step();
        let (program, runs) = (self.read("program"), self.has("runs"));
        let mut out = Findings::default();
        let inside = runs && (program == "old" || (program == "new" && self.new != New::BadInside));
        out.note("job", if inside { Finding::Works } else { Finding::Bad(format!("{program} does not run").into()) });
        out.note("always bad", Finding::Bad("x".into()));
        let outside = inside && self.is_open() && !(program == "new" && self.new == New::BadOutside);
        out.note_at(Side::Outside, "port", if outside { Finding::Works } else { Finding::Bad("no answer".into()) });
        match when {
            When::Before => assert!(out.keep_fact("key", "k")),
            When::After | When::Opened | When::Back => assert_eq!(before.fact("key"), Some("k")),
        }
        self.letter();
        out
    }

    fn may_begin(&mut self, before: &Findings) -> Result<(), Said> {
        self.step();
        assert_eq!(before.fact("key"), Some("k"));
        self.refuses.clone().map_or(Ok(()), Err)
    }

    fn close(&mut self) -> Closed {
        self.step();
        if !self.stays_open {
            self.write("shut", "");
            self.step();
        }
        self.truth()
    }

    fn closed(&mut self) -> Closed {
        self.step();
        self.truth()
    }

    fn keep(&mut self) -> Result<String, Said> {
        self.step();
        self.letter();
        if !self.stays_open {
            self.take("runs");
        }
        if self.keep_fails {
            return Err("no room".into());
        }
        self.write("copy", &self.read("program"));
        self.write("copy of letters", &self.read("letters"));
        self.step();
        Ok("copy".into())
    }

    fn put_in(&mut self) -> Result<(), Said> {
        self.step();
        self.put("new");
        self.write("runs", "");
        self.letter();
        Ok(())
    }

    fn put_back(&mut self) -> Result<(), Said> {
        self.step();
        self.take("runs");
        if self.back_fails {
            return Err("the disk is gone".into());
        }
        self.put(&self.read("copy"));
        if !self.stays_open {
            self.write("letters", &self.read("copy of letters"));
        }
        Ok(())
    }

    fn start_old(&mut self) -> Result<(), Said> {
        self.step();
        assert_eq!(self.read("program"), "old", "only a whole old version is started");
        self.write("runs", "");
        Ok(())
    }

    fn open(&mut self) -> Opened {
        self.step();
        assert!(!self.stays_open);
        if self.read("program") == "new" {
            match self.opens {
                Opens::Well => {}
                Opens::Never => return Opened::NeverAnswered("no answer".into()),
                Opens::NotKnown => return Opened::NotKnown("no word".into()),
            }
        }
        self.take("shut");
        self.write("was open", &format!("{} ", self.read("program")));
        self.letter();
        self.step();
        Opened::Answers
    }

    fn back_alone(&mut self) -> BackAlone {
        self.alone.clone()
    }

    fn to_type(&self) -> String {
        "part go-on".to_string()
    }

    fn trouble(&mut self, trouble: &Trouble) {
        self.told.push(trouble.clone());
    }

    fn tidy(&mut self, end: &End) {
        self.ends.push(end.clone());
    }
}

fn task() -> Task {
    Task { part: "p".into(), from: "old".into(), to: "new".into() }
}

/// With a hook that hears every stage.
fn heard_by<T>(folder: &Path, on: &mut dyn FnMut(Stage), go: impl FnOnce(&Turn, &mut Bench<'_>) -> T) -> T {
    let place = Place::new(&folder.join("state"));
    let turn = lock::take(&folder.join("state")).unwrap();
    let time = Cell::new(0);
    let clock = || {
        time.set(time.get() + 10);
        time.get()
    };
    go(&turn, &mut Bench { place: &place, clock: &clock, on, overtime: Overtime::EndsItself })
}

fn with<T>(folder: &Path, go: impl FnOnce(&Turn, &mut Bench<'_>) -> T) -> (T, Vec<Stage>) {
    let mut heard = Vec::new();
    let out = heard_by(folder, &mut |stage| heard.push(stage), go);
    (out, heard)
}

fn run_it(part: &mut Part<'_>) -> (Report, Vec<Stage>) {
    let folder = part.folder;
    with(folder, |turn, bench| run(turn, &task(), part, bench).unwrap())
}

fn resume_it(part: &mut Part<'_>) -> Option<Report> {
    let folder = part.folder;
    with(folder, |turn, bench| resume(turn, part, bench).unwrap()).0
}

fn record(folder: &Path) -> Option<Journal> {
    Place::new(&folder.join("state")).read().unwrap()
}

/// Runs `go` without the words of its panic; true when it was cut.
fn is_cut(go: impl FnOnce()) -> bool {
    match catch_unwind(AssertUnwindSafe(go)) {
        Ok(()) => false,
        Err(what) if what.downcast_ref::<&str>() == Some(&"cut") => true,
        Err(what) => std::panic::resume_unwind(what),
    }
}

/// All stages, by [`Stage::next`]: a new one cannot be left out.
fn stages() -> Vec<Stage> {
    std::iter::successors(Some(Stage::FIRST), |stage| stage.next()).collect()
}

/// A whole version runs, open, and what came in to it was not lost.
fn is_well(part: &Part<'_>, about: &str) {
    let program = part.read("program");
    assert!(program == "old" || (program == "new" && part.new == New::Good), "{about}: {program} is in place");
    assert!(part.is_open(), "{about}: {program} is not open");
    assert_eq!(record(part.folder), None, "{about}");
}

#[test]
fn a_good_version_stays_and_is_opened() {
    let (folder, steps) = (Folder::new("good"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    let (report, heard) = run_it(&mut part);
    assert!(matches!(&report.end, End::Done { tests, .. } if tests.good == 2 && tests.bad_before == ["always bad"]), "{report:?}");
    is_well(&part, "good");
    assert_eq!(part.read("program"), "new");
    assert_eq!(heard, [Stage::Known, Stage::Closing, Stage::Keeping, Stage::PuttingIn, Stage::PutIn, Stage::Opening, Stage::Opened]);
    assert_eq!(report.took.len(), heard.len());
    assert_eq!(part.ends, [report.end]);
    assert_eq!(resume_it(&mut part), None, "nothing is left to take up");
}

#[test]
fn a_part_that_stays_open_is_never_opened() {
    let (folder, steps) = (Folder::new("open"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    part.stays_open = true;
    let (report, heard) = run_it(&mut part);
    assert!(matches!(&report.end, End::Done { .. }), "{report:?}");
    assert_eq!(heard, [Stage::Known, Stage::Closing, Stage::Keeping, Stage::PuttingIn, Stage::PutIn]);
    // it is asked from outside at once
    let (folder, steps) = (Folder::new("open-bad"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    (part.stays_open, part.new) = (true, New::BadOutside);
    let (report, _) = run_it(&mut part);
    assert!(matches!(&report.end, End::WentBack { why: Why::Worse(worse), .. } if worse[0].name == "port"), "{report:?}");
    is_well(&part, "went back");
}

#[test]
fn a_broken_version_goes_back_by_itself_and_was_never_open() {
    let (folder, steps) = (Folder::new("broken"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    part.new = New::BadInside;
    let (report, heard) = run_it(&mut part);
    assert!(matches!(&report.end, End::WentBack { why: Why::Worse(worse), .. } if worse.len() == 1), "{report:?}");
    is_well(&part, "broken");
    assert_eq!(heard[heard.len() - 3..], [Stage::PutIn, Stage::GoingBack, Stage::OldInPlace]);
    assert_eq!(part.read("was open"), "old ");
}

#[test]
fn what_shows_only_after_the_opening_is_left_to_a_person() {
    let (folder, steps) = (Folder::new("outside"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    part.new = New::BadOutside;
    let (report, _) = run_it(&mut part);
    assert!(matches!(&report.end, End::Undecided { why: Why::Worse(_), loses: Loses::SinceOpened, door: Door::Open, .. }), "{report:?}");
    assert_eq!(record(folder.path()).unwrap().standing, Standing::Waits);
    assert!(record(folder.path()).unwrap().opened_ms.is_some());
    // the person goes back, and that is the only way in which letters are lost
    let (report, _) = with(folder.path(), |turn, bench| back_by_hand(turn, &mut part, bench).unwrap().unwrap());
    assert!(matches!(report.end, End::WentBack { .. }), "{report:?}");
    is_well(&part, "back by hand");
}

#[test]
fn a_part_that_is_not_surely_closed_is_not_touched() {
    for says in [Closed::Open("port 25".into()), Closed::NotKnown("no word".into())] {
        let (folder, steps) = (Folder::new("notshut"), Cell::new(0));
        let mut part = Part::new(folder.path(), &steps);
        part.says = Some(says);
        let (report, heard) = run_it(&mut part);
        assert!(matches!(&report.end, End::StayedOld { why: Why::NotClosed(_) }), "{report:?}");
        assert_eq!(heard, [Stage::Known, Stage::Closing, Stage::OldInPlace]);
        is_well(&part, "not closed");
        assert!(!part.has("copy"));
    }
}

/// It was closed, and with the new version in place nobody knows that any more.
#[test]
fn a_door_that_nobody_knows_counts_what_came_in_before_it_goes_back() {
    for (new, alone, expected) in [(New::Good, BackAlone::AskFirst("?".into()), "done"), (New::BadInside, BackAlone::Yes, "went-back"), (New::BadInside, BackAlone::AskFirst("3 letters".into()), "undecided")] {
        let (folder, steps) = (Folder::new("door"), Cell::new(0));
        let mut part = Part::new(folder.path(), &steps);
        (part.new, part.alone) = (new, alone);
        // broken off as the tests after begin
        assert!(is_cut(|| heard_by(folder.path(), &mut |stage| if stage == Stage::PutIn { std::panic::panic_any("cut") }, |turn, bench| drop(run(turn, &task(), &mut part, bench)))));
        part.says = Some(Closed::NotKnown("no word".into()));
        let report = resume_it(&mut part).unwrap();
        assert_eq!(report.end.word(), expected, "{report:?}");
        match report.end {
            End::Undecided { door, loses, .. } => assert_eq!((door, loses, part.is_open()), (Door::NotKnown, Loses::Said("3 letters".into()), false)),
            End::Done { .. } | End::WentBack { .. } | End::StayedOld { .. } | End::Broken { .. } => is_well(&part, expected),
        }
    }
}

#[test]
fn a_version_that_does_not_open_goes_back_only_when_nothing_came_in() {
    let (folder, steps) = (Folder::new("never"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    part.opens = Opens::Never;
    let (report, _) = run_it(&mut part);
    assert!(matches!(&report.end, End::WentBack { why: Why::NotOpened(_), .. }), "{report:?}");
    is_well(&part, "never answered");

    let (folder, steps) = (Folder::new("unknown"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    part.opens = Opens::NotKnown;
    let (report, _) = run_it(&mut part);
    assert!(matches!(&report.end, End::Undecided { why: Why::NotOpened(_), loses: Loses::PerhapsSinceOpened, door: Door::Closed, .. }), "{report:?}");
    // a person looked, and it opens now
    part.opens = Opens::Well;
    let (report, _) = with(folder.path(), |turn, bench| stay_by_hand(turn, &mut part, bench).unwrap().unwrap());
    assert!(matches!(&report.end, End::Done { .. }), "{report:?}");
    is_well(&part, "opened by hand");
    assert_eq!(part.read("program"), "new");
}

#[test]
fn without_a_copy_nothing_is_changed_and_it_runs_again() {
    let (folder, steps) = (Folder::new("nocopy"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    part.keep_fails = true;
    let (report, _) = run_it(&mut part);
    assert_eq!(report.end, End::StayedOld { why: Why::NoCopy("no room".into()) });
    is_well(&part, "no copy");
}

#[test]
fn a_way_back_that_fails_is_said_and_stays_closed() {
    let (folder, steps) = (Folder::new("noback"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    (part.new, part.back_fails) = (New::BadInside, true);
    let (report, _) = run_it(&mut part);
    assert!(matches!(&report.end, End::Broken { back, door: Door::Closed, copy: Some(_), .. } if back.contains("disk is gone")), "{report:?}");
    // the next update is refused until this one is over
    let (again, _) = with(folder.path(), |turn, bench| run(turn, &task(), &mut part, bench));
    assert!(matches!(again, Err(NotBegun::Unfinished(_))));
    part.back_fails = false;
    let report = resume_it(&mut part).unwrap();
    assert!(matches!(report.end, End::WentBack { why: Why::Decided(_), .. }), "{report:?}");
    is_well(&part, "back at last");
}

/// The run is killed as each stage begins, for every kind of new version; then it goes on without anybody.
#[test]
fn a_run_that_is_killed_in_any_stage_ends_by_itself() {
    let mut cuts = Vec::new();
    for stays_open in [false, true] {
        for (new, opens) in [(New::Good, Opens::Well), (New::BadInside, Opens::Well), (New::Good, Opens::Never)] {
            for stage in stages() {
                let about = format!("{} of {new:?} {opens:?}, stays open: {stays_open}", stage.word());
                let (folder, steps) = (Folder::new("kill"), Cell::new(0));
                let mut part = Part::new(folder.path(), &steps);
                (part.new, part.opens, part.stays_open) = (new, opens, stays_open);
                let cut = is_cut(|| heard_by(folder.path(), &mut |now| if now == stage { std::panic::panic_any("cut") }, |turn, bench| drop(run(turn, &task(), &mut part, bench))));
                if !cut {
                    continue;
                }
                cuts.push(stage);
                // the old version was whole before the cut: what came in to it since is kept
                let came = part.read("letters");
                let report = resume_it(&mut part).unwrap();
                assert!(report.end.is_over(), "{about}: {report:?}");
                is_well(&part, &about);
                if stage == Stage::OldInPlace {
                    assert!(part.read("letters").starts_with(&came), "{about}: letters are gone");
                }
            }
        }
    }
    for stage in stages() {
        assert!(cuts.contains(&stage), "no run was killed in {}", stage.word());
    }
}

/// The power goes at every step once, for a good and for a broken version, and once more at every step while it is taken up.
#[test]
fn a_cut_at_any_moment_leaves_a_version_that_works() {
    let mut cuts = 0;
    for (new, stays_open) in [(New::Good, false), (New::BadInside, false), (New::Good, true), (New::BadInside, true)] {
        for first in 0..40 {
            for second in std::iter::once(None).chain((0..16).map(Some)) {
                let about = format!("cut at {first} and {second:?}, {new:?}, stays open: {stays_open}");
                let (folder, steps) = (Folder::new("cut"), Cell::new(0));
                let mut part = Part::new(folder.path(), &steps);
                (part.new, part.stays_open, part.cut_at) = (new, stays_open, Some(first));
                if !is_cut(|| drop(run_it(&mut part))) {
                    continue;
                }
                cuts += 1;
                if second.is_some() {
                    part.steps.set(0);
                    part.cut_at = second;
                    is_cut(|| drop(resume_it(&mut part)));
                }
                part.cut_at = None;
                let report = resume_it(&mut part);
                assert!(report.as_ref().is_none_or(|report| report.end.is_over()), "{about}: {report:?}");
                is_well(&part, &about);
            }
        }
    }
    assert!(cuts > 400, "only {cuts} cuts");
}

/// Once the old version may have taken something, no start puts the copy over it.
#[test]
fn the_copy_is_never_put_back_twice() {
    let (folder, steps) = (Folder::new("twice"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    part.new = New::BadInside;
    let cut = |part: &mut Part<'_>, first: bool| {
        let heard = &mut |stage: Stage| if stage == Stage::OldInPlace && first { std::panic::panic_any("cut") };
        is_cut(|| heard_by(folder.path(), heard, |turn, bench| drop(if first { run(turn, &task(), part, bench).map(Some) } else { resume(turn, part, bench) })))
    };
    assert!(cut(&mut part, true));
    // the old version came up and took letters, then the power went again
    fs::write(folder.path().join("runs"), "").unwrap();
    let _ = fs::remove_file(folder.path().join("shut"));
    part.write("letters", "abc");
    assert!(!cut(&mut part, false));
    assert!(part.read("letters").starts_with("abc"));
    is_well(&part, "twice");
}

#[test]
fn a_step_that_never_ends_is_given_up() {
    // the tests after are killed again and again
    let (folder, steps) = (Folder::new("often"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    let kill = |part: &mut Part<'_>| is_cut(|| heard_by(folder.path(), &mut |stage| if stage == Stage::PutIn { std::panic::panic_any("cut") }, |turn, bench| drop(resume(turn, part, bench))));
    assert!(is_cut(|| heard_by(folder.path(), &mut |stage| if stage == Stage::PutIn { std::panic::panic_any("cut") }, |turn, bench| drop(run(turn, &task(), &mut part, bench)))));
    assert!(kill(&mut part));
    assert_eq!(record(folder.path()).unwrap().starts, 2);
    let report = resume_it(&mut part).unwrap();
    assert!(matches!(&report.end, End::WentBack { why: Why::TooOften(Stage::PutIn), .. }), "{report:?}");
    is_well(&part, "too often");

    // one that ran out of time and has another way is not begun again; one without another way is
    let (folder, steps) = (Folder::new("late"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    for (stage, end) in [(Stage::PutIn, "went-back"), (Stage::Opening, "done"), (Stage::Opened, "done")] {
        part.write("program", "new");
        part.write("copy", "old");
        part.write("copy of letters", "");
        let mut before = Findings::default();
        before.note("job", Finding::Works);
        assert!(before.keep_fact("key", "k"));
        let journal = Journal { stage, starts: 1, late: true, gate: Gate::Shut, before, copy: Some("copy".into()), ..Journal::new("p", "old", "new", 1) };
        Place::new(&folder.path().join("state")).write(&journal).unwrap();
        part.write("runs", "");
        part.write("shut", "");
        let report = resume_it(&mut part).unwrap();
        assert_eq!(report.end.word(), end, "{report:?}");
        assert_eq!(record(folder.path()), None);
    }
}

/// A run that is killed at the start of `stage`, again and again: what the starts before the last one told, and the end of the last one.
fn killed_for_ever<'a>(folder: &'a Path, steps: &'a Cell<u32>, stage: Stage, opens: Opens) -> (Part<'a>, Report) {
    let mut part = Part::new(folder, steps);
    part.write("copy", "old");
    part.write("copy of letters", "");
    if stage != Stage::Opened {
        part.write("shut", "");
    }
    part.write("program", if stage == Stage::OldInPlace { "old" } else { "new" });
    let mut before = Findings::default();
    before.note("job", Finding::Works);
    assert!(before.keep_fact("key", "k"));
    let journal = Journal { stage, starts: 1, gate: Gate::Shut, before, copy: Some("copy".into()), why: Some("bad".into()), ..Journal::new("p", "old", "new", 1) };
    Place::new(&folder.join("state")).write(&journal).unwrap();
    for start in 2..=stage.most_starts() {
        part.steps.set(0);
        part.cut_at = Some(0);
        assert!(is_cut(|| drop(resume_it(&mut part))), "{} {start}", stage.word());
        assert_eq!(part.told.len(), usize::from(start >= TOLD_AT), "{} {start}", stage.word());
    }
    part.cut_at = None;
    part.opens = opens;
    let report = resume_it(&mut part).unwrap();
    (part, report)
}

/// Closed for ever without a word is the one wrong end: after the last start what passed its tests is opened, and else a person has the line to type.
#[test]
fn a_part_that_gets_nowhere_is_opened_or_says_what_to_type() {
    for (stage, opens, door) in [
        (Stage::Opening, Opens::Well, Door::Open),
        (Stage::Opened, Opens::Well, Door::Open),
        (Stage::OldInPlace, Opens::Well, Door::Open),
        (Stage::Opening, Opens::NotKnown, Door::Closed),
        (Stage::GoingBack, Opens::Well, Door::Closed),
    ] {
        let (folder, steps) = (Folder::new("nowhere"), Cell::new(0));
        let (part, report) = killed_for_ever(folder.path(), &steps, stage, opens);
        let (End::Undecided { door: at, to_type, .. } | End::Broken { door: at, to_type, .. }) = &report.end else { panic!("{}: {report:?}", stage.word()) };
        assert_eq!((*at, to_type.as_str()), (door, "part go-on"), "{}: {report:?}", stage.word());
        assert_eq!(part.is_open(), door == Door::Open, "{}", stage.word());
        assert_eq!(part.told, [Trouble { stage, starts: TOLD_AT, to_type: "part go-on".into() }], "told once");
        assert_eq!(part.ends, [report.end.clone()]);
        assert_eq!(record(folder.path()).unwrap().standing, Standing::Waits);
    }
}

/// Only the variable of the test below makes this one do something: it hangs in the tests after.
#[test]
fn hangs_when_it_is_told_to() {
    let Some(folder) = std::env::var_os("AZLIN_UPDATE_FLOW_HANGS").map(PathBuf::from) else { return };
    let steps = Cell::new(0);
    let mut part = Part::new(&folder, &steps);
    struct Hangs<'a, 'b>(&'a mut Part<'b>);
    impl Hands for Hangs<'_, '_> {
        fn begins(&mut self, journal: &Journal) {
            self.0.begins(journal);
        }
        fn limit(&self, _stage: Stage) -> Duration {
            Duration::from_secs(2)
        }
        fn test(&mut self, when: When, before: &Findings) -> Findings {
            if when == When::After {
                std::thread::sleep(Duration::from_secs(60));
            }
            self.0.test(when, before)
        }
        fn may_begin(&mut self, before: &Findings) -> Result<(), Said> {
            self.0.may_begin(before)
        }
        fn close(&mut self) -> Closed {
            self.0.close()
        }
        fn closed(&mut self) -> Closed {
            self.0.closed()
        }
        fn keep(&mut self) -> Result<String, Said> {
            self.0.keep()
        }
        fn put_in(&mut self) -> Result<(), Said> {
            self.0.put_in()
        }
        fn put_back(&mut self) -> Result<(), Said> {
            self.0.put_back()
        }
        fn start_old(&mut self) -> Result<(), Said> {
            self.0.start_old()
        }
        fn open(&mut self) -> Opened {
            self.0.open()
        }
        fn back_alone(&mut self) -> BackAlone {
            self.0.back_alone()
        }
        fn to_type(&self) -> String {
            self.0.to_type()
        }
        fn trouble(&mut self, trouble: &Trouble) {
            self.0.trouble(trouble);
        }
        fn tidy(&mut self, end: &End) {
            self.0.tidy(end);
        }
    }
    let place = Place::new(&folder.join("state"));
    let turn = lock::take(&folder.join("state")).unwrap();
    let report = run(&turn, &task(), &mut Hangs(&mut part), &mut Bench { place: &place, clock: &|| 1, on: &mut |_| {}, overtime: Overtime::EndsProcess }).unwrap();
    panic!("the process goes on: {report:?}");
}

#[test]
fn a_step_that_hangs_ends_the_run_and_the_next_start_goes_back() {
    let (folder, steps) = (Folder::new("hangs"), Cell::new(0));
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "flow::tests::hangs_when_it_is_told_to", "--test-threads=1"])
        .env("AZLIN_UPDATE_FLOW_HANGS", folder.path())
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(LATE_EXIT));
    let journal = record(folder.path()).unwrap();
    assert_eq!((journal.stage, journal.late), (Stage::PutIn, true));
    // the files of the other process, not new ones
    let mut part = Part { folder: folder.path(), new: New::Good, opens: Opens::Well, stays_open: false, says: None, alone: BackAlone::Yes, cut_at: None, steps: &steps, refuses: None, keep_fails: false, back_fails: false, ends: Vec::new(), told: Vec::new() };
    let report = resume_it(&mut part).unwrap();
    assert!(matches!(&report.end, End::WentBack { why: Why::Late(Stage::PutIn), .. }), "{report:?}");
    is_well(&part, "late");
}

#[test]
fn a_version_that_was_used_is_not_taken_back_alone() {
    let (folder, steps) = (Folder::new("used"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    (part.new, part.stays_open) = (New::BadInside, true);
    assert!(is_cut(|| heard_by(folder.path(), &mut |stage| if stage == Stage::PutIn { std::panic::panic_any("cut") }, |turn, bench| drop(run(turn, &task(), &mut part, bench)))));
    part.alone = BackAlone::AskFirst("3 orders".into());
    let report = resume_it(&mut part).unwrap();
    assert!(matches!(&report.end, End::Undecided { loses: Loses::Said(what), door: Door::Open, .. } if what.to_string() == "3 orders"), "{report:?}");
    assert_eq!(part.read("program"), "new");
    // it still waits, and the person goes back
    let (report, _) = with(folder.path(), |turn, bench| back_by_hand(turn, &mut part, bench).unwrap().unwrap());
    assert!(matches!(report.end, End::WentBack { .. }), "{report:?}");
    is_well(&part, "used");
}

/// A mail server without a mailbox for tests, for example: it is refused while it is still open and unchanged.
#[test]
fn a_part_that_is_not_ready_stays_open_and_as_it_was() {
    let (folder, steps) = (Folder::new("refused"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    let why = Said::key("mail-no-test-mailbox", "the server has no mailbox for tests");
    part.refuses = Some(why.clone());
    let (report, heard) = run_it(&mut part);
    assert_eq!(report.end, End::StayedOld { why: Why::NotReady(why) });
    assert_eq!(heard, [Stage::Known]);
    assert!(part.is_open() && !part.has("shut") && !part.has("copy"));
    assert_eq!((part.read("program").as_str(), record(folder.path())), ("old", None));
    // with its mailbox the next try goes through
    part.refuses = None;
    assert!(matches!(run_it(&mut part).0.end, End::Done { .. }));
}

#[test]
fn a_person_can_stay_with_the_new_version() {
    let (folder, steps) = (Folder::new("stay"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    (part.new, part.stays_open) = (New::BadInside, true);
    assert!(is_cut(|| heard_by(folder.path(), &mut |stage| if stage == Stage::PutIn { std::panic::panic_any("cut") }, |turn, bench| drop(run(turn, &task(), &mut part, bench)))));
    let (report, _) = with(folder.path(), |turn, bench| stay_by_hand(turn, &mut part, bench).unwrap().unwrap());
    assert!(matches!(&report.end, End::Done { tests, .. } if tests.worse.iter().map(|one| one.name.as_str()).eq(["job", "port"])), "{report:?}");
    assert_eq!((part.read("program").as_str(), record(folder.path())), ("new", None));
}

/// Where the record cannot be written, what was opened is never taken for closed.
#[test]
fn a_disk_that_takes_no_line_opens_nothing_new() {
    let (folder, steps) = (Folder::new("full"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    let state = folder.path().join("state");
    // a folder in the place of the file that is written first: from the tests after on, no line gets to the disk
    let mut on = |stage| {
        if stage == Stage::PutIn {
            fs::create_dir_all(state.join("update.json.part")).unwrap();
        }
    };
    let report = heard_by(folder.path(), &mut on, |turn, bench| run(turn, &task(), &mut part, bench).unwrap());
    // the copy is back, and nobody wrote that down: opened, the next start would put it back once more
    assert!(matches!(&report.end, End::Broken { why: Why::Disk(_), door: Door::Closed, .. }), "{report:?}");
    assert!(matches!(report.record, Record::NotWritten(_)));
    assert_eq!((part.read("program").as_str(), part.is_open()), ("old", false));
    fs::remove_dir(state.join("update.json.part")).unwrap();
    let report = resume_it(&mut part).unwrap();
    assert!(report.end.is_over(), "{report:?}");
    is_well(&part, "the disk is well again");
}

#[test]
fn a_record_that_cannot_be_read_stops_the_next_update() {
    let (folder, steps) = (Folder::new("unread"), Cell::new(0));
    let mut part = Part::new(folder.path(), &steps);
    fs::create_dir_all(folder.path().join("state")).unwrap();
    fs::write(folder.path().join("state/update.json"), "?").unwrap();
    let (got, _) = with(folder.path(), |turn, bench| run(turn, &task(), &mut part, bench));
    assert!(matches!(got, Err(NotBegun::Unreadable(_))));
    let (got, _) = with(folder.path(), |turn, bench| resume(turn, &mut part, bench));
    assert!(matches!(got, Err(NotBegun::Unreadable(_))));
    assert_eq!(part.read("program"), "old");
}
