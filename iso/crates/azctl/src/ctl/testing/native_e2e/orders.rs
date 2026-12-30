//! What the test and its client processes say to each other.
//!
//! The test writes [`Orders`] into a file, and `azctl test native-device --orders FILE` reads it once, at its
//! start. What the storage tells the client is printed at once, one [`Line`] of JSON for each thing told:
//!
//! ```text
//! {"at_ms":412,"told":{"stored":{"pack":7,"id":"9f0c..."}}}
//! {"at_ms":431,"told":{"committed":{"pack":7}}}
//! ```
//!
//! These lines are the only thing that the test knows about the client. What stands in them has to be true
//! after a crash of a node; nothing else has.

use std::net::SocketAddr;
use std::path::PathBuf;

use azlin_proto::units::{ByteSize, Millis, Secs};
use azlin_proto::Secret;
use serde::{Deserialize, Serialize};

/// The word on standard input after which a client that waits ([`Pause`]) goes on.
pub const GO: &str = "go";

/// What one client process does, with everything it needs to know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Orders {
    /// The folder of the device: the journal of its uploads and the newest head it has seen. The next
    /// process of the same device gets the same folder, as an app that was started again.
    pub folder: PathBuf,
    /// The name of the root key of the storage, as an `azlin://` text has it: by it the client believes
    /// the signed map, which says what nodes there are.
    pub root: String,
    /// Where the client reaches each node. An address here goes before the one in the map.
    pub nodes: Vec<KnownNode>,
    /// Who the client says it is.
    pub device: Device,
    /// The space it works in, in hexadecimal digits.
    pub space: String,
    /// The devices whose entries count in this space.
    pub writers: Vec<KnownDevice>,
    /// How long the client tries one step again before it gives up.
    pub patience_secs: Secs,
    /// How long a node may take for a new connection.
    pub connect_ms: Millis,
    /// How often one question is asked in all; without it as often as an app does.
    pub attempts: Option<u32>,
    pub steps: Vec<Step>,
}

/// A node as a client knows it before the first connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownNode {
    /// The id of its key: 96 hexadecimal digits.
    pub id: String,
    /// Where it answers: the relay of the test, which passes on what it gets.
    pub address: SocketAddr,
}

/// The credential of a device and the key it signs with. Both are made for one run of the test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// The encoded credential, in base64.
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub credential: Secret<String>,
    /// Which account the credential names, in hexadecimal digits. An app has this and the ids in `who` from
    /// its registration.
    pub account: String,
    pub who: KnownDevice,
    /// The seed of the device's key, in base64.
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub seed: Secret<String>,
    pub signs: Signs,
}

/// A device as the others in its space know it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownDevice {
    /// Whose device it is, and which one, in hexadecimal digits.
    pub member: String,
    pub device: String,
    /// The public half of its key, in base64.
    pub public: String,
}

/// What a device signs on a new connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signs {
    /// The text of this connection, as every client does.
    ThisConnection,
    /// The text of another connection: somebody has copied the credential and a proof that was good there.
    AnotherConnection,
}

/// One thing that a client does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Seals the pack with the number `pack`, about `bytes` long, writes it to the file `kept` and stores
    /// it. The same number gives the same bytes, so a second process goes on with the same pack.
    Store {
        pack: u32,
        bytes: ByteSize,
        kept: PathBuf,
        pause: Pause,
    },
    /// Moves the head of the space one number up, to a new entry of its log. What the entry stands for is
    /// made from the number `mark`.
    MoveHead { mark: u32 },
    /// Asks for the head.
    ReadHead,
    /// Asks for the pack with this id and writes what comes to the file `into`.
    Read { id: String, into: PathBuf },
}

/// Whether a client waits for [`GO`] in the middle of a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pause {
    Nowhere,
    /// After the node has confirmed the bytes of the pack and before the client asks for the commit.
    BeforeCommit,
}

/// One line on the standard output of a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// The time since the start of the process.
    pub at_ms: Millis,
    pub told: Told,
}

/// What a client was told, or did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Told {
    /// The client's own word, before anything is sent: the pack is sealed and the test has a copy.
    Sealed { pack: u32, id: String, bytes: u64 },
    /// The storage has the bytes of the pack.
    Stored { pack: u32 },
    /// The pack is committed: from now on it is there.
    Committed { pack: u32 },
    /// The head that the client is about to ask for.
    HeadAsked { head: Head },
    /// The head was moved to this one.
    HeadMoved { head: Head },
    /// The answer to a question for the head; none: the space has none yet. The client has read the entry
    /// that the head names, and a device of the space has signed it.
    HeadIs { head: Option<Head> },
    /// The head has this number, and the storage cannot give its entry now.
    HeadUnread { number: u64 },
    /// The storage did not say within the patience of the client what the head is.
    HeadNotNow { why: Failure },
    /// The storage gave bytes for the entry with this number, and they are not the pack of that entry. `why` is the
    /// sentence of libs/content: another key, for example, or a byte that has changed.
    EntryDamaged { number: u64, why: String },
    /// The pack was read, and the file has its bytes.
    Read { id: String },
    /// The storage says that there is no such pack.
    NotThere { id: String },
    /// The storage did not give the pack within the patience of the client.
    NotNow { id: String, why: Failure },
    /// A question that only reads was answered with "it may have been done or not". That is an answer for a
    /// write whose reply was lost. Nothing can have been done by a read, so an app would tell its user of
    /// a danger that is not there.
    ReadUnclear { why: String },
    /// The answer before this line came so long after the client had begun to ask, with all its tries. Only for
    /// steps that read.
    Took { after_ms: Millis },
    /// It did not work, and the client tries the same again.
    TriesAgain { why: Failure },
    /// It did not work, and the client ends here.
    GaveUp { why: Failure },
}

/// The head of a space, as far as the test tells two of them apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub number: u64,
    /// The hash of the entry that it names, in hexadecimal digits.
    pub hash: String,
    /// The name under which the storage has this entry.
    pub object: String,
}

/// Why something was not done, as the client library says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub kind: FailureKind,
    /// The sentence of the library.
    pub text: String,
}

/// The kinds of failure that the test judges by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// Another node answered than the one that the client knows: nothing was said to it.
    OtherNode,
    /// A node did not let the device in, with this status of the protocol, for example `forbidden`.
    TurnedAway(String),
    /// A node refused the question, with this status.
    Refused(String),
    /// A node says that a right of this device in the space has ended.
    NoRightAnyMore,
    /// A node has answered that it cannot be done now, for example because too few servers are there.
    NotNow,
    /// No node could be reached, or no answer came: it may work the next time.
    NoAnswer,
    /// The head has this number, and its entry cannot be read now.
    HeadUnread { number: u64 },
    /// Something else, for example the disk of the client.
    Other,
}

/// How a client process ends. A step that was given up ends it with [`GAVE_UP`].
pub const GAVE_UP: i32 = 3;
