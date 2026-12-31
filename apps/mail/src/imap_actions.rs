//! What the user does to the mail of an IMAP account: move it into another folder, delete it,
//! set its read and flag marks on the server. The server is written first and this computer's
//! copy after, so a command the server refuses changes nothing here. No azul types: tested
//! without a window; `lib.rs` runs it on an azul Thread.
//!
//! A message that is only on this computer (a sent copy or a draft filed here, its UID from
//! `send::LOCAL_UID_FLOOR` up) has nothing on the server to move: a move leaves it alone, a
//! delete takes it out of the folder here.

use std::collections::BTreeSet;

use azul_appkit::phrase::Phrase;

use crate::{
    folders::{self, LocalMailbox, Role},
    send::LOCAL_UID_FLOOR,
    spam,
    store::{self, FolderState, IndexEntry, MailStore},
    sync::{self, MailSource, SyncError, SyncOptions, SyncReport},
    told::{self, Told},
};

/// The longest keyword AzMail sets. RFC 8621 allows 255; the ones AzMail makes are far shorter.
pub const MAX_KEYWORD: usize = 100;
/// The most keywords one action sets or takes off.
pub const MAX_KEYWORDS: usize = 20;

/// A change of an IMAP account's mail the window asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImapAction {
    /// The messages `uids` of the local folder `from` into the local folder `to`.
    Move {
        from: String,
        uids: Vec<u32>,
        to: String,
    },
    /// The messages `uids` of the local folder `folder`: into the Trash, or, in the Trash itself,
    /// for good.
    Delete { folder: String, uids: Vec<u32> },
    /// The marks made here in the local folder `folder`, set on the server.
    PushMarks { folder: String },
    /// A new folder, `name` (the hierarchy written with `/`: `Work/2027`), on the server.
    CreateFolder { name: String },
    /// The folder `folder` (its local key) under a new name, the hierarchy written with `/`.
    RenameFolder { folder: String, name: String },
    /// The folder `folder` and its messages, from the server. The copy here is held 90 days.
    DeleteFolder { folder: String },
    /// The messages `uids` of `from` copied into `to`; they stay where they are.
    CopyTo {
        from: String,
        uids: Vec<u32>,
        to: String,
    },
    /// Up to `count` of the messages the folder's first Send/Receive left on the server (the newest of
    /// them), downloaded. Answers how many came.
    LoadOlder { folder: String, count: usize },
    /// The local folder `folder` brought up to date with the server: the new mail, the flags, what
    /// is gone (the watch saw it change). Answers how many messages it fetched.
    Refresh { folder: String },
    /// The keywords `add` set and the keywords `remove` taken off the messages `uids` of `folder`, on the server
    /// (where every program of the person sees them) and in the lines here. A keyword is a word of printable
    /// ASCII ([`valid_keyword`]); the server keeps what it can.
    SetKeywords {
        folder: String,
        uids: Vec<u32>,
        add: Vec<String>,
        remove: Vec<String>,
    },
    /// The person's word on spam about the messages `uids` of `folder`: `$junk` (`junk`) or `$notjunk` set, the
    /// other taken off ([`spam::feedback_keyword`]), and, when `to` is given, the messages moved there. A server
    /// that takes no keyword does not stop the move: the keyword tells the server's own filter, and nothing else
    /// depends on it.
    Judge {
        folder: String,
        uids: Vec<u32>,
        junk: bool,
        to: Option<String>,
    },
}

impl ImapAction {
    /// The action as scripts read it: `move inbox archive`, `delete trash`, `marks inbox`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            ImapAction::Move { from, to, .. } => format!("move {from} {to}"),
            ImapAction::Delete { folder, .. } => format!("delete {folder}"),
            ImapAction::PushMarks { folder } => format!("marks {folder}"),
            ImapAction::Refresh { folder } => format!("refresh {folder}"),
            ImapAction::LoadOlder { folder, .. } => format!("older {folder}"),
            ImapAction::CreateFolder { name } => format!("create {name}"),
            ImapAction::RenameFolder { folder, name } => format!("rename {folder} {name}"),
            ImapAction::DeleteFolder { folder } => format!("delete-folder {folder}"),
            ImapAction::CopyTo { from, to, .. } => format!("copy {from} {to}"),
            ImapAction::SetKeywords { folder, add, remove, .. } => {
                format!("keywords {folder} +{} -{}", add.join(","), remove.join(","))
            }
            ImapAction::Judge { folder, junk, to, .. } => match to {
                Some(to) => format!("judge {folder} {} {to}", spam::feedback_keyword(*junk)),
                None => format!("judge {folder} {}", spam::feedback_keyword(*junk)),
            },
        }
    }
}

