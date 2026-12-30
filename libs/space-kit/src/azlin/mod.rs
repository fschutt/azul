//! The logs of a space on an Azlin storage (the protocol azlin/1).
//!
//! The rest of this crate keeps its lists and logs as files on a drive that writes conditionally: a folder, a bucket of one's own. On an Azlin storage the
//! signed lists of the members, the keys and the logs are kept by the metadata group, and every device checks them ([`azcloud_kit::devices`]). What is here
//! is the part that a program with conversations or projects adds to that: what a line of a log says, whether it counts, and what becomes of the own
//! messages.
//!
//! | file | what |
//! |---|---|
//! | `place.rs` | the space: its lists and keys on this device, its drive, the names of its logs |
//! | `log.rs` | a log: reads on, asks another server when one shows something wrong, sends, follows a signed restore, says what is wrong |
//! | `fetch.rs` | reads on through the pages and the packs of one server |
//! | `lines.rs` | what each place says |
//! | `judge.rs` | whether a record counts |
//! | `text.rs` | the words of a message and the seal around them |
//! | `own.rs` | the messages of this device that are not in the log yet |
//! | `note.rs` | what the disk keeps |
//! | `way.rs`, `became.rs` | the questions to the servers, and their answers |
//! | `known.rs` | what a log asks about its space |
//!
//! # What does not work yet
//!
//! Nobody writes the packs with older records: a device reads them, and the record that names one has to come from another program. A guest from another
//! account has no lists here. A program that has no network when it starts shows no lines until the lists of the space were read. No device reads the signed
//! records of the restores: after a restore a log keeps its lines, says so ([`Trouble::RestoreNotRead`]), and sends nothing.

mod became;
mod fetch;
mod judge;
mod known;
mod lines;
mod log;
mod note;
mod own;
mod place;
#[cfg(test)]
mod rig_test;
mod text;
mod way;

pub use azlin_seams::Epoch;
pub use judge::{Wait, Why};
pub use lines::{By, Line, NoKey, Says};
pub use log::{AzlinLog, HeldUp, Part, Said, Seen, Sending, Then, Trouble};
pub use own::{Own, OwnState, TakenBack};
pub use place::AzlinSpace;
pub use text::{MessageId, NoWords, Stands, TEXT_MOST};
