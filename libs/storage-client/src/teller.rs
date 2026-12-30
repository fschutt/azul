//! Who tells it: for a question whose answer the caller checks himself.
//!
//! A client stays at the server that has answered it last. That is quick, and it is wrong when just this server shows something old. Example: the
//! disk of server 2 came back from a copy of Friday. The laptop beside it reads Friday's list of the members and refuses it. If it asked server 2
//! once more, it would hear Friday's list for ever. So the laptop keeps a [`Teller`] while it reads, says that it doubts the answer, and the next
//! question goes to another server.

use crate::{
    fault::{Lost, NotDone},
    never::NoWord,
    node::NodeId,
    nodes::Whom,
};

/// How many servers may give an answer that is none.
const ROUNDS: usize = 3;

/// The server that tells a caller one thing, and those whose word he has doubted before. A caller begins with an empty one for each thing that he
/// reads.
///
/// ```no_run
/// # use azlin_client::{Client, NotDone, Teller, TeamPart};
/// # async fn example(client: &Client, is_newer: impl Fn(&TeamPart) -> bool) -> Result<Option<TeamPart>, NotDone> {
/// # let (account, from) = (azlin_seams::AccountId::from_bytes([1; 16]), azlin_seams::ChainSeq::MIN);
/// let mut teller = Teller::default();
/// for _ in 0..3 {
///     let part = client.team_log_by(account, from, azlin_wire::verbs::Reading::Member, &mut teller).await?;
///     if is_newer(&part) {
///         return Ok(Some(part));
///     }
///     teller.doubt();
/// }
/// Ok(None) // three servers say the same
/// # }
/// ```
#[derive(Clone, Debug, Default)]
pub struct Teller {
    last: Option<NodeId>,
    doubted: Vec<NodeId>,
}

impl Teller {
    /// The caller does not go by the last answer. The next question goes to another server. Only when no other one answers, or all of them were
    /// doubted, it goes to one of these again.
    pub fn doubt(&mut self) {
        if let Some(last) = self.last.take() {
            if !self.doubted.contains(&last) {
                self.doubted.push(last);
            }
        }
    }

    pub(crate) fn whom(&self) -> Whom {
        if self.doubted.is_empty() {
            Whom::Anybody
        } else {
            Whom::LastThese(self.doubted.clone())
        }
    }

    pub(crate) fn has_answered(&mut self, node: NodeId) {
        self.last = Some(node);
    }

    /// Whether another server is asked after this. It is, when the answer was none and the next server may have a right one: bytes that nobody can
    /// read, or a document with a signature that does not count. A storage with one server is asked once more.
    pub(crate) fn asks_another(&mut self, why: &NotDone) -> bool {
        let is_no_answer = match why {
            NotDone::NoAnswer(Lost::Odd)
            | NotDone::NoWord(NoWord::OtherKey | NoWord::Refused(_) | NoWord::NotFresh(_)) => true,
            NotDone::NoAnswer(
                Lost::Late
                | Lost::Ended
                | Lost::Cut
                | Lost::TooLong
                | Lost::NotSaid
                | Lost::Earlier,
            )
            | NotDone::NoWord(
                NoWord::NotSigned
                | NoWord::NoKey(_)
                | NoWord::NoTime
                | NoWord::ThereIsOne { .. }
                | NoWord::Contradicts,
            )
            | NotDone::NoNode(_)
            | NotDone::Refused(_)
            | NotDone::NoRightAnyMore
            | NotDone::Later { .. }
            | NotDone::Unknown(_)
            | NotDone::Map(_)
            | NotDone::NoMapYet
            | NotDone::Stopped
            | NotDone::Disk(_) => false,
        };
        is_no_answer && self.goes_to_another()
    }

    /// Doubts the last answer, and says whether another server is asked after it. After [`ROUNDS`] of them it is not.
    pub(crate) fn goes_to_another(&mut self) -> bool {
        let is_new = self.last.is_some_and(|last| !self.doubted.contains(&last));
        if !is_new || self.doubted.len() + 1 >= ROUNDS {
            return false;
        }
        self.doubt();
        true
    }
}

#[cfg(test)]
#[path = "teller_test.rs"]
mod tests;
