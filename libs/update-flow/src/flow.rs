//! The order of an update, and what happens when it was broken off.

use crate::{
    check::{compare, short, Comparison, Findings, Worse},
    journal::{Journal, Place, Stage, FORMAT},
    lock::Turn,
};

/// Which round of tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// The old version runs.
    Before,
    /// The new version is in place.
    After,
    /// The old version is back.
    Back,
}

/// Whether the copy may be put back without asking a person, when an update was broken off.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum BackAlone {
    /// Nothing was written since the copy, or nothing that the copy does not hold.
    Yes,
    /// Going back loses something: what.
    AskFirst(String),
}

/// What a kind of part does in each step. Every step can come twice, because an update that was broken off is taken up again.
pub trait Hands {
    /// Tests the version that is in place.
    fn test(&mut self, when: When) -> Findings;
    /// Keeps a copy of all that [`Hands::put_in`] changes. The answer names its place.
    ///
    /// # Errors
    ///
    /// There is no whole copy: nothing is changed.
    fn keep(&mut self) -> Result<String, String>;
    /// Puts the new version in and starts it.
    ///
    /// # Errors
    ///
    /// Why. The new version may be in place in part: [`Hands::take_back`] comes next.
    fn put_in(&mut self) -> Result<(), String>;
    /// Puts the copy back and starts the old version. It may find the old version in place already.
    ///
    /// # Errors
    ///
    /// The old version is not back.
    fn take_back(&mut self) -> Result<(), String>;
    /// Asked when an update is taken up again after its new version was in place.
    fn back_alone(&mut self) -> BackAlone;
    /// The update is over: what only it needed can go. The copy stays when the new version runs.
    fn tidy(&mut self, end: &End);
}

/// Why an update went back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The new version could not be put in.
    NotPutIn(String),
    /// These tests are worse than before.
    Worse(Vec<Worse>),
    /// The update was broken off while the new version was being put in.
    BrokenOff,
    /// An earlier run had decided it, with these words.
    Decided(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::NotPutIn(why) => write!(f, "the new version could not be put in: {why}"),
            Why::Worse(worse) => {
                for (at, one) in worse.iter().take(5).enumerate() {
                    write!(f, "{}{one}", if at == 0 { "" } else { "; " })?;
                }
                if worse.len() > 5 {
                    write!(f, "; and {} more", worse.len() - 5)?;
                }
                Ok(())
            }
            Why::BrokenOff => write!(f, "the update was broken off while the new version was put in"),
            Why::Decided(why) => write!(f, "{why}"),
        }
    }
}

/// How an update ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum End {
    /// The new version runs, and nothing is worse than before.
    Done { copy: String, tests: Comparison },
    /// Nothing was changed: why.
    StayedOld { why: String },
    /// The old version runs again, as well as before.
    WentBack { why: Why, tests: Comparison },
    /// The new version is in place and something is worse, and going back would lose `loses`. A person chooses.
    Undecided { why: Why, copy: String, loses: String },
    /// The old version could not be put back, or it is worse than it was. A person has to look.
    Broken { why: Why, back: String, copy: String },
}

impl End {
    /// The word in the JSON of the command lines.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            End::Done { .. } => "done",
            End::StayedOld { .. } => "stayed-old",
            End::WentBack { .. } => "went-back",
            End::Undecided { .. } => "undecided",
            End::Broken { .. } => "broken",
        }
    }

    /// Whether the update is over. The record of one that waits for a person stays on the disk.
    #[must_use]
    pub const fn is_over(&self) -> bool {
        match self {
            End::Done { .. } | End::StayedOld { .. } | End::WentBack { .. } => true,
            End::Undecided { .. } | End::Broken { .. } => false,
        }
    }
}

/// Whether the record of the update is as it should be.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Record {
    Kept,
    /// The end stands, and the disk did not take it: why. [`resume`] looks at the update once more.
    NotWritten(String),
}

/// The end with its record and the time of each step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Report {
    pub part: String,
    pub from: String,
    pub to: String,
    pub end: End,
    pub record: Record,
    /// Each stage with the milliseconds that it took.
    pub took: Vec<(Stage, u64)>,
}

