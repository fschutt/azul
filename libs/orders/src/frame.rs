//! The orders that every program understands, whatever its own list says.
//!
//! They have a version of their own. An app that has become newer than the program on a server can therefore still look at it and send the new
//! program ([`Order::NewProgram`]).

use serde::{Deserialize, Serialize};

use crate::{send::Processor, Attached, Digest, Does, Keys, Line, NoKeys, Number, OrderSet, Release, Role, Signer};

/// The largest program that is taken: 64 MiB.
pub const PROGRAM_MOST: u64 = 64 << 20;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// Which program is there, what the last order was, and whether something waits for a yes.
    Look,
    /// The yes to the changes of the order `of`. It counts only from the computer that gave that order, on a connection that began after the change,
    /// because the question is whether that person still gets in. Without it, the settings from before come back after some minutes.
    Keep { of: Number },
    /// Another version of the program itself. The file follows the order.
    NewProgram { sha384: Digest, bytes: u64 },
    /// From the next order on, the keys of these lines count and no others. `was` is [`Keys::digest`] of the list that the new one is based on. When two
    /// people change it at the same time, the second one hears that the list is another one by now, and looks at it first.
    SetKeys { was: Digest, keys: Vec<Line> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Looked(Looked),
    Kept,
    /// The new program runs from the next connection on.
    Replaced { program: Facts },
    KeysSet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// Nothing waits for a yes: it was given already, or the time was over and the old settings are back.
    NothingWaits,
    /// Another order waits.
    OtherWaits { of: Number },
    /// Another computer gave the order that waits, and only that one can say yes.
    OtherKey,
    /// This connection was there before the change, so it says nothing about the new rules.
    OldConnection,
    /// When this connection began could not be found out.
    ConnectionNotKnown,
    /// The time is over, and the settings from before are being put back.
    GoesBack,
    /// The program cannot read its own file.
    OwnFile,
    /// The new program does not start here, or says of itself that it is another one.
    ProgramFails,
    /// The program from the order has a lower version than this one.
    OlderProgram,
    /// The new program could not be put into its place.
    NotPlaced,
    /// The list of the machine is not the one that the new list is based on.
    ListChanged,
    Keys(NoKeys),
    /// A key that is new in the list has not shown that its private half is there, for this machine and this role.
    NoProof,
    /// The record could not be written.
    NotRecorded,
}

/// What is on the machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Looked {
    pub program: Facts,
    /// Whose orders the machine takes. The app compares it with the people of the workspace on every look, and shows a key that it does not know.
    pub keys: Keys,
    /// The last order that was more than a look. Looks do not replace it, so an app whose connection broke in the middle can ask as often as it wants.
    pub last: LastOrder,
    pub undo: Undo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LastOrder {
    /// None since the machine was claimed.
    None,
    Was(Last),
}

/// A program about itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    /// The name and the version of its list of orders.
    pub name: String,
    pub orders: u32,
    /// [`OrderSet::RELEASE`].
    pub version: Release,
    pub sha384: Digest,
    pub built_for: BuiltFor,
}

/// What a program was built for. It says so itself, because the app brings the next one: a key that opens only orders cannot ask the machine for its
/// processor with `uname`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuiltFor {
    Linux(Processor),
    /// No machine has such a program: the app has none to bring. The tests run on other computers too.
    Other,
}

impl BuiltFor {
    pub const THIS: BuiltFor = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        BuiltFor::Linux(Processor::X86_64)
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        BuiltFor::Linux(Processor::Aarch64)
    } else {
        BuiltFor::Other
    };
}

/// The record of an order. It names the order and holds no value of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Last {
    pub number: Number,
    /// [`OrderSet::word`].
    pub order: String,
    /// Who gave it. The name is the one that the list had then, so it says who it was also after the key is gone.
    pub by: Signer,
    pub came_to: CameTo,
}

/// What the record says about the end of an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CameTo {
    /// It was begun, and no end was written. When no order runs now, the program or the machine stopped in the middle of it.
    Begun,
    Done,
    /// It changed nothing.
    Nothing,
    Stopped,
    NotKnown,
}

/// Whether settings can still go back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Undo {
    /// No change waits, and the last one that did got its yes.
    Quiet,
    /// The change of this order waits for a yes.
    Waits { of: Number },
    /// Nobody said yes, and the settings from before the order are back.
    CameBack { of: Number },
    /// Nobody said yes, and the settings from before the order could not be put back completely. The program tries again once a minute. Until then it
    /// takes only looks, another version of itself and another list of keys.
    Fails { of: Number },
}

impl OrderSet for Order {
    const NAME: &'static str = "frame";
    const VERSION: u32 = 1;
    /// These orders belong to no program of their own.
    const RELEASE: Release = Release::read("1.0.0").unwrap();
    type Done = Done;
    type No = No;

    fn word(&self) -> &'static str {
        match self {
            Order::Look => "look",
            Order::Keep { .. } => "keep",
            Order::NewProgram { .. } => "new-program",
            Order::SetKeys { .. } => "set-keys",
        }
    }

    fn least(&self) -> Role {
        match self {
            Order::Look | Order::Keep { .. } => Role::Admin,
            // whoever sends any file as the program can do everything that root can, and has the list of keys with it
            Order::NewProgram { .. } => Role::Owner,
            // an admin could otherwise let a second key in and still give orders after their own is gone
            Order::SetKeys { .. } => Role::Owner,
        }
    }

    fn does(&self) -> Does {
        match self {
            Order::Look => Does::Looks,
            Order::Keep { .. } | Order::NewProgram { .. } | Order::SetKeys { .. } => Does::Changes,
        }
    }

    fn attached(&self) -> Attached {
        match self {
            Order::Look | Order::Keep { .. } | Order::SetKeys { .. } => Attached::Nothing,
            Order::NewProgram { sha384, bytes } => Attached::File { sha384: *sha384, bytes: *bytes },
        }
    }
}
