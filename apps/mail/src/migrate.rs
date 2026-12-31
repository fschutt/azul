//! Moving a mailbox to a new account: the mail of an old account's server is copied into the new account's, folder
//! by folder, like `imapsync` does it - and, unlike a person's drag and drop, it can be stopped and started again.
//!
//! Two sources speak: [`MailSource`] of the old account reads (IMAP or JMAP), [`MailSource`] of the new one files
//! (`append`). A message is the same message when its Message-ID is the same (without one: sender, date, subject
//! and size), and a folder gets it once: what the new folder has already, and what a run before copied, is not
//! copied again. The journal says what was copied, in a file of the new account's folder, and is written after every
//! batch, so a run that stops anywhere is picked up by the next one.
//!
//! The folders are matched by their task (Inbox, Sent, Drafts, Trash, Junk, Archive) first and by their names
//! otherwise; a folder the new account lacks is made. Flags and dates go along (`\Seen`, `\Flagged`, the date of
//! arrival). The old account keeps its mail: nothing is deleted there.

use std::collections::{BTreeMap, BTreeSet};

use azmail_core::mail_drive::SettingsPut;
use serde::{Deserialize, Serialize};

use crate::{
    folders::{self, LocalMailbox, Role},
    message,
    store::MailStore,
    sync::{MailSource, SyncError},
};

/// How a person moves to a new account. The default is [`Method::Pull`]; the others are behind the settings
/// (`migration_method`) and are marked beta where they are not finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    /// While the person is signed in to the old account, AzMail reads its mail and files it in the new account: no
    /// registration, nothing to set up at the old provider ([`copy_all`]).
    #[default]
    Pull,
    /// The same copy as one run over both servers' IMAP, without waiting for the person to be signed in at both ends.
    ImapCopy,
    /// A forwarding rule at Gmail, made through the Gmail API (needs a registered app).
    GmailForwarding,
    /// A forwarding rule at Outlook.com or Microsoft 365, made through Microsoft Graph (needs a registered app).
    GraphForwarding,
    /// The person sets forwarding at the old provider by hand: a link to the page, and the confirmation mail read.
    ManualForwarding,
}

impl Method {
    /// Every method, in the order the settings list them.
    pub const ALL: [Method; 5] = [
        Method::Pull,
        Method::ImapCopy,
        Method::GmailForwarding,
        Method::GraphForwarding,
        Method::ManualForwarding,
    ];

    /// The word of the setting.
    pub fn word(self) -> &'static str {
        match self {
            Method::Pull => "pull",
            Method::ImapCopy => "imap-copy",
            Method::GmailForwarding => "gmail-forwarding",
            Method::GraphForwarding => "graph-forwarding",
            Method::ManualForwarding => "manual-forwarding",
        }
    }

    /// The method a setting names; `None` for any other word (the default applies then).
    pub fn of_word(word: &str) -> Option<Method> {
        Method::ALL.into_iter().find(|m| m.word() == word.trim())
    }

    /// Whether the settings page says "beta" next to it: what is not finished. Pull and the IMAP copy are the engine
    /// of [`copy_all`]; the forwarding methods are built to the providers' documented shapes and not tried against a
    /// real account.
    pub fn beta(self) -> bool {
        true
    }

    /// The provider whose registered app the method needs, when it needs one.
    pub fn needs_app(self) -> Option<Provider> {
        match self {
            Method::GmailForwarding => Some(Provider::Google),
            Method::GraphForwarding => Some(Provider::Microsoft),
            _ => None,
        }
    }
}

/// A provider that has an OAuth app of ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Google,
    Microsoft,
}

impl Provider {
    /// The provider's word, as the settings file names it (`provider`).
    pub fn word(self) -> &'static str {
        match self {
            Provider::Google => "google",
            Provider::Microsoft => "microsoft",
        }
    }

    /// The provider's name for people, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Provider::Google => "Google",
            Provider::Microsoft => "Microsoft",
        }
    }

    /// The settings file of the provider's app, in [`SETTINGS_DIR`].
    pub fn file(self) -> String {
        format!("{SETTINGS_DIR}/{}.json", self.word())
    }

    /// The name under which the log of a team has it.
    #[must_use]
    pub fn note(self) -> String {
        format!("mail-app-{}", self.word())
    }
}

