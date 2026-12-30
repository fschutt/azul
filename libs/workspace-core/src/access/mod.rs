//! Access: who can still get in where, and taking it away.
//!
//! The lists of people and groups say who SHOULD have access. The systems (the mail server, the
//! servers, the pages, the runners, the drives) decide who HAS it. This module compares the two and
//! closes the gap:
//!
//! 1. [`seam::AccessSystems::look`] reads what is really there ([`model::Seen`]).
//! 2. [`plan::plan`] compares it with the wanted state and says what is taken away where.
//! 3. The person presses, the plan becomes a [`model::Job`] in the saved workspace, together with
//!    the change of the lists: one file, one rename, so a crash never loses the one without the other.
//! 4. [`work`] hands out the steps in order, each runs on a worker and is tried again until the
//!    system says that nothing is left. A step that could not run stays open and visible.
//! 5. When everything is taken away, all places are read once more ([`model::Reading`]). The person is out when that one reading shows nothing of theirs.
//!    What is there again, for example a key that a program writes back, is taken away again, and the places are read again.
//! 6. Every step is an entry of the [`audit`] log.
//!
//! Whether a way in is closed says the system that has it, and never a person: there is no "mark as done" for it, only "check again". A place that gives no
//! answer, or shows only a part of its list, counts as open.
//!
//! A person answers two kinds of questions ([`model::EndsBy`]). Whether a named thing stays: an app password on somebody else's mailbox, an entry that
//! belongs to nobody. And whether a task is done at a system that the workspace cannot read: the password of a database, the login at the company that
//! keeps the names of a domain. The page shows these tasks by themselves, and they say nothing about the ways in.
//!
//! | System | What gives access | Taken away by |
//! |---|---|---|
//! | Mailbox | password, app passwords, API keys, passkeys, OAuth grants, forwarding rules | [`OwnedServer::take_from_mail`] |
//! | The same, for a new password | sessions, grants, push subscriptions; the keys when the admin wants it | [`OwnedServer::new_password`] |
//! | Keys on other mailboxes | app passwords and API keys an admin made for others, OAuth clients | [`OwnedServer::take_from_mail`], after a look at the list |
//! | Mail administration | the administrator's password of the mail server | [`OwnedServer::new_administrator`] |
//! | Server | a line in `authorized_keys`, open ssh sessions; a key in the list of those that may give orders | [`OwnedServer::take_ways_in`] |
//! | Site with sign-in | the team list; sessions end with it | `azproxy access` (the app's adapter) |
//! | Preview links | bearer links | `azproxy site preview --revoke` (the app's adapter) |
//! | Runners | the signed list of machines | `azci network remove` (the app's adapter) |
//! | Drive | a member of the drive; then a new key | the app's adapter |
//! | Pages | a key whose later versions go live by themselves | `azproxy site ask-again` on every server, and the list of the senders |
//! | The rest | signing keys, provider logins, database passwords, room links | a person, [`model::Hand`] |
//!
//! [`OwnedServer::take_from_mail`]: crate::server_orders::OwnedServer::take_from_mail
//! [`OwnedServer::new_password`]: crate::server_orders::OwnedServer::new_password
//! [`OwnedServer::new_administrator`]: crate::server_orders::OwnedServer::new_administrator
//! [`OwnedServer::take_ways_in`]: crate::server_orders::OwnedServer::take_ways_in

pub mod audit;
pub mod fake;
pub mod model;
pub mod plan;
pub mod seam;
pub mod work;

pub use model::{Account, AccountUse, Book, Cause, Ends, Hand, Holding, Job, Names, Phase, Place, Ref, RefKind, Seen, Sessions, Step, StepState, Stops, Work};
