//! The orders that every program understands, whatever its own list says.
//!
//! They have a version of their own. An app that has become newer than the program on a server can therefore still look at it and send the new
//! program ([`Order::NewProgram`]).

use azul_crypto::{
    limits::Limits,
    policy::Policy,
    rng::Rng,
    sig::{self, SigSet, SigningKeys, Verdict},
};
use serde::{Deserialize, Serialize};

use crate::{Attached, Digest, HexBytes, NoKey, Number, OrderSet, OwnerKey, Release, ServerId};

/// The largest program that is taken: 64 MiB.
pub const PROGRAM_MOST: u64 = 64 << 20;
const NEW_OWNER: &str = "azlin-orders-new-owner/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// Which program is there, what the last order was, and whether something waits for a yes.
    Look,
    /// The yes to the changes of the order `of`. It counts only on a connection that began after the change, because the question is whether the owner
    /// still gets in. Without it, the settings from before come back after some minutes.
    Keep { of: Number },
    /// Another version of the program itself. The file follows the order.
    NewProgram { sha384: Digest, bytes: u64 },
    /// From the next order on, this owner counts and the old one does not.
    NewOwner { owner: OwnerKey, proof: HexBytes },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Looked(Looked),
    Kept,
    /// The new program runs from the next connection on.
    Replaced { program: Facts },
    OwnerChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// Nothing waits for a yes: it was given already, or the time was over and the old settings are back.
    NothingWaits,
    /// Another order waits.
    OtherWaits { of: Number },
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
    Key(NoKey),
    /// The new owner has not shown that the private key is there.
    NoProof,
    /// The record could not be written.
    NotRecorded,
}

/// What is on the machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Looked {
    pub program: Facts,
    /// The last order that was more than a look. Looks do not replace it, so an app whose connection broke in the middle can ask as often as it wants.
    pub last: LastOrder,
    pub undo: Undo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LastOrder {
    /// None since the machine has this owner.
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
}

/// The record of an order. It names the order and holds no value of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Last {
    pub number: Number,
    /// [`OrderSet::word`].
    pub order: String,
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
    /// takes only looks and another version of itself.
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
            Order::NewOwner { .. } => "new-owner",
        }
    }

    fn attached(&self) -> Attached {
        match self {
            Order::Look | Order::Keep { .. } | Order::NewOwner { .. } => Attached::Nothing,
            Order::NewProgram { sha384, bytes } => Attached::File { sha384: *sha384, bytes: *bytes },
        }
    }
}

fn proof_text(server: ServerId, owner: &OwnerKey) -> Vec<u8> {
    [&server.0[..], &owner.suite.to_be_bytes(), &owner.key.0].concat()
}

impl Order {
    /// The order that hands a machine over. The new owner signs its own key for this machine: a key with a typing error in it, or one whose private
    /// half is lost, would otherwise shut everybody out. `None` when the new key cannot sign.
    #[must_use]
    pub fn new_owner(server: ServerId, new: &SigningKeys, rng: &mut dyn Rng) -> Option<Order> {
        let owner = OwnerKey::of(&new.verify_keys());
        let set = sig::sign(&Policy::strongest(), new, NEW_OWNER, &proof_text(server, &owner), rng).ok()?;
        Some(Order::NewOwner { owner, proof: HexBytes(set.to_bytes()) })
    }
}

/// Checks the proof of [`Order::NewOwner`].
///
/// # Errors
///
/// [`No::Key`] or [`No::NoProof`].
pub fn check_new_owner(server: ServerId, owner: &OwnerKey, proof: &HexBytes) -> Result<(), No> {
    let keys = owner.read().map_err(No::Key)?;
    let set = SigSet::from_bytes(&proof.0, &Limits::default()).map_err(|_| No::NoProof)?;
    if set.suite != keys.suite {
        return Err(No::NoProof);
    }
    match sig::verify(&Policy::strongest(), &keys, NEW_OWNER, &proof_text(server, owner), &set) {
        Verdict::Verified(_) => Ok(()),
        Verdict::Unverified(_) => Err(No::NoProof),
    }
}

#[cfg(test)]
#[path = "frame_test.rs"]
mod frame_test;