/// Runs `action` on the server `source` is signed in to and then here; `now` is the clock of this
/// computer. Returns how many messages it moved, deleted or marked.
///
/// # Errors
///
/// The server refused a command, or there is no answer: nothing changed here then. A folder the
/// server renumbered since the last Send/Receive is an error too: its UIDs are not the ones here.
pub fn run(
    source: &mut dyn MailSource,
    store: &MailStore,
    action: &ImapAction,
    now: i64,
) -> Result<u64, SyncError> {
    let options = SyncOptions {
        now,
        ..SyncOptions::default()
    };
    run_with(source, store, action, &options)
}

/// [`run`] with the sync options of the window (what the first Send/Receive of a folder downloads).
///
/// # Errors
///
/// As [`run`].
pub fn run_with(
    source: &mut dyn MailSource,
    store: &MailStore,
    action: &ImapAction,
    base: &SyncOptions,
) -> Result<u64, SyncError> {
    let options = *base;
    let now = base.now;
    let listed = source.list()?;
    let boxes = folders::local_mailboxes(&listed);
    let find = |key: &str| {
        boxes
            .iter()
            .find(|mailbox| mailbox.key == key)
            .cloned()
            .ok_or_else(|| SyncError::Protocol(format!("the server has no folder {key}")))
    };
    match action {
        ImapAction::PushMarks { folder } => {
            let mailbox = find(folder)?;
            let report = sync::sync_folder(source, store, &mailbox, &options, &mut |_| true)?;
            match report.problem {
                Some(why) => Err(SyncError::Protocol(why)),
                None => Ok(report.marks_pushed),
            }
        }
        ImapAction::CreateFolder { name } => {
            let delimiter = hierarchy_delimiter(&listed);
            let server_name = server_folder_name(name, &delimiter)?;
            source.create_folder(&server_name)?;
            show_new_folder(source, store, &server_name, &options)?;
            Ok(1)
        }
        ImapAction::RenameFolder { folder, name } => {
            let from = find(folder)?;
            if from.role != Role::Other {
                return Err(refused("azmail-refuse-rename-built-in"));
            }
            let delimiter = hierarchy_delimiter(&listed);
            let to = server_folder_name(name, &delimiter)?;
            source.rename_folder(&from.server_name, &to)?;
            // The folder's files and marks follow its name; the next look at it records the new one.
            let renamed = folders::local_mailboxes(&source.list()?)
                .into_iter()
                .find(|mailbox| mailbox.server_name == to)
                .ok_or_else(|| SyncError::Protocol(String::from("the server lists no folder of that name")))?;
            if renamed.key != from.key {
                store
                    .move_prefix(&store::folder_prefix(&from.key), &store::folder_prefix(&renamed.key))
                    .map_err(|e| SyncError::Storage(e.to_string()))?;
            }
            sync::sync_folder(source, store, &renamed, &options, &mut |_| true)?;
            Ok(1)
        }
        ImapAction::DeleteFolder { folder } => {
            let gone = find(folder)?;
            if gone.role != Role::Other {
                return Err(refused("azmail-refuse-delete-built-in"));
            }
            // The copy here is held before the server is asked: a clock that cannot date the hold, or
            // a disk that cannot take it, stops the delete with nothing changed on the server.
            let clocks = store::Clocks::of(store, None);
            let at = clocks
                .hold_time(now)
                .map_err(|refusal| SyncError::Protocol(refusal.to_string()))?;
            source.delete_folder(&gone.server_name)?;
            store
                .move_prefix(&store::folder_prefix(&gone.key), &at.prefix(&gone.key))
                .map_err(|e| SyncError::Storage(e.to_string()))?;
            Ok(1)
        }
        ImapAction::CopyTo { from, uids, to } => {
            let (src, dst) = (find(from)?, find(to)?);
            let on_server = server_uids(uids);
            if on_server.is_empty() {
                return Err(SyncError::Protocol(String::from(
                    "these messages are only on this computer: the server has none to copy",
                )));
            }
            open_checked(source, store, &src)?;
            source.copy_messages(&on_server, &dst.server_name)?;
            // collapse-ok: the copy is done; a failed look at the target is the next sync's.
            let _ = sync::sync_folder(source, store, &dst, &options, &mut |_| true);
            Ok(on_server.len() as u64)
        }
        ImapAction::LoadOlder { folder, count } => {
            let mailbox = find(folder)?;
            let older = SyncOptions {
                older: Some(*count),
                ..options
            };
            let report = sync::sync_folder(source, store, &mailbox, &older, &mut |_| true)?;
            Ok(report.fetched)
        }
        ImapAction::Refresh { folder } => {
            let mailbox = find(folder)?;
            let report = sync::sync_folder(source, store, &mailbox, &options, &mut |_| true)?;
            Ok(report.fetched)
        }
        ImapAction::Move { from, uids, to } => move_to(source, store, &find(from)?, &find(to)?, uids, &options),
        ImapAction::SetKeywords { folder, uids, add, remove } => {
            set_keywords(source, store, &find(folder)?, uids, add, remove)
        }
        ImapAction::Judge { folder, uids, junk, to } => {
            let src = find(folder)?;
            let dst = to.as_deref().map(find).transpose()?;
            let set = [spam::feedback_keyword(*junk).to_string()];
            let off = [spam::feedback_keyword(!*junk).to_string()];
            let told = set_keywords(source, store, &src, uids, &set, &off);
            match dst {
                Some(dst) => {
                    if let Err(why) = told {
                        eprintln!("[azmail] the server did not take the spam mark of {folder}: {why}");
                    }
                    move_to(source, store, &src, &dst, uids, &options)
                }
                None => told,
            }
        }
        ImapAction::Delete { folder, uids } => {
            let src = find(folder)?;
            let (on_server, local_only): (Vec<u32>, Vec<u32>) =
                uids.iter().partition(|uid| **uid < LOCAL_UID_FLOOR);
            if !on_server.is_empty() {
                open_checked(source, store, &src)?;
                if src.role == Role::Trash {
                    source.delete_messages(&on_server)?;
                } else {
                    let Some(trash) = boxes.iter().find(|mailbox| mailbox.role == Role::Trash)
                    else {
                        return Err(refused("azmail-refuse-no-trash"));
                    };
                    source.move_messages(&on_server, &trash.server_name)?;
                    // collapse-ok: the delete is done; the Trash shows the mail at the next sync.
                    let _ = sync::sync_folder(source, store, trash, &options, &mut |_| true);
                }
                drop_local(store, &src.key, &on_server)?;
            }
            if !local_only.is_empty() {
                drop_local(store, &src.key, &local_only)?;
            }
            Ok((on_server.len() + local_only.len()) as u64)
        }
    }
}

