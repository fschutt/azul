//! What is asked of the keyholder, and what it answers.
//!
//! Each question has a type of its own, and the type says which answer belongs to it. There is no question that gives a key of the group
//! out, and none that signs bytes: whoever has taken over the program that asks can have those things signed that stand here, in the form
//! that they have here, and [`super::keeper::Keeper`] checks each of them.

use azlin_chain::{SignedEnds, SignedTime, SpaceHead, TeamHead};
use azlin_creds::{AssertionClaims, GrantClaims};
use azlin_mesh::{Id, VerifyKeys};
use azlin_proto::keys::BoxKey;
use azlin_proto::placement::endpoints::SignedDatabases;
use azlin_proto::placement::sign::{KeyRow, MapRow};
use azlin_proto::placement::ServerId;
use azlin_proto::Secret;
use azlin_regbase::{AnchorSet, KeyEpoch, LeaderTime, MapMark, SignerId, SignerPublic, VoterId};
use azlin_registry::keys::{KeyCmd, KeyPins, KeyRows, Pinned};
use azlin_registry::rows::{KeyEpochRow, KeyKind, VoterSet};
use azlin_registry::{Change as RowChange, MemRegistry, RegistryRead, RegistryStore, StoreError};
use azlin_wire::verbs::{PackReceipt, ReceiptText};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::clock::AnotherTime;
use super::form::{self, InBytes};
use super::keeper::Keeper;
use super::pins::{Before, NotKept};
use super::GROUP;
use crate::s3d::meta::registry::issue::NotSigned;
use crate::s3d::node_rows::places::{Change, First as Knocks};

/// The most bytes of a question. The longest ones have the rows of 64 keys, or a map of one MiB.
pub const QUESTION_MAX: usize = 4 << 20;
/// The most bytes of an answer: a new key with a sealed copy for each voter, or the opened list of the databases.
pub const ANSWER_MAX: usize = 1 << 20;

// ---- what goes with a question ---------------------------------------------------------------------------------------------------

/// What the database has about the keys of the group. The keyholder reads no database, so whoever asks brings it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rows {
    #[serde(with = "form")]
    pub keys: Vec<KeyEpochRow>,
    #[serde(with = "form")]
    pub voters: VoterSet,
    #[serde(with = "form")]
    pub anchors: AnchorSet,
}

impl Rows {
    /// Those of one state of the database.
    ///
    /// # Errors
    /// It does not answer.
    pub fn of(view: &dyn RegistryRead) -> Result<Rows, StoreError> {
        Ok(Rows {
            keys: view.key_epochs(GROUP)?,
            voters: view.voters()?,
            anchors: view.anchors()?,
        })
    }

    /// A registry that has these rows and no other ones: the rules for the keys look at nothing else.
    ///
    /// # Errors
    /// There are more of them than a registry takes.
    pub fn view(&self) -> Result<MemRegistry, StoreError> {
        let mut view = view_of(&self.keys)?;
        view.commit(&[
            RowChange::PutVoters(self.voters.clone()),
            RowChange::PutAnchors(self.anchors.clone()),
        ])?;
        Ok(view)
    }
}

/// A registry that has these keys.
///
/// # Errors
/// There are more of them than a registry takes.
pub fn view_of(keys: &[KeyEpochRow]) -> Result<MemRegistry, StoreError> {
    let keys = keys.iter().cloned().map(RowChange::PutKeyEpoch);
    let mut view = MemRegistry::new();
    view.commit(&keys.collect::<Vec<_>>())?;
    Ok(view)
}

/// The keys in `rows`, for [`Raise`].
#[must_use]
pub fn all_of(rows: &KeyRows) -> Vec<KeyEpochRow> {
    let kinds = KeyKind::VARIANTS.iter();
    kinds
        .flat_map(|kind| rows.of_kind(*kind))
        .cloned()
        .collect()
}

/// Whether whoever asks knows two maps with one number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disputed {
    No,
    Yes,
}

/// What the answer goes by: the rows of now, and the map that is in use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct By {
    pub rows: Rows,
    /// None: there is no map yet.
    pub map: Option<MapMark>,
    pub disputed: Disputed,
}

/// What the keyholder needs before it can answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum First {
    /// It has no numbers, and does not know whether this server had some ([`Begin`]).
    #[error("whether this server had numbers before")]
    Begin,
    /// Whoever asks uses a map that the keyholder has not seen ([`TakeMap`]).
    #[error("the map that is in use")]
    Map,
}