/// Where the settings of an account's drive are, below the drive's folder: `<drive>/.azlin/mail/settings/`.
/// AzWorkspace, the program that manages the drives, puts an OAuth app's ID into the drive folders it manages;
/// AzMail reads it from there and writes there only when the person pastes an ID and chooses to keep it for the
/// drive ([`app_file`]). An account on Azlin servers has the same bytes in the signed log of its team
/// ([`Provider::note`]).
pub const SETTINGS_DIR: &str = ".azlin/mail/settings";

/// An OAuth app of ours at a provider (Microsoft Entra, Google), as its settings file says.
///
/// The file is `<drive>/.azlin/mail/settings/<provider>.json` (`google.json`, `microsoft.json`): a small JSON object
///
/// ```json
/// { "provider": "microsoft",
///   "client_id": "00000000-0000-0000-0000-000000000000",
///   "tenant": "common",
///   "redirect": "http://localhost" }
/// ```
///
/// `provider` says whose app it is and must be the file's own provider; `client_id` is the client or application ID
/// (`application_id` is read as the same word); `tenant` (Microsoft's directory, `common` when it is left out) and
/// `redirect` (where the sign-in returns to) are optional; any other field is somebody else's and is ignored. The ID
/// is no secret (an app ID is public), and the file never holds one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub provider: String,
    #[serde(alias = "application_id")]
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect: Option<String>,
}

impl AppSettings {
    /// Reads a settings file and checks it is the provider's own and holds something that can be an ID.
    ///
    /// # Errors
    ///
    /// A sentence that says what is wrong with the file.
    pub fn parse(text: &str, provider: Provider) -> Result<AppSettings, String> {
        let app: AppSettings = serde_json::from_str(text).map_err(|e| format!("{} cannot be read ({e})", provider.file()))?;
        if !app.provider.trim().eq_ignore_ascii_case(provider.word()) {
            return Err(format!("{} is the settings of {:?}, not of {}", provider.file(), app.provider, provider.word()));
        }
        let id = app.client_id.trim();
        if id.is_empty() || id.len() > 200 || !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~@:".contains(c)) {
            return Err(format!("{}: the client ID is empty or has characters an ID has not", provider.file()));
        }
        if let Some(tenant) = &app.tenant {
            if tenant.is_empty() || !tenant.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c)) {
                return Err(format!("{}: the tenant is not a tenant name or ID", provider.file()));
            }
        }
        if let Some(redirect) = &app.redirect {
            if !(redirect.starts_with("https://") || redirect.starts_with("http://localhost") || redirect.starts_with("http://127.0.0.1"))
                || redirect.contains(char::is_whitespace)
            {
                return Err(format!("{}: the redirect address is no https address (or one on this computer)", provider.file()));
            }
        }
        Ok(AppSettings {
            client_id: id.to_string(),
            provider: provider.word().to_string(),
            ..app
        })
    }
}

/// The most bytes of a settings file that are read.
const MAX_APP_FILE: u64 = 64 * 1024;

/// The app settings of `provider` in the account's drive folder `drive` (a folder on this computer: the drive layer
/// keeps `.azlin/` as its own bookkeeping, so the file is read as a file): `Ok(None)` when the drive has none.
///
/// # Errors
///
/// A file that is there and cannot be read or understood (the settings say so and let the person paste an ID).
pub fn read_app(drive: &std::path::Path, provider: Provider) -> Result<Option<AppSettings>, String> {
    let path = drive.join(provider.file());
    let file = provider.file();
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{file}: {e}")),
        Ok(meta) if !meta.is_file() || meta.len() > MAX_APP_FILE => {
            return Err(format!("{file} is no settings file (a folder, or bigger than {MAX_APP_FILE} bytes)"));
        }
        Ok(_) => {}
    }
    let text = std::fs::read(&path).map_err(|e| format!("{file}: {e}"))?;
    AppSettings::parse(&String::from_utf8_lossy(&text), provider).map(Some)
}