/// A refusal of AzMail's own: the message `key` of the app's resources, said by the window.
fn refused(key: &str) -> SyncError {
    SyncError::Refused(Phrase::new(key))
}

/// Runs `work` and gives its answer; a panic in it is an `Err` with a plain sentence instead, so that the
/// window always gets an answer and never waits for one that does not come. Only a build that unwinds
/// can catch it: the shipped build aborts on a panic, as every azul app does.
pub fn guarded(work: impl FnOnce() -> Result<u64, String>) -> Result<u64, String> {
    catch_panic(work, || {
        String::from("The command stopped unexpectedly. Press Send/Receive to see what the server has now.")
    })
}

/// [`guarded`] for a command of the window: the panic's answer is the message `azmail-command-canceled`, which the
/// window says in its language.
pub fn guarded_action(work: impl FnOnce() -> Result<u64, SyncError>) -> Result<u64, SyncError> {
    catch_panic(work, || refused("azmail-command-canceled"))
}

fn catch_panic<E>(work: impl FnOnce() -> Result<u64, E>, canceled: impl FnOnce() -> E) -> Result<u64, E> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(answer) => answer,
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            eprintln!("[azmail] a command on the server stopped unexpectedly: {detail}");
            Err(canceled())
        }
    }
}

/// What the window says after a Send/Receive of an account with a mail server about mail the server no longer
/// has, about changes it refused and about steps that did not do their work: one sentence each, none when nothing of
/// the kind happened.
#[must_use]
pub fn imap_sentences(report: &SyncReport) -> Vec<Told> {
    use azul_appkit::l10n::{t, t_args, Arg};
    let SyncReport {
        folders,
        problems: _, // `told::steps`
        sweep_failed,
        rules,
        rules_problem,
        sieve,
        sieve_problem,
        ai,
        ai_problem,
        ai_problem_said,
        ai_remote,
        // of an Azlin account's drive
        restore_unknown: _,
        drops_waiting: _,
        waiting: _,
        keys: _,
        hold_refused: _,
        server: _,
        apps_read: _,
        apps_shared: _,
        server_problem: _,
    } = report;
    let mut sentences = told::steps(report);
    for folder in folders {
        if folder.removed > 0 {
            sentences.push(Told::News(t_args(
                "azmail-imap-removed-held",
                &[
                    ("count", Arg::from(folder.removed)),
                    ("folder", Arg::from(folder.display.as_str())),
                    (
                        "where",
                        Arg::from(format!("{}/{}/", store::REMOVED_PREFIX, folder.key)),
                    ),
                    ("days", Arg::from(crate::azlin_sync::HOLD_DAYS)),
                ],
            )));
        }
        if let (true, Some(why)) = (folder.kept_undated > 0, folder.clock_refused.as_deref()) {
            sentences.push(Told::Problem(t_args(
                "azmail-imap-hold-refused",
                &[
                    ("count", Arg::from(folder.kept_undated)),
                    ("why", Arg::from(why)),
                ],
            )));
        }
        if let Some(why) = folder.problem.as_deref() {
            sentences.push(Told::Problem(t_args(
                "azmail-imap-problem",
                &[
                    ("folder", Arg::from(folder.display.as_str())),
                    ("why", Arg::from(why)),
                ],
            )));
        }
    }
    if let Some(why) = sweep_failed {
        sentences.push(Told::Problem(t_args("azmail-imap-sweep-failed", &[("why", Arg::from(why.as_str()))])));
    }
    if let Some(outcome) = rules.as_ref().filter(|o| o.moved + o.marked + o.deleted > 0) {
        sentences.push(Told::News(t_args(
            "azmail-rules-done",
            &[
                ("moved", Arg::from(outcome.moved)),
                ("marked", Arg::from(outcome.marked)),
                ("deleted", Arg::from(outcome.deleted)),
            ],
        )));
    }
    if let Some(outcome) = rules.as_ref().filter(|o| o.server_only > 0) {
        sentences.push(Told::Problem(t_args("azmail-rules-server-only", &[("count", Arg::from(outcome.server_only))])));
    }
    if let Some(why) = rules_problem.as_deref() {
        sentences.push(Told::Problem(t_args("azmail-rules-problem", &[("why", Arg::from(why))])));
    }
    if let Some(ai) = ai.as_ref().filter(|a| a.labelled + a.categorised + a.suggested > 0) {
        sentences.push(Told::News(t_args(
            "azmail-ai-done",
            &[
                ("labelled", Arg::from(ai.labelled)),
                ("categorised", Arg::from(ai.categorised)),
                ("suggested", Arg::from(ai.suggested)),
            ],
        )));
    }
    if let Some(why) = ai_problem.as_deref() {
        // A reason that has words of its own (the runtime library is missing) is said in the language of the window.
        let said = ai_problem_said.as_ref().map(|said| {
            let args: Vec<(&str, Arg)> = said.args.iter().map(|(name, value)| (*name, Arg::from(value.as_str()))).collect();
            t_args(said.key, &args)
        });
        sentences.push(Told::Problem(t_args("azmail-ai-problem", &[("why", Arg::from(said.as_deref().unwrap_or(why)))])));
    }
    if let Some(remote) = ai_remote {
        // The badge: the text of mail left this device, and where it went.
        if remote.sent > 0 {
            sentences.push(Told::News(t_args("ai-remote-sent-to", &[("provider", Arg::from(remote.provider.as_str()))])));
        }
        if let Some(error) = remote.problem.as_ref() {
            sentences.push(Told::Problem(t_args(
                "azmail-ai-remote-problem",
                &[("provider", Arg::from(remote.provider.as_str())), ("why", Arg::from(azul_appkit::ai_remote::said_string(error)))],
            )));
        }
    }
    match sieve {
        Some(crate::sieve_run::Outcome::Uploaded(_)) => sentences.push(Told::News(t("azmail-sieve-uploaded"))),
        Some(crate::sieve_run::Outcome::Declined(name)) => {
            sentences.push(Told::News(t_args("azmail-sieve-declined", &[("name", Arg::from(name.as_str()))])));
        }
        Some(crate::sieve_run::Outcome::Current | crate::sieve_run::Outcome::Unavailable) | None => {}
    }
    if let Some(why) = sieve_problem.as_deref() {
        sentences.push(Told::Problem(t_args("azmail-sieve-problem", &[("why", Arg::from(why))])));
    }
    sentences
}