/// What is updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub part: String,
    pub from: String,
    pub to: String,
}

/// Why no update was begun, or none was taken up.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NotBegun {
    /// One was broken off: it is taken up first ([`resume`]).
    Unfinished(Box<Journal>),
    /// The record of an earlier one cannot be read, so nobody knows what is in place.
    Unreadable(String),
}

impl std::fmt::Display for NotBegun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotBegun::Unfinished(journal) => write!(f, "the update of {} from {} to {} was broken off ({})", journal.part, journal.from, journal.to, journal.stage.word()),
            NotBegun::Unreadable(why) => write!(f, "it is not known how the last update ended: {why}"),
        }
    }
}

/// What an update has at hand besides its [`Hands`].
pub struct Bench<'a> {
    pub place: &'a Place,
    /// Milliseconds since 1970.
    pub clock: &'a dyn Fn() -> u64,
    /// Hears of every stage as it begins.
    pub on: &'a mut dyn FnMut(Stage),
}

impl Bench<'_> {
    /// Writes the stage down, then says it.
    fn step(&mut self, journal: &mut Journal, stage: Stage) -> Result<(), String> {
        journal.stage = stage;
        journal.times.push((stage, (self.clock)()));
        self.place.write(journal)?;
        (self.on)(stage);
        Ok(())
    }

    fn end(&self, journal: &Journal, end: End, hands: &mut dyn Hands) -> Report {
        let now = (self.clock)();
        let record = if end.is_over() {
            match self.place.clear() {
                Ok(()) => Record::Kept,
                Err(why) => Record::NotWritten(why),
            }
        } else {
            Record::Kept
        };
        hands.tidy(&end);
        let ends = journal.times.iter().skip(1).map(|(_, at)| *at).chain([now]);
        let took = journal.times.iter().zip(ends).map(|((stage, began), ended)| (*stage, ended.saturating_sub(*began))).collect();
        Report { part: journal.part.clone(), from: journal.from.clone(), to: journal.to.clone(), end, record, took }
    }
}

