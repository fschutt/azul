//! Rules at work on this computer: the new mail of the Inbox is looked at after each Send / Receive and the rules'
//! actions are carried out as the person would do them (file in a folder, mark read, star, delete).
//!
//! The rules are `rules.json` of the account ([`crate::rules`]); a server with Sieve can run them itself, before any
//! program sees the mail, and a server without it cannot. This is for that case, and it reads the same conditions
//! ([`crate::rules::plan`]), so a rule does what its name says on either.
//!
//! A rule is for mail that arrives after the rule is there: [`State`] says which messages of the Inbox were looked at,
//! and what is in the Inbox when the rules are first switched on is left alone ([`watch_from_now`]). An action that
//! only a server can do (a keyword, a forward) is not done here and is said in the outcome. A server that refuses a
//! command stops the pass: nothing is marked as looked at, so the next Send / Receive tries again.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    account, folders,
    imap_actions::{self, ImapAction},
    rules::{self, Action, Facts, RuleSet},
    store::{state_key, DriveFolder, FolderState, MailStore},
    sync::{self, FolderReport, MailSource, SyncError, SyncOptions},
};

/// The file of what was looked at, in the account's mail folder.
pub const STATE_FILE: &str = "rules-state.json";
const STATE_FORMAT: &str = "azmail.rules-state";
/// The folder the rules look at: where mail arrives.
pub const FOLDER: &str = "inbox";
/// The most messages one pass looks at: a folder that has many new messages (a first download) is done in turns.
pub const MOST_PER_PASS: usize = 2000;

/// Which messages of the Inbox the rules have looked at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub format: String,
    /// The Inbox's UIDVALIDITY when it was written: a folder the server renumbered starts again.
    #[serde(default)]
    pub uidvalidity: u32,
    /// Every message up to this UID was looked at.
    #[serde(default)]
    pub seen: u32,
}

impl State {
    /// The file in `store`; `None` when there is none or it is no file of this AzMail (the rules start from now).
    pub fn read(store: &MailStore) -> Option<State> {
        let bytes = store.get(STATE_FILE).ok()?;
        let state: State = serde_json::from_slice(&bytes).ok()?;
        (state.format == STATE_FORMAT).then_some(state)
    }

    fn write(&self, store: &MailStore) -> Result<(), SyncError> {
        let file = State {
            format: STATE_FORMAT.to_string(),
            ..self.clone()
        };
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| SyncError::Storage(e.to_string()))?;
        store.put(STATE_FILE, &bytes).map_err(|e| SyncError::Storage(e.to_string()))
    }
}

/// The account's own folder in the AzMail folder `root`, where `rules.json` is, next to `account.json`.
fn account_store(root: &DriveFolder, account_id: &str) -> MailStore {
    MailStore::new(account::account_dir(root, account_id))
}

