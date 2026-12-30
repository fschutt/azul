//! A server's way through the log as a small model, with the real [`Guard`], for simulations. The real loop is the state machine of the
//! node; it asks the same guard.

use azlin_regbase::LogIndex;

use crate::crashloop::MarkerStore;
use crate::entry::EntryHash;
use crate::guard::{Guard, GuardError, LeftAlone, PassOver, Step};
use crate::skip::SkipStore;

/// The program died while it applied an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Died;

/// The state that entries are applied to. What it holds lasts, like a database on a disk.
pub trait Applier {
    /// The last entry that is committed in it.
    fn applied(&self) -> LogIndex;

    /// Applies an entry and commits it with its number.
    ///
    /// # Errors
    /// The program died, and no part of the entry is there.
    fn apply(&mut self, index: LogIndex, entry: &[u8]) -> Result<(), Died>;

    /// Writes that an entry was passed over, and moves the number, in one step.
    fn pass_over(&mut self, skip: &PassOver);
}

/// How one run of the program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEnd {
    /// All entries of the log are behind it.
    CaughtUp,
    /// The program died at this entry. Whoever watches it starts it again.
    Died { at: LogIndex },
    /// The server runs and leaves this entry alone.
    Stuck(LeftAlone),
    /// The guard gave no answer, and no entry was applied after that.
    Refused(GuardError),
}

/// Applies the entries behind the last one of `state`: `log` holds them from number 1 on. A start of the program is a new [`Guard`].
pub fn go_on<A: Applier, N: MarkerStore, K: SkipStore>(
    state: &mut A,
    guard: &mut Guard<N, K>,
    log: &[Vec<u8>],
) -> RunEnd {
    for (index, entry) in (1..).map(LogIndex::new).zip(log) {
        if index <= guard.applied() {
            continue;
        }
        match guard.before(index, EntryHash::of(entry)) {
            Err(why) => return RunEnd::Refused(why),
            Ok(Step::Stuck(stuck)) => return RunEnd::Stuck(stuck),
            Ok(Step::PassOver(skip)) => state.pass_over(&skip),
            Ok(Step::Apply) => {
                if state.apply(index, entry).is_err() {
                    return RunEnd::Died { at: index };
                }
            }
        }
        if let Err(why) = guard.done() {
            return RunEnd::Refused(why);
        }
    }
    RunEnd::CaughtUp
}