// ---- what comes back -------------------------------------------------------------------------------------------------------------

/// What the leader has done for the keys of the group. Each step gives one command for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// The identity key that this server has made comes in, because the newest signed map names it.
    Identity,
    /// The next credential key is made, when the rows ask for one. Its number and its window come from the plan that the keyholder makes
    /// itself at that moment, so nobody can ask for a key that counts from next month on.
    NextKey,
    /// The credential key that waits is tried.
    Try,
    /// A voter that has no copy of a key yet gets one.
    CopyFor(
        #[serde(with = "form")] KeyKind,
        #[serde(with = "form")] KeyEpoch,
        #[serde(with = "form")] VoterId,
    ),
}

/// Why a step gave no command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoStep {
    /// This server has made no identity key, or the newest map names another one.
    #[error("the newest signed map names no identity key that this server has made")]
    NotNamed,
    /// The rows ask for no new credential key now.
    #[error("the group needs no new credential key now")]
    NotDue,
    #[error("{0}")]
    AnotherTime(#[from] AnotherTime),
    /// The keys, the numbers, the rows, or the program that has the keys.
    #[error("{0}")]
    Fault(String),
}

impl NoStep {
    pub(super) fn fault(why: impl std::fmt::Display) -> NoStep {
        NoStep::Fault(why.to_string())
    }
}

/// The numbers of the keys, as they are on the disk ([`super::pins`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Numbers {
    Known(#[serde(with = "form")] KeyPins),
    Missing,
}

impl From<Pinned> for Numbers {
    fn from(pinned: Pinned) -> Numbers {
        match pinned {
            Pinned::Known(pins) => Numbers::Known(pins),
            Pinned::Missing => Numbers::Missing,
        }
    }
}

impl From<Numbers> for Pinned {
    fn from(numbers: Numbers) -> Pinned {
        match numbers {
            Numbers::Known(pins) => Pinned::Known(pins),
            Numbers::Missing => Pinned::Missing,
        }
    }
}

/// The signature of the group under a document. Whoever asked has the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    #[serde(with = "form")]
    pub signer: SignerId,
    #[serde(with = "form")]
    pub signatures: Vec<u8>,
}

/// The public halves of the keys of this server.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicKeys {
    /// Of the one to which others seal something for this server.
    pub sealed_to: String,
    /// Of those with which it proves to another server who it is.
    #[serde(with = "form")]
    pub links: VerifyKeys,
}

/// A token of the control database.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Token(#[serde(serialize_with = "azlin_proto::secret::exposed")] pub Secret<String>);

/// Which end of a link between two servers this one is. The proof for a client is no question of the store's: the door has a line of its
/// own for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkEnd {
    Caller,
    Answerer,
}

// ---- the questions ---------------------------------------------------------------------------------------------------------------

/// A question that has one kind of answer.
pub trait Asked: Into<Question> {
    type Answer: Serialize + DeserializeOwned;
}

/// Whoever answers it.
pub trait Says<Q: Asked> {
    /// # Errors
    /// What has to come first. The same question gets its answer after that.
    fn says(&self, asked: Q) -> Result<Q::Answer, First>;
}