/// Files the mail written here that belongs in the server's Sent folder (a sent mail's copy: its UID
/// is from `send::LOCAL_UID_FLOOR` up) on the server, and takes it out of the folder here: the
/// next sync fetches the server's copy. A copy the server could not take stays for the next
/// Send/Receive. Returns how many went. Nothing happens on a server that has no Sent folder.
///
/// # Errors
///
/// The folder here cannot be read or written; an error of the server ends the upload with what it
/// did so far.
pub fn upload_sent_copies(
    source: &mut dyn MailSource,
    store: &MailStore,
) -> Result<u64, SyncError> {
    upload_local_copies(source, store, Role::Sent, &["\\Seen"])
}

/// Files the drafts written here (their UID is from `send::LOCAL_UID_FLOOR` up) in the server's Drafts folder,
/// with `\Draft`, and takes them out of the folder here: the next sync brings the server's copy, which is the
/// draft every other program of the user sees too. Returns how many went.
///
/// # Errors
///
/// As [`upload_sent_copies`].
pub fn upload_local_drafts(
    source: &mut dyn MailSource,
    store: &MailStore,
) -> Result<u64, SyncError> {
    upload_local_copies(source, store, Role::Drafts, &["\\Draft", "\\Seen"])
}

/// The messages of the local folder of `role` that were written here, filed on the server in its folder of that
/// role with `flags`, and taken out of the folder here.
fn upload_local_copies(
    source: &mut dyn MailSource,
    store: &MailStore,
    role: Role,
    flags: &[&str],
) -> Result<u64, SyncError> {
    let local: Vec<store::IndexEntry> = sync::read_index(store, role.key().unwrap_or("sent"))?
        .into_values()
        .filter(|entry| entry.uid >= LOCAL_UID_FLOOR)
        .collect();
    if local.is_empty() {
        return Ok(0);
    }
    let boxes = folders::local_mailboxes(&source.list()?);
    let Some(sent) = boxes.iter().find(|mailbox| mailbox.role == role) else {
        return Ok(0);
    };
    let mut sent_uids = Vec::new();
    for entry in &local {
        let bytes = store
            .get(&entry.path)
            .map_err(|e| SyncError::Storage(e.to_string()))?;
        let date = chrono::DateTime::parse_from_rfc3339(&entry.date)
            .ok()
            .map(|date| date.timestamp());
        source.append(&sent.server_name, &bytes, flags, date)?;
        sent_uids.push(entry.uid);
        let_go_of_filed(store, role, &sent.key, entry)?;
    }
    Ok(sent_uids.len() as u64)
}