/// The settings file that gives `provider`'s app to everybody of the drive, from an ID the person typed.
///
/// # Errors
///
/// The ID is none.
pub fn app_file(provider: Provider, client_id: &str) -> Result<Vec<u8>, String> {
    let app = AppSettings::parse(
        &serde_json::json!({ "provider": provider.word(), "client_id": client_id }).to_string(),
        provider,
    )?;
    let mut text = serde_json::to_string_pretty(&app).map_err(|e| e.to_string())?;
    text.push('\n');
    Ok(text.into_bytes())
}

/// An app ID a person gives to everybody of a drive. It waits here until a Send / Receive has put it there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForTeam {
    /// The Azlin account whose drive gets it.
    pub account: String,
    pub provider: Provider,
    pub id: String,
    /// The ID the drive has already, when it is another one: it goes only when the person says so.
    pub there: Option<String>,
    pub replace: bool,
}

impl ForTeam {
    /// Whether the next Send / Receive writes it.
    #[must_use]
    pub fn goes(&self) -> bool {
        self.there.is_none() || self.replace
    }
}

/// What became of a [`ForTeam`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shared {
    /// It is in the drive.
    There,
    /// The drive has this other one, which stays.
    Other(String),
    /// Why it could not be written.
    Failed(String),
}

/// Gives the ID to everybody. `put` writes the bytes to the place where the others read them, unless the function that it gets says of the other
/// bytes there that they stay.
pub fn share(app: &ForTeam, put: impl FnOnce(&[u8], &dyn Fn(&[u8]) -> bool) -> Result<SettingsPut, String>) -> Shared {
    let there = std::cell::RefCell::new(None);
    // The same ID stays too: the file can say more than the ID.
    let keep = |file: &[u8]| {
        there.replace(app_id_in(file, app.provider));
        !app.replace && there.borrow().is_some()
    };
    let put = app_file(app.provider, &app.id).and_then(|bytes| put(&bytes, &keep));
    match (put, there.take()) {
        (Err(why), _) => Shared::Failed(why),
        (Ok(SettingsPut::Kept), Some(id)) if id != app.id => Shared::Other(id),
        (Ok(SettingsPut::Kept | SettingsPut::Same | SettingsPut::Written), _) => Shared::There,
    }
}

/// Copies the app IDs of the team into the account's folder here ([`mirror_app`]). `read` brings the file of one provider. The answer says whether
/// all of them were read; of one that was not, the copy stays.
pub fn mirror_apps(folder: &std::path::Path, read: impl Fn(Provider) -> Result<Option<Vec<u8>>, String>) -> bool {
    let mut all = true;
    for provider in [Provider::Google, Provider::Microsoft] {
        let kept = read(provider).and_then(|file| mirror_app(folder, provider, file.as_deref()).map_err(|e| e.to_string()));
        if let Err(why) = kept {
            eprintln!("[azmail] the app ID of {} was not read: {why}", provider.word());
            all = false;
        }
    }
    all
}

/// Asks for `id` to go into the drive of `account`: the second press, after the drive had another one, replaces that.
pub fn give(waiting: &mut Vec<ForTeam>, account: &str, provider: Provider, id: &str) {
    let of = |app: &ForTeam| app.account == account && app.provider == provider;
    match waiting.iter_mut().find(|app| of(app) && app.id == id) {
        Some(app) => app.replace = app.there.is_some(),
        None => {
            waiting.retain(|app| !of(app));
            let app = ForTeam { account: account.to_string(), provider, id: id.to_string(), there: None, replace: false };
            waiting.push(app);
        }
    }
}

/// Takes the answer of a Send / Receive for the ID it was given; one that was typed since still waits.
pub fn answered(waiting: &mut Vec<ForTeam>, asked: &ForTeam, shared: &Shared) {
    let same = |app: &ForTeam| app.account == asked.account && app.provider == asked.provider && app.id == asked.id;
    if let Shared::Other(there) = shared {
        if let Some(app) = waiting.iter_mut().find(|app| same(app)) {
            (app.there, app.replace) = (Some(there.clone()), false);
        }
    } else {
        waiting.retain(|app| !same(app));
    }
}

/// The ID in a settings file of `provider`; `None` for a file that cannot be used.
#[must_use]
pub fn app_id_in(file: &[u8], provider: Provider) -> Option<String> {
    AppSettings::parse(std::str::from_utf8(file).ok()?, provider).ok().map(|app| app.client_id)
}

