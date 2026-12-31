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
//! Somebody who has lost his devices and his paper comes back with the help of an owner or an administrator
//! ([`Vouched::let_in_for`]), and his new device makes his next key ([`Renewed::anew`]). When somebody else can have his paper, a new one
//! counts at once with an owner beside him ([`NewSet`]). What waits in the log can be ended
//! until it counts ([`stop()`]). The orders about somebody else, his role and whether he stays, are in `members.rs`.
//!
//! The groups of a team are made and changed in `groups.rs` ([`make_group`]), and the rules of the account in `rules.rs`
//! ([`set_rules`]). An order that needs a second person or a passkey is an [`AdminOrder`].
//!
//! A program can be in an account as well, with a key of its own and no person behind it. The mail server of a company is
//! one: a device of an admin invites it and signs its first entry ([`NewApp`]). What our programs tell each other in the log, for
//! example the address of that server, is in `app_entry.rs` ([`tell_the_team`]).
//!
//! No answer of a server is enough for "it is done". A server that was broken into says "done" and does nothing, so
//! each step ends with what the signed log says: [`Standing`] for a device that comes in, [`PersonStands`] for a person,
//! [`Shown`] for an entry that was sent.
//!
//! Who may do what is decided in `azlin_teamlog`, by the servers and by every device that reads the log.

mod anew;
mod answer;
mod app;
mod app_entry;
mod cards;
mod entry;
mod for_another;
mod groups;
mod invite;
mod invited;
mod join;
mod members;
mod new_account;
mod new_set;
mod note;
mod opens;
mod own_keys;
mod paper;
mod passkeys;
mod person;
mod rename;
mod renew;
mod rules;
mod sent_order;
mod stop;
mod take_out;
mod way_back;
mod with_passkey;

#[cfg(test)]
pub(crate) mod company_test;

pub use anew::NotAnew;
pub use answer::{Answer, NoAnswer, Welcome};
pub use app::{take_app_out, NewApp};
pub use app_entry::tell_the_team;
pub use cards::{Cards, NewCards, NoCards};
pub use entry::{arrived, shown, Arrived, Inside, NoEntry, Shown, WithKey, IN_TIME};
pub(crate) use entry::{Order, Signed};
pub use for_another::{take_out_for, NoHelp, Theirs};
pub use groups::{
    end_project, make_group, move_group, people_in, people_out, rename_group, set_group_kind,
    set_group_role, set_group_state, GroupChange, NewGroup, NoGroupOrder,
};
pub use invite::{
    withdraw, Compared, Invitation, InvitationStands, InvitedAs, NewInvitation, NoInvitation,
    NotWelcome, NotWithdrawn, OtherAnswer, SeenAnswer,
};
pub use invited::{NewPerson, NotComing, PersonStands};
pub use join::{NewDevice, NotLetIn, OtherAccount, SeenCode, Standing, TooOld, Vouched, CODE_LIFE};
pub use members::{
    delete_account, make_private, remove_member, resume_member, set_role, suspend_member, GivenRole,
};
pub use new_account::NewAccount;
pub use new_set::{NewSet, NoNewSet, SetCounts, SetSooner};
pub use note::{BadNote, DeviceNote, Foreknown, SpaceNote, NOTE_SPACES};
pub(crate) use opens::wraps_of;
pub use opens::{person_key, NoPersonKey};
pub use own_keys::{NoKeys, OwnDevice};
pub use paper::{paper_text, NoPaper, Paper};
pub use passkeys::{NewPasskey, NoPasskey, Passkey, Passkeys, PasskeysWait};
pub use rename::{rename_device, rename_member, MailBeside};
pub use renew::{missing_wraps, new_ways, ways_with, NewWays, Renewed};
pub use rules::{
    delegate, end_delegation, open_escrow, set_admin_quorum, set_audit_key, set_escrow, set_rules,
    AdminOrder, Needs, NotOrdered, Sooner, ToSend, Until,
};
pub use sent_order::{NotTaken, SentOrder};
pub use stop::{refuse, stop, NoStop};
pub use take_out::{lock_without_new_key, NoLock, SignOut, TakeOut, Whom};
pub use way_back::{OldDevices, WayBack, WayStanding};
pub(crate) use with_passkey::{proof_of, question_about};
pub use with_passkey::{AskAgain, ToAsk};
// What goes between an order and the window that asks for the passkey.
pub use azlin_webauthn::{
    NewPasskeyAnswer, NewPasskeyQuestion, NotConfirmed, PasskeyAnswer, PasskeyQuestion,
};