/// The copy of `entry` is on the server: this one goes at once, so that a stop here never files it twice. A
/// draft that was sent or saved anew while it was on its way is gone here already, and whoever took it out
/// could not know of the server's copy: that one goes as soon as it can be named.
fn let_go_of_filed(store: &MailStore, role: Role, folder: &str, entry: &store::IndexEntry) -> Result<(), SyncError> {
    // The number may be a new draft's by now: that one is on no server.
    let here = sync::read_index(store, folder)?
        .get(&entry.uid)
        .is_some_and(|line| line.message_id == entry.message_id);
    if here {
        return drop_local(store, folder, &[entry.uid]);
    }
    if role == Role::Drafts && !entry.message_id.is_empty() {
        note_filed_draft(store, &entry.message_id).map_err(|e| SyncError::Storage(e.to_string()))?;
    }
    Ok(())
}

/// The file in the local Drafts folder that lists the server's drafts to delete at the next Send/Receive.
const DRAFT_DELETES: &str = "server-deletes.json";

/// The server drafts a saved or sent draft replaced: their UIDs, and the UIDVALIDITY they are the UIDs of.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct DraftDeletes {
    uidvalidity: u32,
    uids: Vec<u32>,
    /// Drafts a Send/Receive had filed and not fetched yet when they were sent: found by their Message-ID
    /// once they are here ([`note_filed_draft`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    message_ids: Vec<String>,
}

/// The most drafts that wait to be found by their Message-ID.
const MAX_FILED: usize = 100;

fn draft_deletes_key() -> String {
    format!("{}/{DRAFT_DELETES}", store::folder_prefix(Role::Drafts.key().unwrap_or("drafts")))
}

fn read_draft_deletes(store: &MailStore) -> std::io::Result<DraftDeletes> {
    match store.get(&draft_deletes_key()) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DraftDeletes::default()),
        Err(e) => Err(e),
    }
}

/// A draft that is the server's (its UID is the server's) was replaced by a new one or sent: the server's copy
/// is deleted at the next Send/Receive ([`apply_draft_deletes`]). Written before the draft is let go of here.
///
/// # Errors
///
/// The list cannot be read or written; nothing is noted then.
pub fn note_server_delete(store: &MailStore, uid: u32) -> std::io::Result<()> {
    let mut deletes = read_draft_deletes(store)?;
    if deletes.uids.is_empty() {
        deletes.uidvalidity = store
            .get(&store::state_key(Role::Drafts.key().unwrap_or("drafts")))
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| FolderState::from_json(&text))
            .map_or(0, |state| state.uidvalidity);
    }
    if !deletes.uids.contains(&uid) {
        deletes.uids.push(uid);
    }
    let text = serde_json::to_string(&deletes).map_err(std::io::Error::other)?;
    store.put(&draft_deletes_key(), text.as_bytes())
}

/// A draft that a Send/Receive has filed on the server and not fetched yet was replaced or sent: nothing here
/// names the server's copy, so it is noted by its Message-ID and deleted by the Send/Receive after the one that
/// fetches it.
///
/// # Errors
///
/// The list cannot be read or written.
pub fn note_filed_draft(store: &MailStore, message_id: &str) -> std::io::Result<()> {
    let mut deletes = read_draft_deletes(store)?;
    if deletes.message_ids.iter().any(|known| known == message_id) {
        return Ok(());
    }
    if deletes.message_ids.len() >= MAX_FILED {
        deletes.message_ids.remove(0);
    }
    deletes.message_ids.push(message_id.to_string());
    let text = serde_json::to_string(&deletes).map_err(std::io::Error::other)?;
    store.put(&draft_deletes_key(), text.as_bytes())
}