/// Keeps a copy of what an Azlin account's drive says of `provider`'s app (`file`: the settings file's bytes, `None`:
/// the drive has none) in the account's folder here, where [`app_among`] reads it. The bytes are kept as they came: a
/// file that cannot be used says why when it is read.
///
/// # Errors
///
/// The copy cannot be written or removed.
pub fn mirror_app(folder: &std::path::Path, provider: Provider, file: Option<&[u8]>) -> std::io::Result<()> {
    let path = folder.join(provider.file());
    let Some(bytes) = file else {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    if std::fs::read(&path).is_ok_and(|kept| kept == bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, &path)
}

/// [`app_for`] over the folders of several Azlin accounts: the first drive that has the app, else the pasted ID, else
/// none, with the reason of the last file that could not be used.
pub fn app_among(provider: Provider, folders: &[std::path::PathBuf], pasted: &AppIds) -> (Option<AppSettings>, Option<String>) {
    let mut problem = None;
    for folder in folders {
        let (app, why) = app_for(provider, Some(folder), &AppIds::default());
        if app.is_some() {
            return (app, None);
        }
        problem = why.or(problem);
    }
    let (app, _) = app_for(provider, None, pasted);
    (app, problem)
}

/// The provider whose token endpoint `token_url` is.
pub fn provider_of(token_url: &str) -> Option<Provider> {
    let host = token_url.strip_prefix("https://")?.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    match host.as_str() {
        "oauth2.googleapis.com" | "accounts.google.com" | "www.googleapis.com" => Some(Provider::Google),
        "login.microsoftonline.com" | "login.live.com" => Some(Provider::Microsoft),
        _ => None,
    }
}

/// There is no app ID for `provider`; `why`: a settings file that could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingApp {
    pub provider: Provider,
    pub why: Option<String>,
}

/// `grant` with the app ID it lacks: a sign-in can be renewed only under the ID it was made with, and a pasted one may
/// come without. `Ok(None)`: nothing is missing.
///
/// # Errors
///
/// There is no ID for its provider, with the reason when a settings file could not be used.
pub fn with_app_id(
    grant: &crate::oauth::Grant,
    folders: &[std::path::PathBuf],
    pasted: &AppIds,
) -> Result<Option<crate::oauth::Grant>, MissingApp> {
    if !grant.client_id.is_empty() || grant.refresh_token.is_empty() {
        return Ok(None);
    }
    let Some(provider) = provider_of(&grant.token_url) else {
        return Ok(None);
    };
    match app_among(provider, folders, pasted) {
        (Some(app), _) => Ok(Some(crate::oauth::Grant {
            client_id: app.client_id,
            ..grant.clone()
        })),
        (None, why) => Err(MissingApp { provider, why }),
    }
}

/// The app IDs the person pasted into the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppIds {
    pub google: Option<String>,
    pub microsoft: Option<String>,
}

impl AppIds {
    /// The ID typed for `provider`, to write it.
    pub fn slot(&mut self, provider: Provider) -> &mut Option<String> {
        match provider {
            Provider::Google => &mut self.google,
            Provider::Microsoft => &mut self.microsoft,
        }
    }
}

/// The OAuth app for `provider`: the drive's settings file first (what AzWorkspace put there), else the ID the person
/// pasted, else none - and the method that needs it says what is missing. A settings file that cannot be used is
/// passed over (the pasted ID is tried), its reason is returned with the answer.
pub fn app_for(provider: Provider, drive: Option<&std::path::Path>, pasted: &AppIds) -> (Option<AppSettings>, Option<String>) {
    let mut problem = None;
    if let Some(drive) = drive {
        match read_app(drive, provider) {
            Ok(Some(app)) => return (Some(app), None),
            Ok(None) => {}
            Err(why) => problem = Some(why),
        }
    }
    let typed = match provider {
        Provider::Google => pasted.google.as_deref(),
        Provider::Microsoft => pasted.microsoft.as_deref(),
    }
    .map(str::trim)
    .filter(|id| !id.is_empty());
    let app = typed.and_then(|id| {
        AppSettings::parse(&serde_json::json!({ "provider": provider.word(), "client_id": id }).to_string(), provider).ok()
    });
    (app, problem)
}

