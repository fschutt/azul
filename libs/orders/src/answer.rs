//! What came of an order.

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{Digest, Number, Role};

/// The end of an order. `D` is what it answers when it was carried out, `N` the reasons of the program.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ended<D, N> {
    /// Carried out, and looked at afterwards.
    Done(D),
    /// Not begun, for a reason that every program has. Nothing was changed.
    Refused(Refusal),
    /// Not begun, for a reason of this program. Nothing was changed.
    No(N),
    /// Begun and not brought to its end.
    Stopped { why: N, left: Left },
    /// Whether it was carried out is not known. The app shows that and does not send the order again by itself.
    NotKnown(Unsure),
}

/// Something that was read on the machine, or could not be.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Seen<T> {
    Known(T),
    NotKnown,
}

/// What an order that stopped on the way left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Left {
    /// Everything is as it was before the order.
    AsBefore,
    /// A part of the change is there.
    Changed,
    /// It could not be found out.
    NotKnown,
}

/// Why nobody can say how an order ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unsure {
    /// The connection ended before an answer came.
    NoAnswer,
    /// What came is no answer of this version.
    NoSuchAnswer,
    /// The program changed something and could not read afterwards whether the change holds.
    NotSeen,
}

/// Why a program does not begin an order. All programs have these reasons in common.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// The program does not run as root.
    NotRoot,
    /// The machine has no owner yet.
    NotClaimed,
    /// No key in the list of this machine signed it.
    NotSigned,
    /// The key that signed it is in the list, and its role may not give this order.
    NotAllowed { needs: Role },
    /// It is for another machine, or for this one before it was set up again.
    OtherServer,
    /// It is for another program.
    OtherProgram { have: String },
    /// The program here speaks another version of the list of orders.
    OtherVersion { have: u32 },
    /// An order with this number or a higher one was here already.
    Used { last: Number },
    /// Its number is far above the last one ([`crate::Number::AHEAD_MOST`]). Nobody who counts gets there. An order with the highest number of all would
    /// otherwise be the last one that this machine ever takes, from anybody.
    TooFar { last: Number },
    /// Another order is being carried out, and it did not end in time.
    Busy,
    /// New settings wait for a yes ([`crate::frame::Order::Keep`]), and until then nothing else is changed.
    Waiting { of: Number },
    /// This part of the order could not be read.
    Unreadable(Part),
    /// The attached file is another one than the signed order says.
    OtherFile { found: Digest },
    /// The attached file is larger than a program takes, or there is no room for it.
    NoRoom,
    /// The disk of the machine takes no writing, so there is no place for the attached file.
    ReadOnly,
    /// The disk of the machine answered with an error when the attached file was written.
    DiskFailed,
    /// The files in which the program keeps the list of keys and the last number are damaged or were changed by others. It does nothing until a person
    /// has looked at them.
    State(StatePart),
    /// The program could not give up the rights that this order does not need.
    RightsStay,
}

/// The part of an order that did not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    Envelope,
    Address,
    Order,
    File,
    /// The input ended too early.
    Cut,
}

/// The file of the program that is damaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StatePart {
    /// The folder is missing in part, or somebody else than root can write in it.
    Folder,
    /// The list of keys.
    Keys,
    LastOrder,
    /// The settings from before a change that waits for a yes.
    Undo,
    Lock,
}

const ANSWER: &str = "AZANSWER1 ";

/// The line that the program prints. `None` when the value has no JSON form.
#[must_use]
pub fn answer_line<T: Serialize>(answer: &T) -> Option<String> {
    serde_json::to_string(answer).ok().map(|json| format!("{ANSWER}{json}\n"))
}

/// Why there is no answer in what a machine printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    /// No line of it is an answer.
    None,
    /// There is one, and it is none of the expected kind.
    Unreadable,
}

impl From<NoAnswer> for Unsure {
    fn from(not: NoAnswer) -> Unsure {
        match not {
            NoAnswer::None => Unsure::NoAnswer,
            NoAnswer::Unreadable => Unsure::NoSuchAnswer,
        }
    }
}

/// Whether a program of ours answered in what the machine printed. Somebody who sent something else than an order, for example a script, learns from it that
/// the key opens only this program there.
#[must_use]
pub fn is_answer(printed: &[u8]) -> bool {
    printed.split(|byte| *byte == b'\n').any(|line| line.starts_with(ANSWER.as_bytes()))
}

/// Finds the answer in what the machine printed. Other lines are passed over: a `.bashrc` of root can print a greeting.
///
/// # Errors
///
/// [`NoAnswer`].
pub fn read_answer<T: DeserializeOwned>(printed: &[u8]) -> Result<T, NoAnswer> {
    let line = printed.split(|byte| *byte == b'\n').filter_map(|line| line.strip_prefix(ANSWER.as_bytes())).next_back().ok_or(NoAnswer::None)?;
    serde_json::from_slice(line).map_err(|_| NoAnswer::Unreadable)
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod answer_test;