/// Turns the noted Message-IDs whose drafts were fetched meanwhile into the numbers the server knows them by.
fn find_filed_drafts(store: &MailStore) -> Result<(), SyncError> {
    let storage = |e: std::io::Error| SyncError::Storage(e.to_string());
    let deletes = read_draft_deletes(store).map_err(storage)?;
    if deletes.message_ids.is_empty() {
        return Ok(());
    }
    let index = sync::read_index(store, Role::Drafts.key().unwrap_or("drafts"))?;
    let found: Vec<(u32, String)> = index
        .into_values()
        .filter(|entry| entry.uid < LOCAL_UID_FLOOR && deletes.message_ids.contains(&entry.message_id))
        .map(|entry| (entry.uid, entry.message_id))
        .collect();
    for (uid, _) in &found {
        note_server_delete(store, *uid).map_err(storage)?;
    }
    let mut left = read_draft_deletes(store).map_err(storage)?;
    left.message_ids.retain(|id| !found.iter().any(|(_, known)| known == id));
    let text = serde_json::to_string(&left).map_err(|e| SyncError::Storage(e.to_string()))?;
    store.put(&draft_deletes_key(), text.as_bytes()).map_err(storage)
}

/// Deletes on the server the drafts that replaced ones ([`note_server_delete`]) took the place of, and clears
/// the list. A server that has no Drafts folder, or renumbered it since, deletes nothing (a renumbered folder's
/// UIDs name other messages; the list is dropped then). Returns how many were deleted.
///
/// # Errors
///
/// The list cannot be read or cleared, or the server refused: the list stays for the next Send/Receive.
pub fn apply_draft_deletes(source: &mut dyn MailSource, store: &MailStore) -> Result<u64, SyncError> {
    let storage = |e: std::io::Error| SyncError::Storage(e.to_string());
    find_filed_drafts(store)?;
    let deletes = read_draft_deletes(store).map_err(storage)?;
    if deletes.uids.is_empty() {
        return Ok(0);
    }
    let boxes = folders::local_mailboxes(&source.list()?);
    let Some(drafts) = boxes.iter().find(|mailbox| mailbox.role == Role::Drafts) else {
        return Ok(0);
    };
    let selected = source.select_rw(&drafts.server_name)?;
    if deletes.uidvalidity != 0 && deletes.uidvalidity != selected.uidvalidity {
        clear_deleted(store, &deletes).map_err(storage)?;
        return Ok(0);
    }
    source.delete_messages(&deletes.uids)?;
    clear_deleted(store, &deletes).map_err(storage)?;
    Ok(deletes.uids.len() as u64)
}

/// Takes the drafts of `done` off the list. What was noted while the server was asked stays.
fn clear_deleted(store: &MailStore, done: &DraftDeletes) -> std::io::Result<()> {
    let mut left = read_draft_deletes(store)?;
    left.uids.retain(|uid| !done.uids.contains(uid));
    if left.uids.is_empty() {
        left.uidvalidity = 0;
    }
    let text = serde_json::to_string(&left).map_err(std::io::Error::other)?;
    store.put(&draft_deletes_key(), text.as_bytes())
}

/// Takes the mail written here out of `folder` when the server has the same message (its
/// Message-ID) in it: a provider that files the copy of a sent mail itself (Gmail, Outlook), or a
/// copy this computer filed on the server whose local twin could not be removed. Returns how many
/// went.
///
/// # Errors
///
/// The folder here cannot be read or written.
pub fn drop_twins(store: &MailStore, folder: &str) -> Result<u64, SyncError> {
    let index = sync::read_index(store, folder)?;
    let on_server: BTreeSet<&str> = index
        .values()
        .filter(|entry| entry.uid < LOCAL_UID_FLOOR && !entry.message_id.is_empty())
        .map(|entry| entry.message_id.as_str())
        .collect();
    let twins: Vec<u32> = index
        .values()
        .filter(|entry| {
            entry.uid >= LOCAL_UID_FLOOR && on_server.contains(entry.message_id.as_str())
        })
        .map(|entry| entry.uid)
        .collect();
    if twins.is_empty() {
        return Ok(0);
    }
    drop_local(store, folder, &twins)?;
    Ok(twins.len() as u64)
}

