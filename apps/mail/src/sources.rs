//! Which server code an account's mail comes through: IMAP, POP3 and JMAP behind the one trait the sync and
//! the actions are written against ([`MailSource`]).

use std::{path::Path, sync::Arc};

use azmail_core::tls::TlsMemory;
use azul_storage::{Transport};
use azul_storage_azul::{azul_transport::AzulTransport};

use crate::{
    account::{Account, Protocol, Secret},
    rules::RuleSet,
    rules_run,
    imap_actions::{self, ImapAction},
    imap_client::ImapSource,
    jmap_source::JmapSource,
    local_actions,
    pop3_source::Pop3Source,
    store::MailStore,
    sync::{self, MailSource, Problem, Progress, SyncError, SyncOptions, SyncReport},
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
    memory: &TlsMemory,
) -> Result<Box<dyn MailSource>, SyncError> {
    match &account.protocol {
        Protocol::Imap => Ok(Box::new(ImapSource::connect_remembering(
            account, secret, roots, extra_ca, memory,
        )?)),
        Protocol::Pop3 { .. } => Ok(Box::new(Pop3Source::connect_remembering(
            account, secret, roots, extra_ca, store, now, memory,
        )?)),
        Protocol::Jmap { .. } => {
            Ok(Box::new(JmapSource::connect(account, secret, jmap_transport(), store, now)?))
        }
    }
}

/// The HTTP client a JMAP account reads and sends mail with: the program's own, on its roots.
pub(crate) fn jmap_transport() -> Arc<dyn Transport> {
    Arc::new(AzulTransport::foreign(crate::USER_AGENT))
}

/// [`jmap_transport`] as the sending settings take it.
pub(crate) fn jmap_link() -> crate::send::JmapLink {
    crate::send::JmapLink(jmap_transport())
}

/// Send / Receive of an account over a connection that is open: what is waiting here goes to the server first
/// (drafts, sent copies), then every folder is synced, then the rules look at the new mail of the Inbox, then the
/// connection is closed. A POP3 account has no folders on the server: its standard folders are made here, and nothing
/// is sent to a server. `rules` is what the account's rules file says (an `Err` is a file that cannot be used: no rule
/// runs, and the report says why).
///
/// # Errors
///
/// As [`crate::sync::sync_account`]. A rule that could not be carried out is no error of the sync: the report says it.
pub(crate) fn sync(
    source: &mut dyn MailSource,
    account: &Account,
    store: &MailStore,
    options: &SyncOptions,
    rules: &Result<RuleSet, String>,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    let server_folders = has_server_folders(account);
    let mut problems = Vec::new();
    if server_folders {
        // Mail sent from here goes to the server's Sent folder first (unless the provider files its own
        // copy: Gmail, Outlook), so that the sync brings every program's Sent folder back as one.
        // Drafts saved here go to the server's Drafts folder, and the ones they replaced leave it.
        problems.extend(imap_actions::apply_draft_deletes(source, store).err().map(Problem::OldDraftsStay));
        problems.extend(imap_actions::upload_local_drafts(source, store).err().map(Problem::DraftsNotFiled));
        if !crate::account::saves_sent_copy(account) {
            problems.extend(imap_actions::upload_sent_copies(source, store).err().map(Problem::SentNotFiled));
        }
    } else {
        problems.extend(local_actions::ensure_folders(store).err().map(Problem::NoFolders));
    }
    let mut result = sync::sync_account(source, store, options, progress);
    if let (Ok(report), true) = (result.as_mut(), server_folders) {
        match rules {
            Ok(set) => {
                match rules_run::after_sync(source, store, Some(set), options) {
                    Ok(outcome) => report.rules = Some(outcome),
                    Err(e) => report.rules_problem = Some(e.to_string()),
                }
                problems.extend(rules_run::folders_gone(set, &report.folders).into_iter().map(Problem::RuleFolderGone));
            }
            Err(why) => report.rules_problem = Some(why.clone()),
        }
    }
    let left = source.left_there();
    problems.extend((left.refused > 0).then_some(Problem::NotGiven(left.refused)));
    problems.extend((left.too_large > 0).then_some(Problem::TooLarge(left.too_large)));
    source.close();
    if let Ok(report) = result.as_mut() {
        // The copy of a sent mail that the server has now as well is taken out of the folder here.
        if server_folders {
            problems.extend(imap_actions::drop_twins(store, "sent").err().map(Problem::SentTwice));
        }
        report.problems = problems;
    }
    result
}

/// Whether the command is one a POP3 account asks its server for: a look at the Inbox, or older mail of it.
fn pop3_needs_the_server(action: &ImapAction) -> bool {
    matches!(
        action,
        ImapAction::Refresh { folder } | ImapAction::LoadOlder { folder, .. } if folder == "inbox"
    )
}

/// Runs a folder command or a mark push of an account: on the server (`open` connects) and then in the local copy,
/// or, for what a POP3 account keeps on this computer, on the files alone, without a connection.
///
/// # Errors
///
/// As [`imap_actions::run_with`] and [`local_actions::run`].
pub(crate) fn act(
    account: &Account,
    store: &MailStore,
    action: &ImapAction,
    options: &SyncOptions,
    open: &dyn Fn() -> Result<Box<dyn MailSource>, SyncError>,
) -> Result<u64, SyncError> {
    if !has_server_folders(account) && !pop3_needs_the_server(action) {
        return local_actions::run(store, action, options.now);
    }
    let mut source = open()?;
    let result = imap_actions::run_with(&mut *source, store, action, options);
    source.close();
    result
}

/// Whether the account's folders and mail are on its server (IMAP, JMAP) and not partly on this computer
/// (POP3: only the Inbox is the server's).
pub(crate) fn has_server_folders(account: &Account) -> bool {
    !matches!(account.protocol, Protocol::Pop3 { .. })
}