/// The account's rules. No file is no rules. A file that cannot be used says why, and nothing runs until it is mended.
///
/// # Errors
///
/// The file cannot be read, or is no rules file of this AzMail, or has a rule that cannot run.
pub fn read_rules(root: &DriveFolder, account_id: &str) -> Result<RuleSet, String> {
    match account_store(root, account_id).get(rules::FILE) {
        Ok(bytes) => RuleSet::from_json(&String::from_utf8_lossy(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(RuleSet::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes the account's rules file (whole or not at all).
///
/// # Errors
///
/// The file cannot be written.
pub fn write_rules(root: &DriveFolder, account_id: &str, json: &str) -> Result<(), String> {
    account_store(root, account_id).put(rules::FILE, json.as_bytes()).map_err(|e| e.to_string())
}

/// The Inbox's state file as the sync wrote it: its UIDVALIDITY and the last UID it holds.
fn inbox_state(store: &MailStore) -> Option<FolderState> {
    let bytes = store.get(&state_key(FOLDER)).ok()?;
    FolderState::from_json(&String::from_utf8(bytes).ok()?)
}

/// The rules look at mail that arrives from now on: what the Inbox holds now is left alone. Called when the first
/// rule is saved, and by [`plan`] when there is no state yet.
///
/// # Errors
///
/// The state file cannot be written.
pub fn watch_from_now(store: &MailStore) -> Result<State, SyncError> {
    let state = match inbox_state(store) {
        Some(inbox) => State {
            uidvalidity: inbox.uidvalidity,
            seen: inbox.last_uid,
            ..State::default()
        },
        None => State::default(),
    };
    state.write(store)?;
    Ok(state)
}

/// What the rules decided for the new mail of the Inbox.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The UID of the last message looked at (the state after the pass).
    pub last: u32,
    /// The messages looked at.
    pub looked_at: u64,
    /// What to do, by UID, in the order of the rules.
    pub steps: BTreeMap<u32, Vec<Action>>,
    /// The Inbox's UIDVALIDITY.
    pub uidvalidity: u32,
}

/// Looks at the messages of the Inbox that came after `state` and says what the rules do with each. A message whose
/// file cannot be read is not looked at and is left for the next pass (the pass stops before it).
///
/// # Errors
///
/// The index cannot be read.
pub fn plan(store: &MailStore, rules: &RuleSet, state: &State) -> Result<Plan, SyncError> {
    let uidvalidity = inbox_state(store).map_or(0, |inbox| inbox.uidvalidity);
    let mut out = Plan {
        last: state.seen,
        uidvalidity,
        ..Plan::default()
    };
    if state.uidvalidity != 0 && uidvalidity != 0 && state.uidvalidity != uidvalidity {
        // The server renumbered the folder: the UIDs of before mean other messages. Start from what is there now.
        out.last = inbox_state(store).map_or(0, |inbox| inbox.last_uid);
        return Ok(out);
    }
    let index = sync::read_index(store, FOLDER)?;
    for (uid, entry) in index.iter().filter(|(uid, _)| **uid > state.seen).take(MOST_PER_PASS) {
        let Ok(bytes) = store.get(&entry.path) else {
            break;
        };
        let facts = Facts::of(entry, &bytes);
        let actions = rules::plan(rules, &facts);
        if !actions.is_empty() {
            out.steps.insert(*uid, actions);
        }
        out.last = *uid;
        out.looked_at += 1;
    }
    Ok(out)
}

/// What a pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub looked_at: u64,
    pub moved: u64,
    pub marked: u64,
    pub deleted: u64,
    /// Messages with an action that only a server can do: they were not forwarded, or have no keyword.
    pub server_only: u64,
    /// What was not done, and why (an action only a server can do, a folder the server has not).
    pub notes: Vec<String>,
}

/// The messages by what happens to them: `(mark read, star, move to a folder (its name as the rule says it), delete)`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Sorted {
    read: Vec<u32>,
    star: Vec<u32>,
    moves: BTreeMap<String, Vec<u32>>,
    delete: Vec<u32>,
    server_only: u64,
    notes: Vec<String>,
}

/// The actions of the plan by kind. A message is filed or deleted once: the first of its actions that does that wins.
fn sort(plan: &Plan) -> Sorted {
    let mut sorted = Sorted::default();
    for (uid, actions) in &plan.steps {
        let mut leaves = false;
        sorted.server_only += u64::from(actions.iter().any(|action| match action {
            Action::Tag { .. } | Action::Forward { .. } => true,
            Action::MarkRead | Action::Flag | Action::MoveTo { .. } | Action::Delete => false,
        }));
        for action in actions {
            match action {
                Action::MarkRead => sorted.read.push(*uid),
                Action::Flag => sorted.star.push(*uid),
                Action::MoveTo { folder } if !leaves => {
                    leaves = true;
                    sorted.moves.entry(folder.clone()).or_default().push(*uid);
                }
                Action::Delete if !leaves => {
                    leaves = true;
                    sorted.delete.push(*uid);
                }
                Action::MoveTo { .. } | Action::Delete => {}
                Action::Tag { tag } => {
                    sorted.notes.push(format!("message {uid}: the keyword {tag} is set by the server's own rules only"));
                }
                Action::Forward { address } => {
                    sorted.notes.push(format!("message {uid}: forwarding to {address} is done by the server's own rules only"));
                }
            }
        }
    }
    sorted
}

/// Whether a rule that says `name` means the folder.
fn is_named(name: &str, server_name: &str, display: &str) -> bool {
    server_name == name || display.eq_ignore_ascii_case(name)
}

/// The folders that rules which are on file mail in and that the server does not have (`folders`: all of the account, as the pass found
/// them), each once, by the name the rule has.
#[must_use]
pub fn folders_gone(rules: &RuleSet, folders: &[FolderReport]) -> Vec<String> {
    let mut gone: Vec<String> = Vec::new();
    for action in rules.rules.iter().filter(|rule| rule.enabled).flat_map(|rule| &rule.actions) {
        let Action::MoveTo { folder } = action else {
            continue;
        };
        if !gone.contains(folder) && !folders.iter().any(|f| is_named(folder, &f.server_name, &f.display)) {
            gone.push(folder.clone());
        }
    }
    gone
}

/// Carries out the plan on `source` (signed in) and in the local copy, and writes the state when it all went through.
///
/// # Errors
///
/// A server that refused a command: the pass stops, and the state stays as it was.
pub fn apply(
    source: &mut dyn MailSource,
    store: &MailStore,
    plan: &Plan,
    options: &SyncOptions,
) -> Result<Outcome, SyncError> {
    let sorted = sort(plan);
    let mut outcome = Outcome {
        looked_at: plan.looked_at,
        server_only: sorted.server_only,
        notes: sorted.notes.clone(),
        ..Outcome::default()
    };
    // The marks first, so that the server has them when the messages move.
    if !sorted.read.is_empty() || !sorted.star.is_empty() {
        let mut marks = crate::listing::LocalFlags::create();
        marks.read.extend(sorted.read.iter().map(|uid| (*uid, true)));
        marks.flagged.extend(sorted.star.iter().map(|uid| (*uid, true)));
        crate::save_marks(store, FOLDER, &marks).map_err(SyncError::Storage)?;
        let pushed = imap_actions::run_with(source, store, &ImapAction::PushMarks { folder: FOLDER.to_string() }, options)?;
        outcome.marked += pushed;
    }
    if !sorted.moves.is_empty() {
        let listed = folders::local_mailboxes(&source.list()?);
        for (name, uids) in &sorted.moves {
            let target = listed.iter().find(|m| is_named(name, &m.server_name, &m.display));
            match target {
                Some(target) if target.key != FOLDER => {
                    let action = ImapAction::Move {
                        from: FOLDER.to_string(),
                        uids: uids.clone(),
                        to: target.key.clone(),
                    };
                    outcome.moved += imap_actions::run_with(source, store, &action, options)?;
                }
                Some(_) => {}
                // The mail stays in the Inbox; every pass says so until the folder is there or the rule is off ([`folders_gone`]).
                None => {}
            }
        }
    }
    if !sorted.delete.is_empty() {
        let action = ImapAction::Delete {
            folder: FOLDER.to_string(),
            uids: sorted.delete.clone(),
        };
        outcome.deleted += imap_actions::run_with(source, store, &action, options)?;
    }
    State {
        uidvalidity: plan.uidvalidity,
        seen: plan.last,
        ..State::default()
    }
    .write(store)?;
    Ok(outcome)
}

/// The pass after a Send / Receive: the rules of the account (`rules` is `None` when it has none or its file says
/// nothing useful), over `source`, which is signed in and still open.
///
/// # Errors
///
/// As [`apply`] and [`plan`].
pub fn after_sync(
    source: &mut dyn MailSource,
    store: &MailStore,
    rules: Option<&RuleSet>,
    options: &SyncOptions,
) -> Result<Outcome, SyncError> {
    let state = match State::read(store) {
        Some(state) => state,
        // No state yet: the rules start from now.
        None => watch_from_now(store)?,
    };
    let Some(rules) = rules.filter(|r| r.rules.iter().any(|rule| rule.enabled)) else {
        // No rule is on: what arrives meanwhile is no business of a rule that is switched on later.
        let now = inbox_state(store).map_or((state.uidvalidity, state.seen), |inbox| (inbox.uidvalidity, inbox.last_uid));
        if now != (state.uidvalidity, state.seen) {
            State {
                uidvalidity: now.0,
                seen: now.1,
                ..State::default()
            }
            .write(store)?;
        }
        return Ok(Outcome::default());
    };
    let plan = plan(store, rules, &state)?;
    let outcome = apply(source, store, &plan, options)?;
    // A server that has the rules forwarded and tagged these messages itself.
    let server_only = if crate::sieve_run::is_on_the_server(store, rules) { 0 } else { outcome.server_only };
    Ok(Outcome { server_only, ..outcome })
}

#[cfg(test)]
#[path = "rules_run_test.rs"]
mod rules_run_test;