/// The messages of the folder `folder` that match `query` on the server and are not downloaded (below the
/// folder's floor, `FolderState::floor_uid`): what the search here cannot see ([`crate::search::needs_the_server`]).
/// Every word of the query must be in the message's header or text (`UID SEARCH TEXT`); a word with a control
/// character is left out, and at most 8 words are asked. Empty for a folder that is whole here.
///
/// # Errors
///
/// The server refused the search or the connection broke.
pub fn server_search(
    source: &mut dyn MailSource,
    store: &MailStore,
    folder: &str,
    query: &str,
) -> Result<Vec<u32>, SyncError> {
    let state = match store.get(&store::state_key(folder)) {
        Ok(bytes) => String::from_utf8(bytes)
            .ok()
            .and_then(|text| FolderState::from_json(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(SyncError::Storage(e.to_string())),
    };
    let Some(state) = state.filter(|state| state.floor_uid > 0 && !state.server_name.is_empty()) else {
        return Ok(Vec::new());
    };
    let words: Vec<&str> = query
        .split_whitespace()
        .filter(|word| !word.chars().any(char::is_control))
        .take(8)
        .collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    source.select(&state.server_name)?;
    let found = source.search_text(&words)?.unwrap_or_default();
    let mut left_out: Vec<u32> = found.into_iter().filter(|uid| *uid < state.floor_uid).collect();
    left_out.sort_unstable();
    Ok(left_out)
}

/// The hierarchy delimiter of the server's folders (`/` or `.`), from its listing; `/` for a flat server.
fn hierarchy_delimiter(listed: &[folders::ServerMailbox]) -> String {
    listed
        .iter()
        .find_map(|mailbox| mailbox.delimiter.clone())
        .filter(|delimiter| !delimiter.is_empty())
        .unwrap_or_else(|| String::from("/"))
}

/// The server's name (modified UTF-7) for the folder a person named `typed`, the hierarchy written with `/`.
///
/// # Errors
///
/// An empty name, a control character, a wildcard (`*`, `%`), or a name over 200 characters.
pub fn server_folder_name(typed: &str, delimiter: &str) -> Result<String, SyncError> {
    let parts: Vec<&str> = typed
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    // The name as the person typed it, quoted, ends each of the four refusals.
    let bad = |key: &str| SyncError::Refused(Phrase::new(key).arg("name", format!("{typed:?}")));
    if parts.is_empty() {
        return Err(bad("azmail-refuse-name-empty"));
    }
    if typed.chars().any(|c| c.is_control() || matches!(c, '*' | '%')) {
        return Err(bad("azmail-refuse-name-chars"));
    }
    if parts.iter().any(|part| part.contains(delimiter)) {
        return Err(SyncError::Refused(
            Phrase::new("azmail-refuse-name-delimiter")
                .arg("delimiter", delimiter)
                .arg("name", format!("{typed:?}")),
        ));
    }
    let joined = parts.join(delimiter);
    if joined.chars().count() > 200 {
        return Err(bad("azmail-refuse-name-long"));
    }
    Ok(crate::mutf7::encode(&joined))
}

/// Shows the folder just made: it is synced once, which gives it its place in the folder pane.
fn show_new_folder(
    source: &mut dyn MailSource,
    store: &MailStore,
    server_name: &str,
    options: &SyncOptions,
) -> Result<(), SyncError> {
    let made = folders::local_mailboxes(&source.list()?)
        .into_iter()
        .find(|mailbox| mailbox.server_name == server_name)
        .ok_or_else(|| SyncError::Protocol(String::from("the server lists no folder of that name")))?;
    sync::sync_folder(source, store, &made, options, &mut |_| true).map(|_| ())
}

/// The messages `uids` of `src` into `dst`: on the server, then here.
fn move_to(
    source: &mut dyn MailSource,
    store: &MailStore,
    src: &LocalMailbox,
    dst: &LocalMailbox,
    uids: &[u32],
    options: &SyncOptions,
) -> Result<u64, SyncError> {
    let on_server = server_uids(uids);
    if on_server.is_empty() {
        return Err(SyncError::Protocol(String::from(
            "these messages are only on this computer: the server has none to move",
        )));
    }
    open_checked(source, store, src)?;
    source.move_messages(&on_server, &dst.server_name)?;
    drop_local(store, &src.key, &on_server)?;
    // The messages show in their new folder at once. They are on the server whatever
    // this answers: the next Send/Receive brings them.
    // collapse-ok: the move is done; a failed look at the target is the next sync's.
    let _ = sync::sync_folder(source, store, dst, options, &mut |_| true);
    Ok(on_server.len() as u64)
}

/// Whether `keyword` is one that IMAP and JMAP both take: 1 to [`MAX_KEYWORD`] printable ASCII characters, none of
/// those a flag list or a quoted string cannot hold (`(`, `)`, `{`, `]`, `%`, `*`, `"`, `\`). A word that starts with
/// `\` is a system flag (`\Seen`), which has its own commands.
#[must_use]
pub fn valid_keyword(keyword: &str) -> bool {
    !keyword.is_empty()
        && keyword.len() <= MAX_KEYWORD
        && keyword
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'(' | b')' | b'{' | b']' | b'%' | b'*' | b'"' | b'\\'))
}

/// The lists of keywords of one action are all usable and not too long.
fn check_keywords(add: &[String], remove: &[String]) -> Result<(), SyncError> {
    if add.len() > MAX_KEYWORDS || remove.len() > MAX_KEYWORDS {
        return Err(SyncError::Protocol(format!("at most {MAX_KEYWORDS} keywords are changed at once")));
    }
    match add.iter().chain(remove).find(|keyword| !valid_keyword(keyword)) {
        Some(bad) => Err(SyncError::Protocol(format!(
            "{bad:?} is no keyword: it is 1 to {MAX_KEYWORD} printable characters without ( ) {{ ] % * \" \\"
        ))),
        None => Ok(()),
    }
}

