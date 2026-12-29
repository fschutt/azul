//! The on-device sorting pass: plain-text rules, the words and headers first, a model only for the rest.
//!
//! It is a second pass beside [`crate::rules_run`], not a part of it. The rules are the account's `ai-rules.json`
//! (`azul_localai::sorter::RuleFile`); a server's Sieve cannot answer a question to a model, so they are not in
//! `rules.json`, and `RuleSet` and `Facts` stay as they are. The state is its own file. A model that fails never
//! stops the other pass, and the other pass never stops this one.
//!
//! What a pass does with a verdict, in this version:
//!
//! * a label is written as a tag into the message's own file (`X-Azlin-Tags`),
//! * a category is written as the category header, and only to a message that is still in Primary,
//! * a folder, an archive and a "mark read" are NOT done. They are returned as suggestions
//!   ([`Plan::suggestions`]) that the list can offer with one click, because they move mail on a server.
//!
//! Every change is written to `ai-applied.jsonl` with what was there before, so that [`undo`] puts it back. No model
//! decision deletes, forwards or files mail on its own.
//!
//! A mail whose file cannot be read (a big attachment of an Azlin account is fetched on demand) is skipped, and the
//! pass stops before it so that the next pass looks at it again.

use std::collections::BTreeMap;

use azul_localai::{
    ask::Classifier,
    limits::{Limits, Note},
    sorter::{self, Action as AiAction, MailView, Rule, RuleFile, Stage, VerdictCache, Why},
};
use azul_pim::mail_address::{parse_mailbox, split_address_line};
use serde::{Deserialize, Serialize};

use crate::{
    account,
    categories::{self, Category},
    kept::{self, Kept},
    rules::Facts,
    store::{self, state_key, DriveFolder, FolderState, IndexEntry, MailStore},
    sync::{self, SyncError},
};

/// The account's sorting rules, next to `rules.json`.
pub const RULES_FILE: &str = "ai-rules.json";
/// What was looked at, in the account's mail folder.
pub const STATE_FILE: &str = "ai-state.json";
const STATE_FORMAT: &str = "azmail.ai-state";
/// The chances the model gave, one line each (`azul_localai::sorter::VerdictCache`).
pub const VERDICTS_FILE: &str = "ai-verdicts.tsv";
/// What was changed, with what was there before: one JSON line each.
pub const APPLIED_FILE: &str = "ai-applied.jsonl";
/// The mails the model takes for a fraud, by their own bytes: one sign among others ([`crate::phish::Look::add_model`]).
pub const SUSPECTS_FILE: &str = "ai-suspects.json";
/// The most of them that are kept: a new one takes the place of the oldest.
const MOST_SUSPECTS: usize = 5_000;

/// What [`SUSPECTS_FILE`] holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspects {
    /// The mails by their own bytes ([`crate::vouch::identity`]), the oldest first.
    pub mails: Vec<String>,
}

/// What became of the list of suspects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listed {
    Added,
    WasThere,
}

impl Suspects {
    /// Adds a mail. Once there are `most`, the oldest goes: the newest mail is the one that the person reads.
    fn add(&mut self, mail: String, most: usize) -> Listed {
        if self.mails.contains(&mail) {
            return Listed::WasThere;
        }
        self.mails.push(mail);
        let too_many = self.mails.len().saturating_sub(most);
        self.mails.drain(..too_many);
        Listed::Added
    }
}

impl kept::Contents for Suspects {
    const FILE: &'static str = SUSPECTS_FILE;
    const VERSION: u64 = 1;
}

/// The folder the pass looks at: where mail arrives.
pub const FOLDER: &str = "inbox";
/// The most lines of [`APPLIED_FILE`]: the oldest go first.
pub const MOST_APPLIED: usize = 5000;

/// Which messages of the Inbox were looked at, and with which rules.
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
    /// The fingerprint of the rules of the last pass (`azul_localai::sorter::rules_hash`).
    #[serde(default)]
    pub rules_hash: String,
}

impl State {
    /// The file in `store`; `None` when there is none or it is no file of this AzMail.
    pub fn read(store: &MailStore) -> Option<State> {
        let bytes = store.get(STATE_FILE).ok()?;
        let state: State = serde_json::from_slice(&bytes).ok()?;
        (state.format == STATE_FORMAT).then_some(state)
    }

    fn write(&self, store: &MailStore) -> Result<(), SyncError> {
        let file = State { format: STATE_FORMAT.to_string(), ..self.clone() };
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| SyncError::Storage(e.to_string()))?;
        store.put(STATE_FILE, &bytes).map_err(|e| SyncError::Storage(e.to_string()))
    }
}

