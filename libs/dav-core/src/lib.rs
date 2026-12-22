//! azlin-dav-core: contacts and calendars from a server, for AzContacts and AzCalendar.
//!
//! CardDAV (RFC 6352) and CalDAV (RFC 4791) with a Nextcloud, Fastmail, mailbox.org, iCloud, Stalwart,
//! Radicale or any other server that speaks them. AzDrive's folder stays the way the apps' own data goes from
//! device to device; what comes from an account here lives in its own folder on this device
//! ([`account::accounts_dir`]) and nowhere else.
//!
//! - [`discover`]: the servers of a mail address, and the address books and calendars of the account.
//! - [`account`]: the accounts, their files, the password in the system's keyring.
//! - [`shelf`]: the local copy: every entry, and the changes that wait.
//! - [`sync`]: the changes of both sides, put together.
//! - [`client`], [`http`], [`net`]: the requests.
//! - [`doc`], [`merge`], [`card`], [`event`], [`zones`]: the texts. What nobody here knows stays in them.
//! - [`contacts`], [`calendar`]: the entries as the apps' contacts and events, and back.
//!
//! Everything blocks: the apps call it from a worker thread.

pub mod account;
#[cfg(feature = "calendar")]
pub mod calendar;
pub mod card;
pub mod client;
#[cfg(feature = "contacts")]
pub mod contacts;
pub mod discover;
pub mod doc;
pub mod event;
#[cfg(any(test, feature = "testing"))]
pub mod fake;
pub mod http;
pub mod limits;
pub mod merge;
#[cfg(feature = "net")]
pub mod net;
pub mod round;
pub mod shelf;
pub mod sync;
pub mod url;
pub mod xml;
pub mod zones;

#[cfg(all(test, feature = "contacts", feature = "calendar"))]
mod review_test;
#[cfg(all(test, feature = "contacts", feature = "calendar"))]
mod look_test;
#[cfg(all(test, feature = "contacts", feature = "calendar"))]
mod stranger_test;