/// Sets and takes off keywords of the messages `uids` of `mailbox`: on the server for those it has, then in the
/// lines here (those written here have no server copy). A keyword in both lists ends up set.
fn set_keywords(
    source: &mut dyn MailSource,
    store: &MailStore,
    mailbox: &LocalMailbox,
    uids: &[u32],
    add: &[String],
    remove: &[String],
) -> Result<u64, SyncError> {
    check_keywords(add, remove)?;
    let on_server = server_uids(uids);
    if !on_server.is_empty() && !(add.is_empty() && remove.is_empty()) {
        open_checked(source, store, mailbox)?;
        for keyword in remove {
            source.store_flags(&on_server, keyword, false)?;
        }
        for keyword in add {
            source.store_flags(&on_server, keyword, true)?;
        }
    }
    set_local_keywords(store, &mailbox.key, uids, add, remove)?;
    Ok(uids.len() as u64)
}

/// The keywords in the lines of `uids` of `folder` here: those of `remove` off, then those of `add` on (case does
/// not tell keywords apart). The index is written when a line changed.
///
/// # Errors
///
/// The index cannot be read or written.
pub(crate) fn set_local_keywords(
    store: &MailStore,
    folder: &str,
    uids: &[u32],
    add: &[String],
    remove: &[String],
) -> Result<(), SyncError> {
    check_keywords(add, remove)?;
    let mut index = sync::read_index(store, folder)?;
    let mut changed = false;
    for uid in uids {
        let Some(entry) = index.get_mut(uid) else {
            continue;
        };
        let before = entry.flags.clone();
        entry.flags.retain(|f| !remove.iter().any(|r| r.eq_ignore_ascii_case(f)));
        for keyword in add {
            if !entry.flags.iter().any(|f| f.eq_ignore_ascii_case(keyword)) {
                entry.flags.push(keyword.clone());
            }
        }
        changed |= entry.flags != before;
    }
    if changed {
        let lines: Vec<IndexEntry> = index.into_values().collect();
        store
            .put(&store::index_key(folder), store::index_to_jsonl(&lines).as_bytes())
            .map_err(|e| SyncError::Storage(e.to_string()))?;
    }
    Ok(())
}

/// The UIDs of `uids` the server has: the others are mail written here.
fn server_uids(uids: &[u32]) -> Vec<u32> {
    uids.iter()
        .copied()
        .filter(|uid| *uid < LOCAL_UID_FLOOR)
        .collect()
}

/// Opens `mailbox` for changes and checks that the server still numbers it as the last
/// Send/Receive found it: after a renumbering the UIDs here name other messages.
fn open_checked(
    source: &mut dyn MailSource,
    store: &MailStore,
    mailbox: &LocalMailbox,
) -> Result<(), SyncError> {
    let selected = source.select_rw(&mailbox.server_name)?;
    let known = match store.get(&store::state_key(&mailbox.key)) {
        Ok(bytes) => String::from_utf8(bytes)
            .ok()
            .and_then(|text| FolderState::from_json(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(SyncError::Storage(e.to_string())),
    };
    match known {
        Some(state) if state.uidvalidity != 0 && state.uidvalidity != selected.uidvalidity => {
            Err(SyncError::Protocol(String::from(
                "the server renumbered this folder: run Send/Receive first",
            )))
        }
        _ => Ok(()),
    }
}

/// Takes `uids` out of the folder `folder` here - their files, their lines and their marks - once
/// the server has them elsewhere (or no longer has them). Nothing is held: the copy on the server
/// is the one that counts.
pub(crate) fn drop_local(store: &MailStore, folder: &str, uids: &[u32]) -> Result<(), SyncError> {
    let storage = |e: std::io::Error| SyncError::Storage(e.to_string());
    let gone: BTreeSet<u32> = uids.iter().copied().collect();
    let mut index = sync::read_index(store, folder)?;
    for uid in &gone {
        if let Some(entry) = index.remove(uid) {
            match store.delete(&entry.path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(storage(e)),
            }
        }
    }
    let lines: Vec<store::IndexEntry> = index.into_values().collect();
    store
        .put(
            &store::index_key(folder),
            store::index_to_jsonl(&lines).as_bytes(),
        )
        .map_err(storage)?;
    // The marks of messages that are gone are no marks any more.
    if let Ok(mut marks) = crate::read_flags(store, folder) {
        let before = (marks.read.len(), marks.flagged.len());
        marks.read.retain(|uid, _| !gone.contains(uid));
        marks.flagged.retain(|uid, _| !gone.contains(uid));
        if (marks.read.len(), marks.flagged.len()) != before {
            store
                .put(
                    &crate::listing::flags_key(folder),
                    marks.to_json().as_bytes(),
                )
                .map_err(storage)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "imap_actions_test.rs"]
mod imap_actions_test;

#[cfg(test)]
#[path = "imap_actions_ai_test.rs"]
mod imap_actions_ai_test;