/// The journal's file in the new account's mail folder.
pub const JOURNAL_FILE: &str = "migration.json";
const JOURNAL_FORMAT: &str = "azmail.migration";
/// How many messages are read and filed together.
const BATCH: usize = 25;
/// Bytes of a batch's bodies at most (a message bigger than this goes alone).
const BATCH_BYTES: u64 = 16 << 20;

/// What was copied: by the key of the message, for each folder of the new account.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Journal {
    #[serde(default)]
    format: String,
    #[serde(default)]
    pub done: BTreeMap<String, BTreeSet<String>>,
}

impl Journal {
    /// The journal in `store`; an empty one when there is none. A file that cannot be read is an error: the copy would
    /// be made again from the start, and a second copy of every message is not what a migration is.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn read(store: &MailStore) -> Result<Journal, SyncError> {
        match store.get(JOURNAL_FILE) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                SyncError::Storage(format!("{JOURNAL_FILE} cannot be read ({e}); it is left as it is"))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Journal::default()),
            Err(e) => Err(SyncError::Storage(e.to_string())),
        }
    }

    fn write(&mut self, store: &MailStore) -> Result<(), SyncError> {
        self.format = JOURNAL_FORMAT.to_string();
        let bytes = serde_json::to_vec(self).map_err(|e| SyncError::Storage(e.to_string()))?;
        store.put(JOURNAL_FILE, &bytes).map_err(|e| SyncError::Storage(e.to_string()))
    }
}

/// What a run did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub copied: u64,
    /// Messages that were there already (copied before, or the new folder has them).
    pub skipped: u64,
    /// Folders made in the new account.
    pub folders_made: Vec<String>,
    /// Messages that could not be read or filed, with why.
    pub failed: Vec<String>,
}

/// The key of a message: its Message-ID, else what tells it from another.
pub fn message_key(bytes: &[u8]) -> String {
    match message::parse_view(bytes) {
        Some(view) if !view.message_id.is_empty() => format!("id:{}", view.message_id),
        Some(view) => format!("{}|{}|{}|{}", view.from, view.date, view.subject, bytes.len()),
        None => format!("size:{}", bytes.len()),
    }
}

/// The folder of the new account that `old` goes to: the one with the same task, else the one with the same name,
/// else none (it is made).
fn target_of<'a>(old: &LocalMailbox, new: &'a [LocalMailbox]) -> Option<&'a LocalMailbox> {
    if old.role != Role::Other {
        if let Some(same) = new.iter().find(|m| m.role == old.role) {
            return Some(same);
        }
    }
    new.iter().find(|m| m.display.eq_ignore_ascii_case(&old.display))
}

/// The new account's folder name for a folder it lacks: the old one's display name, `/` the level separator.
fn name_for_new(old: &LocalMailbox, delimiter: &str) -> String {
    crate::mutf7::encode(&old.display.replace('/', delimiter))
}

/// The messages the new account's local copy has already, by folder key: the keys ([`message_key`]) of each folder's
/// messages. A message with a Message-ID is known by it; one without is read from its file (there are few), and a file
/// that cannot be read leaves the message out (the journal catches it when a run copied it before).
pub fn existing_ids(store: &MailStore) -> BTreeMap<String, BTreeSet<String>> {
    let mut existing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for folder in store.folders() {
        let Ok(text) = store.get(&crate::store::index_key(&folder)) else {
            continue;
        };
        let keys: BTreeSet<String> = crate::store::index_from_jsonl(&String::from_utf8_lossy(&text))
            .into_iter()
            .filter_map(|entry| {
                if entry.message_id.is_empty() {
                    store.get(&entry.path).ok().map(|bytes| message_key(&bytes))
                } else {
                    Some(format!("id:{}", entry.message_id))
                }
            })
            .collect();
        if !keys.is_empty() {
            existing.insert(folder, keys);
        }
    }
    existing
}

