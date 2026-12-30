//! Opening an account, letting a device in, and taking one out: what a device puts into the messages, and what it
//! makes of the answers. The messages themselves are sent by [`Client`](crate::Client).
//!
//! Example: Anna's new laptop shows its public keys as a [`JoinCode`](azlin_enroll::join_code::JoinCode)
//! ([`NewDevice::code`]). Her phone reads it, both show the same six words, and the phone signs the entry that lets
//! the laptop in ([`Vouched::let_in`]). Then the phone shows the address of the storage with the number of the
//! account. The laptop reads the team log of that account, and [`NewDevice::standing`] finds its own entry there.
//!
//! When the laptop is lost, the code on Anna's paper brings the next one in ([`WayBack`]), two days later. The paper is made
//! with the account, and nobody has an account without one.
//!
//! Another person comes in with an invitation. Anna sends Bob a line ([`Invitation`]), his program shows an [`Answer`] with
//! six words ([`NewPerson`]), Bob reads them to Anna, and her computer signs beside his first entry ([`Compared::welcome`]).
//!
//! A program can be in an account as well, with a key of its own and no person behind it. The mail server of a company is
//! one: a device of an admin invites it and signs its first entry ([`NewApp`]).
//!
//! No answer of a server is enough for "it is done". A server that was broken into says "done" and does nothing, so
//! each step ends with what the signed log says: [`Standing`] for a device that comes in, [`PersonStands`] for a person,
//! [`Shown`] for an entry that was sent.
//!
//! Who may do what is decided in `azlin_teamlog`, by the servers and by every device that reads the log.

mod answer;
mod app;
mod cards;
mod entry;
mod invite;
mod invited;
mod join;
mod new_account;
mod note;
mod opens;
mod own_keys;
mod paper;
mod person;
mod renew;
mod take_out;
mod way_back;

pub use answer::{Answer, NoAnswer, Welcome};
pub use app::{take_app_out, NewApp};
pub use cards::{Cards, NewCards, NoCards};
pub(crate) use entry::Signed;
pub use entry::{arrived, shown, Arrived, Inside, NoEntry, Shown, WithKey, IN_TIME};
pub use invite::{
    withdraw, Compared, Invitation, InvitationStands, InvitedAs, NewInvitation, NoInvitation,
    NotWelcome, NotWithdrawn, OtherAnswer, SeenAnswer,
};
pub use invited::{NewPerson, NotComing, PersonStands};
pub use join::{NewDevice, NotLetIn, OtherAccount, SeenCode, Standing, TooOld, Vouched, CODE_LIFE};
pub use new_account::NewAccount;
pub use note::{BadNote, DeviceNote, Foreknown, SpaceNote, NOTE_SPACES};
pub(crate) use opens::wraps_of;
pub use opens::{person_key, NoPersonKey};
pub use own_keys::{NoKeys, OwnDevice};
pub use paper::{paper_text, NoPaper, Paper};
pub use renew::{missing_wraps, new_ways, ways_with, NewWays, Renewed};
pub use take_out::{MayForget, NoLock, SignOut, TakeOut, Whom};
pub use way_back::{OldDevices, WayBack, WayStanding};