fn account_store(root: &DriveFolder, account_id: &str) -> MailStore {
    MailStore::new(account::account_dir(root, account_id))
}

/// The account's sorting rules. No file is no rules. A file that cannot be used says why, and nothing runs until it is mended.
///
/// # Errors
///
/// The file cannot be read or is no sorting rules file.
pub fn read_rules(root: &DriveFolder, account_id: &str) -> Result<(Vec<Rule>, Vec<Note>), String> {
    match account_store(root, account_id).get(RULES_FILE) {
        Ok(bytes) => RuleFile::from_json(&String::from_utf8_lossy(&bytes)).map(|(file, notes)| (file.rules, notes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Vec::new(), Vec::new())),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes the account's sorting rules (whole or not at all).
///
/// # Errors
///
/// The file cannot be written.
pub fn write_rules(root: &DriveFolder, account_id: &str, file: &RuleFile) -> Result<(), String> {
    account_store(root, account_id).put(RULES_FILE, file.to_json().as_bytes()).map_err(|e| e.to_string())
}

/// [`write_rules`] for the text of the file (the page keeps the newest text of each account while a write runs).
///
/// # Errors
///
/// The file cannot be written.
pub fn write_rules_json(root: &DriveFolder, account_id: &str, json: &str) -> Result<(), String> {
    account_store(root, account_id).put(RULES_FILE, json.as_bytes()).map_err(|e| e.to_string())
}

fn inbox_state(store: &MailStore) -> Option<FolderState> {
    let bytes = store.get(&state_key(FOLDER)).ok()?;
    FolderState::from_json(&String::from_utf8(bytes).ok()?)
}

/// The pass looks at mail that arrives from now on: what the Inbox holds when the rules are first switched on is left alone,
/// until the person asks for a run over it ([`State::default`] with `seen` 0 is that run).
///
/// # Errors
///
/// The state file cannot be written.
pub fn watch_from_now(store: &MailStore) -> Result<State, SyncError> {
    let state = match inbox_state(store) {
        Some(inbox) => State { uidvalidity: inbox.uidvalidity, seen: inbox.last_uid, ..State::default() },
        None => State::default(),
    };
    state.write(store)?;
    Ok(state)
}

/// `Name <address>` into its two parts.
fn name_and_address(from: &str) -> (String, String) {
    let first = split_address_line(from).into_iter().next().unwrap_or_default();
    let mailbox = parse_mailbox(&first);
    (mailbox.name, mailbox.address)
}

/// What the sorter reads of a message file.
#[must_use]
pub fn mail_view(entry: &IndexEntry, bytes: &[u8]) -> MailView {
    let facts = Facts::of(entry, bytes);
    let (from_name, from_addr) = name_and_address(&entry.from);
    let text = crate::message::parse_view(bytes).map(|view| view.text).unwrap_or_default();
    // A text/calendar part is a part of the body, not of the header: a plain search of the file for the type is enough.
    let lower: Vec<u8> = bytes.iter().map(u8::to_ascii_lowercase).collect();
    let has_calendar_part = lower.windows(13).any(|w| w == b"text/calendar");
    MailView { from_name, from_addr, subject: entry.subject.clone(), body: text, headers: facts.headers, has_calendar_part }
}

/// One rule that said yes to a message.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub rule_id: String,
    pub action: AiAction,
    pub stage: Stage,
    pub why: Vec<Why>,
}

/// What the pass decided.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// The Inbox's UIDVALIDITY.
    pub uidvalidity: u32,
    /// The UID of the last message looked at (the state after the pass).
    pub last: u32,
    pub looked_at: u64,
    /// Questions that really went to the model.
    pub asked: usize,
    /// The rules that said yes, by UID.
    pub hits: BTreeMap<u32, Vec<Hit>>,
    /// What was cut or capped.
    pub notes: Vec<Note>,
}

impl Plan {
    /// The hits whose action this version does not carry out: they move mail on a server, so the person says yes first.
    #[must_use]
    pub fn suggestions(&self) -> Vec<(u32, &Hit)> {
        self.hits
            .iter()
            .flat_map(|(uid, hits)| hits.iter().map(move |h| (*uid, h)))
            .filter(|(_, h)| matches!(h.action, AiAction::Folder { .. } | AiAction::Archive | AiAction::MarkRead))
            .collect()
    }
}

