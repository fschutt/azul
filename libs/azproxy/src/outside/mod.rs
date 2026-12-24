//! What the app of a site reaches outside of its sandbox, beside its database. The runner and its apps have no network but the loopback, so
//! there is a door for each thing that an app needs: a unix socket of the proxy ([`crate::door`]) that the runner passes a port of the
//! loopback on to, as it does for the database ([`crate::relay::front`]).
//!
//! - [`smtp`]: the mail of the app. The proxy hands it to the mail server that the owner set ([`settings`]); the app never sees that login.
//! - [`hosts`]: the hosts that the version names in `run.reach`, which the owner let on the site with the version. It is open while a version
//!   that is on the site names one.
//!
//! All apps of a server share the loopback of the runner, so a door asks for the password that only the app of its site was given. It is
//! made of a key that stays with the proxy, of the number of the version and of what it was started as, for the site or as a preview
//! ([`doors::Caller`]), so the proxy knows whose process asks.
//!
//! The mails of a preview go nowhere, unless the owner wants them to ([`settings::Previews`], [`held`]). The process of a preview never becomes
//! the one of the site: a version that changes its place starts again with the login of the new one ([`crate::app`]), and until then a mail of
//! which nobody can say whose it is gets a refusal that says so ([`doors::Whose::NotKnown`]).
//!
//! [`doors`] are open on a server; the settings, the words and the commands are the same on the computer of the owner.
//!
//! What became of each mail is an [`outcome::Outcome`], and one line in the log of the site, with the domains of its recipients.

pub mod command;
#[cfg(feature = "server")]
pub mod doors;
mod held;
#[cfg(feature = "server")]
pub mod hosts;
pub mod hosts_command;
pub mod outcome;
pub mod settings;
#[cfg(feature = "server")]
pub mod smtp;

#[cfg(feature = "server")]
pub use doors::Service;
#[cfg(feature = "server")]
pub(crate) use doors::{hosts_of, link};
