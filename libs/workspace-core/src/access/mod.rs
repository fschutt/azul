//! Access: who can still get in where, and taking it away.
//!
//! The lists of people and groups say who SHOULD have access. The systems (the mail server, the
//! servers, the pages, the runners, the drives) decide who HAS it. This module compares the two and
//! closes the gap:
//!
//! 1. [`seam::AccessSystems::look`] reads what is really there ([`model::Seen`]).
//! 2. [`judge::ways_in`] says whose each thing is: theirs, nobody knows whose, or somebody else's. The sheet before a removal shows it ([`plan`]).
//! 3. The person presses, and a [`way::Job`] goes into the saved workspace, together with the change of the lists: one file, one rename, so a crash never
//!    loses the one without the other.
//! 4. [`work`] runs the loop: read each place, take away each thing of theirs by an order that names it, ask about each thing that may be theirs, read again.
//! 5. It ends when a reading of every place that began after the last change shows nothing more ([`way::Access`]). What is there again, for example a key that
//!    a program writes back, is in the next reading and is taken away again.
//! 6. Every change is an entry of the [`audit`] log.
//!
//! Whether a way in is closed says the system that has it, and never a person: there is no "mark as done" for it, only "check again". A place that gives no
//! answer, or shows only a part of its list, counts as open. A place that left the workspace cannot be asked any more. The removal ends then and says that
//! nobody looked there.
//!
//! A person answers two kinds of questions. Whether a named thing stays that may be the person's: an app password on somebody else's mailbox, a key that
//! belongs to nobody. And whether a task is done at a system that the workspace cannot read: the password of a database, the login at the company that
//! keeps the names of a domain. The page shows these tasks by themselves, and they say nothing about the ways in.
//!
//! | System | What gives access | Taken away by |
//! |---|---|---|
//! | Mailbox | password, app passwords, API keys, passkeys, OAuth grants, forwarding rules | [`OwnedServer::take_from_mail`], which locks the mailbox |
//! | The same, for a new password | sessions, grants, push subscriptions; the keys when the admin wants it | [`OwnedServer::new_password`] |
//! | Keys on other mailboxes | app passwords, API keys and passkeys an admin made for others, OAuth clients | [`OwnedServer::take_from_mail`], after a question |
//! | Mail that goes elsewhere, accounts with more rights | rules, relays, lists; administrators of the mail server | a person, after a question |
//! | Mail administration | the administrator's password of the mail server | [`OwnedServer::new_administrator`] |
//! | Server | a line in `authorized_keys`, open ssh sessions, programs; a key in the list of those that may give orders | [`OwnedServer::take_ways_in`] |
//! | Site with sign-in | the team list; sessions end with it | `azproxy access` (the app's adapter) |
//! | Preview links | bearer links | `azproxy site preview --revoke` (the app's adapter) |
//! | Runners | the signed list of machines | `azci network remove` (the app's adapter) |
//! | Drive | a member of the drive; then a new key | the app's adapter |
//! | Pages | a key whose later versions go live by themselves | `azproxy site ask-again` on every server, and the list of the senders |
//! | Shared workspace | a member with their computers, an open invitation | the signed list of the members (the app's adapter) |
//! | The rest | signing keys, provider logins, database passwords, room links | a person, [`model::Hand`] |
//!
//! [`OwnedServer::take_from_mail`]: crate::server_orders::OwnedServer::take_from_mail
//! [`OwnedServer::new_password`]: crate::server_orders::OwnedServer::new_password
//! [`OwnedServer::new_administrator`]: crate::server_orders::OwnedServer::new_administrator
//! [`OwnedServer::take_ways_in`]: crate::server_orders::OwnedServer::take_ways_in

pub mod audit;
pub mod fake;
pub mod judge;
pub mod model;
pub mod plan;
pub mod seam;
pub mod way;
pub mod work;

pub use model::{Account, AccountUse, Book, Cause, Hand, Holding, Names, Phase, Place, Ref, RefKind, Refs, Seen, Session, SessionBy, Sessions, Step, StepState, Stops, Work};
pub use way::{Access, AtPlace, ClosedBy, Job, State, Way, WayIn, Whose, Word};
