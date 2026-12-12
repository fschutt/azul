//! AzChat's model, plain Rust (no azul types), tested without a window.
//!
//! - [`limits`]: the most of everything (a message, a file, a group, the history kept) and what is said when one is hit;
//! - [`record`]: one record of a conversation as it is stored and backed up;
//! - [`log`]: the records of one conversation folded into what the window shows (edits, deletes, reactions, threads,
//!   mentions, unread, search);
//! - [`space`]: the conversations of a device (channels, direct messages, groups), their read markers and states;
//! - [`seal`]: a blob sealed at rest through azlin-crypto's roles;
//! - [`store`]: a conversation kept on this device, as sealed segments written once;
//! - [`backup`]: the same segments in a team drive, one folder per writing device, and the restore from there;
//! - [`people`]: the company directory as AzChat reads it;
//! - [`sample`]: the people and conversations the scenes and `--sample` show.
//!
//! The wire, the room keys and the membership are azlin-room-core's (the rooms AzMeet shares).

pub mod backup;
pub mod limits;
pub mod log;
pub mod people;
pub mod record;
pub mod sample;
pub mod seal;
pub mod space;
pub mod store;
