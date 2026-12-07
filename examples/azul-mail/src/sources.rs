//! Which server code an account's mail comes through: IMAP, POP3 (and JMAP) behind the one trait the sync and
//! the actions are written against ([`MailSource`]).

use std::path::Path;

use crate::{
    account::{Account, Protocol, Secret},
    imap_client::ImapSource,
    pop3_source::Pop3Source,
    store::MailStore,
    sync::{MailSource, SyncError},
};

/// Connects to the account's server and signs in. `roots` and `extra_ca` are what TLS trusts
/// (`ImapSource::connect`); `store` is the account's mail folder and `now` the time of this run (seconds since
/// 1970): a POP3 account keeps the ids of its messages in the folder.
///
/// # Errors
///
/// The connection, the encryption or the sign-in failed.
pub(crate) fn open(
    account: &Account,
    secret: &Secret,
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
    store: MailStore,
    now: i64,
) -> Result<Box<dyn MailSource>, SyncError> {
    match &account.protocol {
        Protocol::Imap => Ok(Box::new(ImapSource::connect(account, secret, roots, extra_ca)?)),
        Protocol::Pop3 { .. } => Ok(Box::new(Pop3Source::connect(
            account, secret, roots, extra_ca, store, now,
        )?)),
        Protocol::Jmap { .. } => Err(SyncError::Protocol(String::from(
            "JMAP accounts are not supported by this build",
        ))),
    }
}

/// Whether the account's folders and mail are on its server (IMAP, JMAP) and not partly on this computer
/// (POP3: only the Inbox is the server's).
pub(crate) fn has_server_folders(account: &Account) -> bool {
    !matches!(account.protocol, Protocol::Pop3 { .. })
}