/// Updates one part. `_turn` is the proof that no other update runs on this machine.
///
/// # Errors
///
/// [`NotBegun`]: an earlier update is not over.
pub fn run(_turn: &Turn, task: &Task, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Report, NotBegun> {
    match bench.place.read() {
        Ok(None) => {}
        Ok(Some(journal)) => return Err(NotBegun::Unfinished(Box::new(journal))),
        Err(why) => return Err(NotBegun::Unreadable(why)),
    }
    let mut journal = Journal {
        format: FORMAT,
        part: task.part.clone(),
        from: task.from.clone(),
        to: task.to.clone(),
        stage: Stage::Known,
        began_ms: (bench.clock)(),
        times: Vec::new(),
        before: Findings::default(),
        copy: None,
        why: None,
    };
    if let Err(why) = prepare(&mut journal, hands, bench) {
        return Ok(bench.end(&journal, End::StayedOld { why }, hands));
    }
    if let Err(why) = hands.put_in() {
        return Ok(go_back(journal, Why::NotPutIn(short(&why)), hands, bench));
    }
    Ok(judge(journal, hands, bench, &BackAlone::Yes))
}

/// All that comes before the first change.
fn prepare(journal: &mut Journal, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<(), String> {
    bench.step(journal, Stage::Known)?;
    journal.before = hands.test(When::Before);
    bench.step(journal, Stage::TestedBefore)?;
    journal.copy = Some(hands.keep()?);
    bench.step(journal, Stage::CopyKept)?;
    bench.step(journal, Stage::PuttingIn)
}

/// The new version is in place: tests it, and goes back when it is worse than the old one was.
fn judge(mut journal: Journal, hands: &mut dyn Hands, bench: &mut Bench<'_>, alone: &BackAlone) -> Report {
    if let Err(why) = bench.step(&mut journal, Stage::PutIn) {
        // without this line on the disk a power cut now takes a good version back; a full disk is no place for a new version either
        return go_back(journal, Why::NotPutIn(short(&why)), hands, bench);
    }
    let tests = compare(&journal.before, &hands.test(When::After));
    if tests.worse.is_empty() {
        let copy = journal.copy.clone().unwrap_or_default();
        return bench.end(&journal, End::Done { copy, tests }, hands);
    }
    let why = Why::Worse(tests.worse);
    match alone {
        BackAlone::Yes => go_back(journal, why, hands, bench),
        BackAlone::AskFirst(loses) => {
            let copy = journal.copy.clone().unwrap_or_default();
            bench.end(&journal, End::Undecided { why, copy, loses: loses.clone() }, hands)
        }
    }
}

fn go_back(mut journal: Journal, why: Why, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Report {
    journal.why = Some(short(&why.to_string()));
    // a disk that does not take the line stops no way back: the stage before leads here as well
    let noted = bench.step(&mut journal, Stage::GoingBack).err();
    let copy = journal.copy.clone().unwrap_or_default();
    if let Err(back) = hands.take_back() {
        let back = noted.map_or_else(|| short(&back), |disk| short(&format!("{back}; {disk}")));
        return bench.end(&journal, End::Broken { why, back, copy }, hands);
    }
    let tests = compare(&journal.before, &hands.test(When::Back));
    if tests.worse.is_empty() {
        return bench.end(&journal, End::WentBack { why, tests }, hands);
    }
    let back = short(&Why::Worse(tests.worse).to_string());
    bench.end(&journal, End::Broken { why, back, copy }, hands)
}

/// Takes up the update that was broken off; `None` when there is none.
///
/// Before the new version was put in, nothing had changed and the update is thrown away. Broken off in the middle of it, the old version comes back. When
/// it was in place it is tested now.
///
/// # Errors
///
/// [`NotBegun::Unreadable`].
pub fn resume(_turn: &Turn, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Option<Report>, NotBegun> {
    let Some(journal) = bench.place.read().map_err(NotBegun::Unreadable)? else { return Ok(None) };
    Ok(Some(match journal.stage {
        Stage::Known | Stage::TestedBefore | Stage::CopyKept => bench.end(&journal, End::StayedOld { why: "the update was broken off before anything was changed".to_string() }, hands),
        Stage::PuttingIn => match hands.back_alone() {
            BackAlone::Yes => go_back(journal, Why::BrokenOff, hands, bench),
            // it was put in and used, and only the line about it is missing
            ask @ BackAlone::AskFirst(_) => judge(journal, hands, bench, &ask),
        },
        Stage::PutIn => {
            let alone = hands.back_alone();
            judge(journal, hands, bench, &alone)
        }
        Stage::GoingBack => {
            let why = Why::Decided(journal.why.clone().unwrap_or_default());
            go_back(journal, why, hands, bench)
        }
    }))
}

/// A person decided to go back: from an update that waits for the decision, or from one whose way back failed. `None` when there is none.
///
/// # Errors
///
/// [`NotBegun::Unreadable`].
pub fn back_by_hand(_turn: &Turn, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Option<Report>, NotBegun> {
    let Some(journal) = bench.place.read().map_err(NotBegun::Unreadable)? else { return Ok(None) };
    if journal.stage < Stage::PuttingIn {
        return resume(_turn, hands, bench);
    }
    let why = Why::Decided(journal.why.clone().unwrap_or_else(|| "a person chose it".to_string()));
    Ok(Some(go_back(journal, why, hands, bench)))
}

/// A person decided to stay with the new version, although something is worse than before. `None` when no update waits for that.
///
/// # Errors
///
/// [`NotBegun::Unreadable`].
pub fn stay_by_hand(_turn: &Turn, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Option<Report>, NotBegun> {
    let Some(journal) = bench.place.read().map_err(NotBegun::Unreadable)? else { return Ok(None) };
    if journal.stage != Stage::PutIn {
        return Ok(None);
    }
    let tests = compare(&journal.before, &hands.test(When::After));
    let copy = journal.copy.clone().unwrap_or_default();
    Ok(Some(bench.end(&journal, End::Done { copy, tests }, hands)))
}

#[cfg(test)]
#[path = "flow_test.rs"]
pub(crate) mod tests;