/// Looks at the messages of the Inbox that came after `state`, up to `limits.batch_mails`, and says what the enabled rules decide.
/// `classifier` is `None` when no model is installed: the words decide what they can and the rest does not fire.
///
/// # Errors
///
/// The index cannot be read, or `cancel` said stop (what was looked at so far is in the plan returned by [`plan_partial`]).
pub fn plan(
    store: &MailStore,
    rules: &[Rule],
    state: &State,
    classifier: Option<&mut dyn Classifier>,
    cache: &mut VerdictCache,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
) -> Result<Plan, SyncError> {
    plan_partial(store, rules, state, classifier, cache, limits, cancel).0
}

/// [`plan`] that also gives back what it had when it stopped: a cancel or a model that failed leaves the messages before it decided.
pub fn plan_partial(
    store: &MailStore,
    rules: &[Rule],
    state: &State,
    mut classifier: Option<&mut dyn Classifier>,
    cache: &mut VerdictCache,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
) -> (Result<Plan, SyncError>, Plan) {
    let uidvalidity = inbox_state(store).map_or(0, |inbox| inbox.uidvalidity);
    let mut out = Plan { uidvalidity, last: state.seen, ..Plan::default() };
    if state.uidvalidity != 0 && uidvalidity != 0 && state.uidvalidity != uidvalidity {
        // The server renumbered the folder: the UIDs of before mean other messages. Start from what is there now.
        out.last = inbox_state(store).map_or(0, |inbox| inbox.last_uid);
        return (Ok(out.clone()), out);
    }
    let index = match sync::read_index(store, FOLDER) {
        Ok(index) => index,
        Err(e) => return (Err(e), out),
    };
    let (take, note) = azul_localai::limits::cap("ai-limit-batch", index.range(state.seen.saturating_add(1)..).count(), limits.batch_mails);
    out.notes.extend(note);
    for (uid, entry) in index.range(state.seen.saturating_add(1)..).take(take) {
        if cancel() {
            return (Err(SyncError::Stopped), out);
        }
        let Ok(bytes) = store.get(&entry.path) else {
            break;
        };
        let view = mail_view(entry, &bytes);
        let reborrowed: Option<&mut dyn Classifier> = classifier.as_mut().map(|c| &mut **c as &mut dyn Classifier);
        match sorter::judge(rules, &view, reborrowed, cache, limits, cancel) {
            Ok(judged) => {
                out.asked += judged.asked;
                out.notes.extend(judged.notes);
                let hits: Vec<Hit> = judged
                    .verdicts
                    .into_iter()
                    .filter(|v| v.hit)
                    .filter_map(|v| {
                        let rule = rules.iter().find(|r| r.id == v.rule_id)?;
                        Some(Hit { rule_id: v.rule_id, action: rule.action.clone(), stage: v.stage, why: v.why })
                    })
                    .collect();
                if !hits.is_empty() {
                    out.hits.insert(*uid, hits);
                }
            }
            Err(azul_localai::ask::AiError::Cancelled) => return (Err(SyncError::Stopped), out),
            Err(e) => return (Err(SyncError::Protocol(format!("the model: {}", e.key()))), out),
        }
        out.last = *uid;
        out.looked_at += 1;
    }
    (Ok(out.clone()), out)
}

/// What a pass changed in the files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub looked_at: u64,
    pub labelled: u64,
    pub categorised: u64,
    /// Hits left as suggestions ([`Plan::suggestions`]).
    pub suggested: u64,
}

/// A provider the person allowed (File > Options > On-device AI > Other providers) did the sorting, or could not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiRemote {
    /// The provider's name, for the badge "Sent to <provider>".
    pub provider: String,
    /// How many requests left the device. The badge shows when there was one.
    pub sent: u64,
    /// Why the provider could not be used, or stopped: no key, a refused key, no network. The next Send / Receive tries again.
    pub problem: Option<azul_localai::remote::RemoteError>,
}

/// One change, with what was there before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub uid: u32,
    pub rule_id: String,
    /// `label` or `category`.
    pub kind: String,
    /// The tag or the category word that was written.
    pub name: String,
    /// The category word that was there before (empty: none); not used for a label.
    pub before: String,
}

fn storage(e: std::io::Error) -> SyncError {
    SyncError::Storage(e.to_string())
}

fn unusable(why: kept::Unusable) -> SyncError {
    SyncError::Storage(why.to_string())
}

