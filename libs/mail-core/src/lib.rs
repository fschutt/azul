//! azlin-mail-core: AzMail's mail logic without azul types.
//!
//! AzMail (apps/mail) links libazul for its windows; everything here runs without it,
//! so a headless process - the Azlin Bridge (apps/bridge), the command-line tools - uses
//! the same code instead of a copy. AzMail re-exports every module under the name it always had
//! (`azmail::send`, `crate::folders` in its own modules), so nothing there changed but where the
//! files are.
//!
//! - [`account`]: an account's files (`account.json`), the data folder, the keyring's entry names.
//! - [`args`]: AzMail's command line and its facts for azlin-appkit.
//! - [`auth`]: which sign-in method an account's kind of secret and a server's offer give.
//! - [`autoconfig`]: the servers of an address (autoconfig files, SRV records, the providers known, Mozilla's database).
//! - [`azlin`]: the Azlin drive's mailbox (`AZLIN_MAIL.md`): names, state markers, the session,
//!   the drive's folders.
//! - [`dkim`]: the DKIM key pair and its DNS record, the DNS checks.
//! - [`folders`]: which folder a mailbox is and what it is for (inbox, sent, spam, ...).
//! - [`head`]: which field of a message's header counts, and where programs would read another one.
//! - [`mail_drive`]: the drive an Azlin account's mail lives in - through the encryption when it
//!   is encrypted (feature `encryption`), its incoming-mail drops filed into it.
//! - `mail_in`: the mails that a mail server put into the request of a space, taken in (feature `encryption`).
//! - `mail_in_space`: the mailbox of a person in a space on Azlin servers (feature `space`).
//! - `space_account`: how AzMail and the Bridge come into an account on Azlin servers and open its mailbox (feature `space`).
//! - [`account_keys`]: the next keys of such an account after somebody was taken out, and what the person hears about them.
//! - [`message`]: MIME parsing for the index lines and the reading pane's model.
//! - [`mutf7`]: IMAP's modified UTF-7 mailbox names.
//! - [`pending_code`]: the marker of a new drive whose recovery code may not have been shown (the
//!   order of "Create a drive": record first, publish after).
//! - [`server_settings`]: the mail server a team drive names (`.azlin/mail/settings/server.json`) and what an Azlin
//!   account becomes under it: read from the drive, sent through the server's submission.
//! - [`search`]: searching the files of an account (the senders, the subjects and the text of the messages).
//! - [`send`]: sending: the outbox, the route, DKIM, the per-domain policy, the Sent folder.
//! - [`store`]: the mail store's files (`mail/<folder>/<yyyy>/<mm>/<uid>.eml`, `index.jsonl`).
//! - [`thread`]: the conversations of a folder (what answers what).
//! - [`vouch`]: whether the domain of a mail's sender stands behind it (DKIM, checked here as the mail arrives).
//! - [`submit`]: signed-in submission to an account's own outgoing server.
//!
//! Every call that touches the network or the disk blocks: call it from a worker thread (an azul
//! `Thread` in the app), never from a UI callback. Nothing here prints or `Debug`s a secret.

pub mod account;
pub mod account_keys;
pub mod args;
pub mod auth;
pub mod autoconfig;
pub mod azlin;
pub mod categories;
mod direct;
pub mod dkim;
pub mod emlheader;
pub mod folders;
pub mod head;
pub mod jmap;
pub mod jmap_submit;
pub mod kept;
pub mod mail_drive;
#[cfg(feature = "encryption")]
pub mod mail_in;
#[cfg(feature = "space")]
pub mod mail_in_space;
#[cfg(feature = "space")]
pub mod space_account;
pub mod mail_restore;
pub mod managesieve;
pub mod message;
pub mod mutf7;
pub mod oauth;
pub mod pending_code;
pub mod phish;
pub mod pop3;
pub mod relay;
pub mod rules;
pub mod search;
pub mod send;
pub mod server_settings;
pub mod spam;
pub mod store;
pub mod submit;
pub mod thread;
pub mod tls;
pub mod vouch;

/// Test helpers: this crate's tests, and AzMail's through the `testing` feature.
#[cfg(any(test, feature = "testing"))]
pub mod testutil;

// Submission against a real SMTP server (scripts/ci/mail_server_job.sh); every test is ignored.
#[cfg(test)]
mod real_smtp_test;
