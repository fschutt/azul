//! The fields of every question and every answer of the storage protocol azlin/1 (planning/architecture.md 2.5), once for the storage server and
//! for the client. Pure code: no socket, no clock, no file and no setting.
//!
//! - [`open`]: how a connection begins and ends, and what a device signs for its `hello`.
//! - [`verbs`]: one struct for each question and one for each answer.
//! - [`refuse`]: what a node says when it does not do it, one struct for each status.
//! - [`question`]: from the first bytes of a stream to a question, and from an answer back to bytes.
//! - [`body`]: how long the body behind a header may be, and how one is read. [`frame`]: a body of many documents.
//! - [`claimed`]: what a server only told, apart from what is proven.
//! - [`restore`]: from the document of a restore to the types of `azlin_chain`, which checks it, and back.
//! - [`ids`], [`values`]: the types of the fields. [`limits`]: how long they may be.
//! - [`shape`], [`scan`], [`head`], [`bad`]: how a header is read, and why bytes are none.
//!
//! What holds for every header:
//!
//! - **A key that nobody knows is refused**, and nothing is skipped. A new field is only sent after both sides named its feature in `hello`.
//! - **A length is looked at before memory is taken** ([`scan`]): a list that says "4 billion names" ends at that number.
//! - **There is one spelling.** What was read is written again and compared, so two different byte strings never mean the same.
//! - **An outcome is an enum**, never a yes or no, a text, or a field that is missing.
//! - **Every question says which right it needs** ([`question::Ask::right`]), and the node looks at it before it reads the body.
//! - **Every write may be sent again.** The second time the answer says [`verbs::Again::Already`] and has the same values.
//!
//! ```
//! use azlin_contract::native::Verb;
//! use azlin_wire::{ids::UploadId, question::Question, verbs::PackCancel};
//!
//! let question = Question::from(PackCancel { upload: UploadId::from_bytes([7; 16]) });
//! let header = question.encode()?;
//! assert_eq!(Question::decode(Verb::PackCancel, &header)?, question);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

pub mod bad;
pub mod body;
pub mod claimed;
pub mod limits;
pub mod scan;
pub mod shape;

// Its macros make the types of the modules below.
#[macro_use]
pub mod head;

pub mod frame;
pub mod ids;
pub mod open;
pub mod question;
pub mod refuse;
pub mod restore;
pub mod values;
pub mod verbs;