/// Carries out the labels and the categories of the plan in the message files and the index, records them, and writes the state.
///
/// # Errors
///
/// A file, the index or the state cannot be written, or the list of suspects is there and cannot be used: then nothing is changed.
pub fn apply(store: &MailStore, plan: &Plan, rules_hash: &str) -> Result<Outcome, SyncError> {
    let mut outcome = Outcome { looked_at: plan.looked_at, suggested: plan.suggestions().len() as u64, ..Outcome::default() };
    let marks_suspects = plan.hits.values().flatten().any(|hit| matches!(hit.action, AiAction::Suspect));
    let mut suspects = if marks_suspects { suspects(store).or_empty().map_err(unusable)? } else { Suspects::default() };
    let mut listed = Listed::WasThere;
    let mut index = sync::read_index(store, FOLDER)?;
    let mut done: Vec<Applied> = Vec::new();
    for (uid, hits) in &plan.hits {
        let Some(entry) = index.get_mut(uid) else { continue };
        let Ok(mut bytes) = store.get(&entry.path) else { continue };
        let mut changed = false;
        for hit in hits {
            match &hit.action {
                AiAction::Label { name } => {
                    let mut tags = categories::tags_in(&bytes);
                    if tags.iter().any(|t| t.eq_ignore_ascii_case(name)) {
                        continue;
                    }
                    tags.push(name.clone());
                    let tagged = categories::with_tags(&bytes, &tags);
                    if categories::tags_in(&tagged).iter().any(|t| t.eq_ignore_ascii_case(name)) {
                        bytes = tagged;
                        changed = true;
                        outcome.labelled += 1;
                        done.push(Applied { uid: *uid, rule_id: hit.rule_id.clone(), kind: "label".to_string(), name: name.clone(), before: String::new() });
                    }
                }
                AiAction::Category { name } => {
                    let Some(category) = Category::of_word(name) else { continue };
                    let before = categories::category_in(&bytes);
                    if !matches!(before, None | Some(Category::Primary)) || before == Some(category) {
                        continue;
                    }
                    bytes = categories::with_category(&bytes, category);
                    let change = categories::keyword_change(before, category);
                    entry.flags.retain(|f| !change.remove.iter().any(|r| r.eq_ignore_ascii_case(f)));
                    if let Some(add) = &change.add {
                        if !entry.flags.iter().any(|f| f.eq_ignore_ascii_case(add)) {
                            entry.flags.push(add.clone());
                        }
                    }
                    changed = true;
                    outcome.categorised += 1;
                    done.push(Applied {
                        uid: *uid,
                        rule_id: hit.rule_id.clone(),
                        kind: "category".to_string(),
                        name: category.word().to_string(),
                        before: before.map(|c| c.word().to_string()).unwrap_or_default(),
                    });
                }
                AiAction::Suspect => {
                    match suspects.add(crate::vouch::identity(&bytes), MOST_SUSPECTS) {
                        Listed::Added => listed = Listed::Added,
                        Listed::WasThere => {}
                    }
                }
                AiAction::Folder { .. } | AiAction::Archive | AiAction::MarkRead => {}
            }
        }
        if changed {
            store.put(&entry.path, &bytes).map_err(storage)?;
            entry.size = bytes.len() as u64;
        }
    }
    if !done.is_empty() {
        let lines: Vec<IndexEntry> = index.into_values().collect();
        store.put(&store::index_key(FOLDER), store::index_to_jsonl(&lines).as_bytes()).map_err(storage)?;
        record(store, &done)?;
    }
    if listed == Listed::Added {
        kept::write(store, &suspects).map_err(|e| SyncError::Storage(e.to_string()))?;
    }
    State { uidvalidity: plan.uidvalidity, seen: plan.last, rules_hash: rules_hash.to_string(), ..State::default() }.write(store)?;
    Ok(outcome)
}

/// The mails the model took for a fraud.
pub fn suspects(store: &MailStore) -> Kept<Suspects> {
    kept::read(store)
}

/// Appends to [`APPLIED_FILE`], keeping the last [`MOST_APPLIED`] lines.
fn record(store: &MailStore, done: &[Applied]) -> Result<(), SyncError> {
    let mut lines: Vec<String> = store.get(APPLIED_FILE).ok().map(|b| String::from_utf8_lossy(&b).lines().map(str::to_string).collect()).unwrap_or_default();
    lines.extend(done.iter().filter_map(|a| serde_json::to_string(a).ok()));
    let cut = lines.len().saturating_sub(MOST_APPLIED);
    let text: String = lines[cut..].iter().map(|l| format!("{l}\n")).collect();
    store.put(APPLIED_FILE, text.as_bytes()).map_err(storage)
}