/// Each question with its fields and its answer.
macro_rules! questions {
    ($($(#[$about:meta])* $name:ident { $($body:tt)* } => $answer:ty;)+) => {
        $(
            $(#[$about])*
            #[derive(Clone, Serialize, Deserialize)]
            #[serde(deny_unknown_fields)]
            pub struct $name { $($body)* }

            impl Asked for $name {
                type Answer = $answer;
            }

            impl From<$name> for Question {
                fn from(asked: $name) -> Question {
                    Question::$name(asked)
                }
            }
        )+

        /// Any of them, as it goes over the line.
        #[derive(Clone, Serialize, Deserialize)]
        pub enum Question {
            $($name($name),)+
        }

        impl Question {
            /// What `keeper` says, as it goes back: a `Result<Q::Answer, First>`.
            ///
            /// # Errors
            /// The answer breaks a rule of its form.
            pub fn answered_by(self, keeper: &Keeper) -> Result<Vec<u8>, serde_json::Error> {
                match self {
                    $(Question::$name(asked) => serde_json::to_vec(&keeper.says(asked)),)+
                }
            }

            /// Its name, for the log.
            #[must_use]
            pub const fn name(&self) -> &'static str {
                match self {
                    $(Question::$name(_) => stringify!($name),)+
                }
            }
        }
    };
}

questions! {
    /// Says whether this server has taken part in the cluster before. It counts when the keyholder finds no numbers of its own, and only
    /// the first one does.
    Begin { pub before: Before } => ();

    /// The signed map that is in use, with the map keys.
    TakeMap {
        pub keys: Vec<KeyRow>,
        pub row: MapRow,
    } => Result<(), String>;

    /// The numbers rise to these rows, and are on a disk when the answer comes. The state machine asks before an entry about a key counts.
    Raise {
        #[serde(with = "form")]
        pub keys: Vec<KeyEpochRow>,
    } => Result<(), NotKept>;

    /// The numbers after a look at the map and at the rows.
    AskNumbers { pub by: By } => Result<Numbers, String>;

    /// Writes the numbers where that failed before.
    CatchUp {} => ();

    /// One step for the keys of the group.
    TakeStep {
        pub step: Step,
        /// The leader's stamp.
        #[serde(with = "form")]
        pub now: LeaderTime,
        pub by: By,
    } => Result<InBytes<KeyCmd>, NoStep>;

    /// Opens the credential key that is active in the rows.
    OpenKey { pub by: By } => Result<InBytes<SignerId>, NotSigned>;

    /// A credential with these facts, in the bytes that a device shows.
    SignCredential {
        #[serde(with = "form")]
        pub key: SignerId,
        #[serde(with = "form")]
        pub facts: GrantClaims,
    } => Result<InBytes<Vec<u8>>, NotSigned>;

    /// A paper for another service that says who somebody is.
    SignAssertion {
        #[serde(with = "form")]
        pub key: SignerId,
        #[serde(with = "form")]
        pub facts: AssertionClaims,
    } => Result<InBytes<Vec<u8>>, NotSigned>;

    /// The head of a team log.
    SignTeamHead {
        #[serde(with = "form")]
        pub key: SignerId,
        #[serde(with = "form")]
        pub says: TeamHead,
    } => Result<Signature, NotSigned>;

    /// The head of a space.
    SignSpaceHead {
        #[serde(with = "form")]
        pub key: SignerId,
        #[serde(with = "form")]
        pub says: SpaceHead,
    } => Result<Signature, NotSigned>;

    /// Where the logs of a space end.
    SignLogEnds {
        #[serde(with = "form")]
        pub key: SignerId,
        #[serde(with = "form")]
        pub says: SignedEnds,
    } => Result<Signature, NotSigned>;

    /// The time of the group.
    SignTheTime {
        #[serde(with = "form")]
        pub key: SignerId,
        #[serde(with = "form")]
        pub says: SignedTime,
    } => Result<Signature, NotSigned>;

    /// The public half of a new identity key for the operator ([`super::identity`]).
    IdentityToName {} => Result<InBytes<SignerPublic>, String>;

    /// The other voters to which nothing can be sealed before they have shown their box key.
    WhoIsUnknown { pub by: By } => Result<Vec<ServerId>, String>;

    /// The server has shown this box key.
    Showed {
        pub server: ServerId,
        pub key: String,
    } => Result<(), String>;

    /// The public halves of the keys of this server.
    AskPublic {} => PublicKeys;

    /// Opens the key of a block, which `azctl` has sealed to this server. The store works with that key.
    OpenBlockKey { pub sealed: String } => Result<InBytes<BoxKey>, String>;

    /// Opens a renewed token of the control database.
    OpenToken { pub sealed: String } => Result<Token, String>;

    /// Opens the tokens in the list of databases that the operator has signed for this server.
    OpenDatabases {
        pub keys: Vec<KeyRow>,
        pub list: SignedDatabases,
        pub first: Knocks,
    } => Result<Change, String>;

    /// Proves to another server which one this is, on the connection with this exporter.
    ProveLink {
        pub end: LinkEnd,
        #[serde(with = "form")]
        pub other: Id,
        #[serde(with = "form")]
        pub exporter: Vec<u8>,
    } => Result<InBytes<Vec<u8>>, String>;

    /// Signs what this server says about its own disks.
    SignReceipt {
        #[serde(with = "form")]
        pub text: ReceiptText,
    } => Result<InBytes<PackReceipt>, String>;
}

#[cfg(test)]
#[path = "words_test.rs"]
mod tests;
