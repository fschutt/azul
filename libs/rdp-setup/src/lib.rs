//! Sets up a Windows server with nothing but what its provider mails: address, user and password. This library signs in over remote desktop, starts one line
//! of PowerShell there, passes on what the line prints, and signs out. The person types no command on the server.
//!
//! ```no_run
//! use azlin_rdp_setup::{look, run, Account, Cancel, Job, Limits, Server};
//!
//! # fn person_says_yes(fingerprint: &str) -> bool { false }
//! # fn person_types_password() -> zeroize::Zeroizing<String> { Default::default() }
//! let server = Server::read("198.51.100.7").unwrap();
//! // the first connection only fetches the certificate: nobody has typed a password yet
//! let Ok(look) = look(&server, &Limits::default(), &Cancel::default()) else { return };
//! if !person_says_yes(&look.certificate.fingerprint()) { return }
//! let account = Account { user: "Administrator".into(), domain: None, password: person_types_password() };
//! let job = Job::new("Get-Date", None, 60).unwrap();
//! let end = run(&server, look.certificate.hash(), account, job, &Limits::default(), &Cancel::default(), |event| println!("{event:?}"));
//! ```
//!
//! [`Visit`] is the whole way for a window, with the certificates and the passwords that are kept.
//!
//! **What the server gets to see.** One folder with two names, in the memory of this program ([`folder`]). It gets the password only after it has proved that
//! the certificate is its own, and only when that certificate is the one that the person said yes to.
//!
//! **What a server can do to us.** Everything it sends is counted, has a time limit and is decoded behind a wall for panics ([`net`], [`Limits`]). Each end is a
//! case of [`Why`].
//!
//! **What stays in memory.** The protocol library keeps its own copy of the password until the connection is over and does not wipe it. It masks the password when
//! it prints its settings, and its log messages are off while it runs here.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unreachable, clippy::todo, clippy::unimplemented))]

pub mod folder;
mod keys;
mod limits;
pub mod net;
mod outcome;
mod script;
mod session;
mod tls;
mod visit;

#[cfg(test)]
mod server_test;

pub use limits::Limits;
pub use net::{look, run, Cancel, Server};
pub use outcome::{At, End, Event, Look, NewPassword, Picture, Refusal, Stop, TooMuch, Way, Why};
pub use script::{typed_line, Job, NoJob};
pub use session::{Account, Session};
pub use tls::{Certificate, Exchange};
pub use visit::{Contact, Exit, Fault, Heard, Login, Renew, Visit};