/// What was changed and not yet undone, newest last.
#[must_use]
pub fn applied(store: &MailStore) -> Vec<Applied> {
    let Ok(bytes) = store.get(APPLIED_FILE) else { return Vec::new() };
    String::from_utf8_lossy(&bytes).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Puts one change back: the tag goes, the category returns to what it was. The change is taken out of [`APPLIED_FILE`].
///
/// # Errors
///
/// The file or the index cannot be written.
pub fn undo(store: &MailStore, change: &Applied) -> Result<(), SyncError> {
    let mut index = sync::read_index(store, FOLDER)?;
    if let Some(entry) = index.get_mut(&change.uid) {
        if let Ok(mut bytes) = store.get(&entry.path) {
            if change.kind == "label" {
                let tags: Vec<String> = categories::tags_in(&bytes).into_iter().filter(|t| !t.eq_ignore_ascii_case(&change.name)).collect();
                bytes = categories::with_tags(&bytes, &tags);
            } else {
                let now = categories::category_in(&bytes);
                let back = Category::of_word(&change.before);
                bytes = match back {
                    Some(category) => categories::with_category(&bytes, category),
                    None => categories::without_category(&bytes),
                };
                if let Some(now) = now {
                    let keyword = categories::keyword_change(Some(now), back.unwrap_or(Category::Primary));
                    entry.flags.retain(|f| !keyword.remove.iter().any(|r| r.eq_ignore_ascii_case(f)));
                    if let Some(add) = &keyword.add {
                        if !entry.flags.iter().any(|f| f.eq_ignore_ascii_case(add)) {
                            entry.flags.push(add.clone());
                        }
                    }
                }
            }
            store.put(&entry.path, &bytes).map_err(storage)?;
            entry.size = bytes.len() as u64;
            let lines: Vec<IndexEntry> = index.into_values().collect();
            store.put(&store::index_key(FOLDER), store::index_to_jsonl(&lines).as_bytes()).map_err(storage)?;
        }
    }
    let rest: Vec<Applied> = applied(store).into_iter().filter(|a| a != change).collect();
    let text: String = rest.iter().filter_map(|a| serde_json::to_string(a).ok()).map(|l| format!("{l}\n")).collect();
    store.put(APPLIED_FILE, text.as_bytes()).map_err(storage)
}

/// The cache of chances of the account, from its file (no file or a torn one is an empty or a shorter cache).
#[must_use]
pub fn read_cache(store: &MailStore, limits: &Limits) -> VerdictCache {
    let text = store.get(VERDICTS_FILE).ok().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    VerdictCache::from_lines(&text, limits.cache_entries)
}

/// Writes the cache of chances.
///
/// # Errors
///
/// The file cannot be written.
pub fn write_cache(store: &MailStore, cache: &VerdictCache) -> Result<(), SyncError> {
    store.put(VERDICTS_FILE, cache.to_lines().as_bytes()).map_err(storage)
}

/// The whole pass after a Send / Receive: the rules of the account, the words, the model when one is given, the files. A model that
/// fails or a cancel keeps what was decided before it. Without enabled rules nothing is looked at, and what arrives meanwhile is
/// left alone, as in [`crate::rules_run::after_sync`].
///
/// # Errors
///
/// A file or the index cannot be read or written. The rules file is the caller's: this takes the rules it has read.
pub fn after_sync(
    store: &MailStore,
    rules: &[Rule],
    classifier: Option<&mut dyn Classifier>,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
) -> Result<Outcome, SyncError> {
    let state = match State::read(store) {
        Some(state) => state,
        None => watch_from_now(store)?,
    };
    if !rules.iter().any(|r| r.enabled) {
        let now = inbox_state(store).map_or((state.uidvalidity, state.seen), |inbox| (inbox.uidvalidity, inbox.last_uid));
        if now != (state.uidvalidity, state.seen) {
            State { uidvalidity: now.0, seen: now.1, rules_hash: String::new(), ..State::default() }.write(store)?;
        }
        return Ok(Outcome::default());
    }
    // before the model is asked: what it says about a fraud could not be kept
    if rules.iter().any(|r| r.enabled && matches!(r.action, AiAction::Suspect)) {
        suspects(store).or_empty().map_err(unusable)?;
    }
    let mut cache = read_cache(store, limits);
    let (result, partial) = plan_partial(store, rules, &state, classifier, &mut cache, limits, cancel);
    write_cache(store, &cache)?;
    let hash = sorter::rules_hash(rules);
    match result {
        Ok(plan) => apply(store, &plan, &hash),
        // What was decided before the stop is kept, and the pass resumes at the message after it.
        Err(e) => {
            if partial.looked_at > 0 {
                apply(store, &partial, &hash)?;
            }
            Err(e)
        }
    }
}

#[cfg(test)]
#[path = "ai_run_test.rs"]
mod ai_run_test;