/// Copies every folder of `old` into `new`. `existing` is the Message-IDs the new account's folders have by folder key
/// (from its local copy after a sync), so a message that is there is not copied. `progress` is told the folder and how
/// many messages are done; when it answers `false` the run stops cleanly with what it has.
///
/// # Errors
///
/// A server refused a command that the run cannot do without (the list of folders, the journal's file); a message that
/// cannot be copied is in [`Report::failed`] and does not stop the run.
pub fn copy_all(
    old: &mut dyn MailSource,
    new: &mut dyn MailSource,
    journal_store: &MailStore,
    existing: &BTreeMap<String, BTreeSet<String>>,
    progress: &mut dyn FnMut(&str, u64) -> bool,
) -> Result<Report, SyncError> {
    let mut journal = Journal::read(journal_store)?;
    let mut report = Report::default();
    let old_boxes = folders::local_mailboxes(&old.list()?);
    let mut new_listed = new.list()?;
    let delimiter = new_listed
        .iter()
        .find_map(|m| m.delimiter.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| String::from("/"));
    for from in &old_boxes {
        let new_boxes = folders::local_mailboxes(&new_listed);
        let (to_name, to_key) = match target_of(from, &new_boxes) {
            Some(to) => (to.server_name.clone(), to.key.clone()),
            None => {
                let name = name_for_new(from, &delimiter);
                new.create_folder(&name)?;
                new_listed = new.list()?;
                report.folders_made.push(from.display.clone());
                let made = folders::local_mailboxes(&new_listed)
                    .into_iter()
                    .find(|m| m.server_name == name)
                    .ok_or_else(|| SyncError::Protocol(format!("the new account lists no folder {:?}", from.display)))?;
                (made.server_name, made.key)
            }
        };
        let selected = old.select(&from.server_name)?;
        if selected.exists == 0 {
            continue;
        }
        let uids = old.search_from(1)?;
        let known: BTreeSet<String> = existing.get(&to_key).cloned().unwrap_or_default();
        let mut done_here: BTreeSet<String> = journal.done.get(&to_key).cloned().unwrap_or_default();
        let mut processed = 0u64;
        for chunk in uids.chunks(BATCH) {
            let metas = old.fetch_meta(chunk)?;
            let mut batch: Vec<_> = metas.into_iter().collect();
            batch.sort_by_key(|m| m.uid);
            let mut at = 0;
            while at < batch.len() {
                // A group of messages whose bodies together stay under the batch's bytes (one that is bigger goes alone).
                let mut bytes = 0u64;
                let mut end = at;
                while end < batch.len() && (end == at || bytes + batch[end].size.unwrap_or(0) <= BATCH_BYTES) {
                    bytes += batch[end].size.unwrap_or(0);
                    end += 1;
                }
                let group = &batch[at..end];
                let wanted: Vec<u32> = group.iter().map(|m| m.uid).collect();
                let bodies: BTreeMap<u32, Vec<u8>> = old.fetch_bodies(&wanted)?.into_iter().collect();
                for meta in group {
                    let Some(body) = bodies.get(&meta.uid) else {
                        report.failed.push(format!("{}: message {} could not be read", from.display, meta.uid));
                        continue;
                    };
                    let key = message_key(body);
                    if known.contains(&key) || done_here.contains(&key) {
                        report.skipped += 1;
                        continue;
                    }
                    let flags: Vec<&str> = meta
                        .flags
                        .iter()
                        .map(String::as_str)
                        .filter(|f| !f.eq_ignore_ascii_case("\\Recent") && !f.eq_ignore_ascii_case("\\Deleted"))
                        .collect();
                    match new.append(&to_name, body, &flags, meta.internal_date) {
                        Ok(()) => {
                            done_here.insert(key);
                            report.copied += 1;
                        }
                        Err(SyncError::Protocol(why)) => {
                            report.failed.push(format!("{}: message {}: {why}", from.display, meta.uid));
                        }
                        Err(other) => return Err(other),
                    }
                }
                processed += group.len() as u64;
                at = end;
                // The journal says what is copied before anything else is, and a stop is a clean end.
                journal.done.insert(to_key.clone(), done_here.clone());
                journal.write(journal_store)?;
                let continuing = progress(&from.display, processed);
                if !continuing {
                    return Ok(report);
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
#[path = "migrate_test.rs"]
mod migrate_test;
