//! The keys that an earlier version kept for the whole computer get their account.
//!
//! Anna and Ben use one computer, each with an account of their own. An earlier version kept Anna's SSH key as `azlin-workspace-ssh-vps1-…`, and
//! whoever signed in could use it. Now each account has its own entries (`account/<id>/azlin-workspace-ssh-vps1-…`, see
//! [`crate::ws_keystore::OfAccount`]), and the entries without an account have to go to somebody.
//!
//! Every sign-in looks for them, on the worker that asked the system's question ([`after_sign_in`]). When this computer never knew another
//! account, they are this one's, and they move at once. When it knew one, the sheet of this file names the keys and asks whose they are: they do not
//! go to whoever signs in first. A key that stays has a line at the foot of the window that opens the sheet again.
//!
//! An SSH key can be the only way into a server, so [`give`] works in this order: write the key under its account, read it back from the system,
//! compare the two, and only then remove the old entry. Whatever fails before that leaves the old entry as it is, and the window says which key stays
//! and why.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use azul::prelude::*;
use azul_appkit::{commands::Choice, l10n::t, pieces};
use azul_storage::{
    keyring::{KeyringError, KeyringGate, KeyringStore},
    keyring_places::{account_key, entry_of, older_entry_of, AccountKey},
};
use azworkspace_core::{
    account_remove,
    accounts_here::{AccountsHere, OldKeys},
    admin_model::{self, Workspace},
    checks::Level,
    limits::Limits,
    recovery,
    secret_stores::Zeroizing,
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_commands::choice,
    ws_jobs::{Next, WsJob},
    ws_key_records::Records,
    ws_lines::{Line, Place},
    ws_login::Job as LoginJob,
    ws_login_log as log,
    ws_look::{button, controls, dot, plain, primary, say},
    ws_recovery::SHARED,
    ws_recovery_keys::Sources,
};

/// The keyring of the system as it is: no account is put in front of a name.
#[derive(Clone)]
pub(crate) struct Unnamed {
    pub(crate) asking: Arc<dyn KeyringStore>,
    /// The same, asking the person nothing.
    pub(crate) quiet: Arc<dyn KeyringStore>,
    /// The gate of both, which remembers what was read.
    pub(crate) gate: KeyringGate,
    /// The lists of this computer that name keys beside the workspace.
    pub(crate) records: Records,
}

/// An entry that no program writes. A keyring that is locked says "I have to ask" about each name, also about this one.
const NEVER_THERE: &str = "azworkspace.recovery.newest-nobody";

/// Why a key is still kept without an account.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stays {
    /// The system asks the person before it hands the key out, and nobody had told them that a question comes.
    HasToAsk,
    NotRead(KeyringError),
    NotWritten(KeyringError),
    /// The entry of the account was written, and something else came back.
    ReadsOtherwise,
    /// The account has the key, and the old entry could not be removed.
    NotRemoved(KeyringError),
    /// The same, and the keyring said that it was removed.
    StillThere,
    /// The account has two other keys of this name already.
    NoPlace,
}

impl Stays {
    /// The key of the sentence that the person reads.
    pub(crate) const fn words(&self) -> &'static str {
        match self {
            Stays::HasToAsk => "azworkspace-old-keys-asks",
            Stays::NotRead(_) => "azworkspace-old-keys-not-read",
            Stays::NotWritten(_) | Stays::ReadsOtherwise => "azworkspace-old-keys-not-written",
            Stays::NotRemoved(_) | Stays::StillThere => "azworkspace-old-keys-not-removed",
            Stays::NoPlace => "azworkspace-old-keys-no-place",
        }
    }
}

/// Where a key went.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Went {
    /// The account uses it from now on.
    Moved,
    /// An account has a newer one of the same name and goes on with that. The old one lies beside it.
    Beside,
    /// Another window gave it away a moment ago, and an account that was to get it does not have it.
    Elsewhere,
}

/// The accounts that a key goes to: at least one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct To {
    first: String,
    others: Vec<String>,
}

impl To {
    fn one(id: &str) -> To {
        To { first: id.to_string(), others: Vec::new() }
    }

    /// `None`: nobody is named.
    fn all(ids: &[String]) -> Option<To> {
        let (first, others) = ids.split_first()?;
        Some(To { first: first.clone(), others: others.to_vec() })
    }

    fn ids(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.first).chain(&self.others)
    }
}

/// Gives the key `name`, which has no account, to the accounts `to`. The old entry goes last, after the system gave back each new one: whenever this is
/// cut off, the key is still there, and doing it again goes on. `ring` is one of the two keyrings of `unnamed`. Blocking.
fn give(ring: &dyn KeyringStore, unnamed: &Unnamed, name: &str, to: &To) -> Result<Went, Stays> {
    let read = |entry: &str| {
        // what the system says now, not what this program remembers
        unnamed.gate.forget(entry);
        ring.get(entry).map(|held| held.map(Zeroizing::new)).map_err(|error| match error {
            KeyringError::NotAsked | KeyringError::Deferred => Stays::HasToAsk,
            error @ (KeyringError::Denied | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut | KeyringError::Unavailable | KeyringError::Failed(_)) => Stays::NotRead(error),
        })
    };
    // another window may be giving it away this moment
    let _held = ring.hold(name).map_err(Stays::NotRead)?;
    let Some(old) = read(name)? else {
        for id in to.ids() {
            if read(&entry_of(id, name))?.is_none() {
                return Ok(Went::Elsewhere);
            }
        }
        return Ok(Went::Moved);
    };
    let is_old = |held: &Zeroizing<String>| held.as_str() == old.as_str();
    let mut went = Went::Moved;
    for id in to.ids() {
        let (own, older) = (entry_of(id, name), older_entry_of(id, name));
        let free = match read(&own)? {
            None => own,
            Some(there) if is_old(&there) => continue,
            Some(_) => {
                went = Went::Beside;
                match read(&older)? {
                    None => older,
                    Some(there) if is_old(&there) => continue,
                    Some(_) => return Err(Stays::NoPlace),
                }
            }
        };
        ring.set(&free, &old).map_err(Stays::NotWritten)?;
        if !read(&free)?.is_some_and(|back| is_old(&back)) {
            return Err(Stays::ReadsOtherwise);
        }
    }
    ring.delete(name).map_err(Stays::NotRemoved)?;
    match read(name)? {
        None => Ok(went),
        Some(_) => Err(Stays::StillThere),
    }
}

// ---- the sign-in ----

/// Whom the person gives a key to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Whom {
    /// The key stays as it is, and the window asks again.
    NotNow,
    /// The account with this id.
    Account(String),
    /// Each account of this computer gets the key, as each could use it until now.
    All,
}

/// Which file names a key. It helps the person to say whose the key is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NamedBy {
    /// Each workspace has this name: the access to Hetzner, the key that signs. No file says which account saved it.
    EveryWorkspace,
    /// A file of the account that signed in: it uses the key.
    Workspace,
    /// Only a list that all accounts of this computer have ([`Records`]), and no file of this account: the key may be the one of another account.
    Lists,
    /// Such a list, and a file of this account could not be read. It may name the key too.
    NotKnown,
}

impl NamedBy {
    /// What the row says of it.
    const fn words(self) -> Option<&'static str> {
        match self {
            NamedBy::EveryWorkspace => None,
            NamedBy::Workspace => Some("azworkspace-old-keys-in-use"),
            NamedBy::Lists => Some("azworkspace-old-keys-not-yours"),
            NamedBy::NotKnown => Some("azworkspace-old-keys-not-known"),
        }
    }
}

/// A key without an account.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    name: String,
    by: NamedBy,
    /// Why it stayed at the last try.
    trouble: Option<Stays>,
    whom: Whom,
}

/// The keys of an earlier version that have no account yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    rows: Vec<Row>,
    /// Whether the person says whose they are, or only lets the system ask its question.
    whose: OldKeys,
    /// The accounts that can have them: their ids.
    accounts: Vec<String>,
    /// The keys that went to an account which has newer ones.
    beside: Vec<String>,
    /// The keys that another window gave to somebody else.
    elsewhere: Vec<String>,
}

impl Found {
    /// The names of the keys that wait, and what the window calls each: "SSH key vps1".
    pub(crate) fn waiting(&self) -> BTreeMap<String, String> {
        self.rows.iter().map(|row| (row.name.clone(), title(&row.name))).collect()
    }

    fn to(&self, row: &Row) -> Option<To> {
        match &row.whom {
            Whom::NotNow => None,
            Whom::Account(id) => Some(To::one(id)),
            Whom::All => To::all(&self.accounts),
        }
    }
}

/// The names under which an earlier version may have kept a key for the workspace in `dir`, and the ones that `records` name. Blocking: it reads files.
fn names(home: &Path, dir: &Path, records: &Records, id: &str, limits: &Limits) -> BTreeMap<String, NamedBy> {
    // The SSH keys of a workspace that cannot be read are found at a later sign-in, or in the lists.
    let mut is_all_read = !admin_model::was_put_aside(dir);
    let workspace = admin_model::look(dir, limits).unwrap_or_else(|words| {
        is_all_read = false;
        log::note(home, "old keys", id, &format!("the workspace was not read: {}", words.key));
        Workspace::default()
    });
    let copied = recovery::load(dir).unwrap_or_else(|words| {
        is_all_read = false;
        log::note(home, "old keys", id, &format!("the recovery file was not read: {}", words.key));
        None
    });
    let shared = |names: Vec<(String, String)>| names.into_iter().filter(|(service, _)| service == SHARED).map(|(_, name)| name);
    let of_code = copied.into_iter().flat_map(|file| file.kept).map(|kept| (kept.service, kept.name)).collect();
    let next_server = crate::ws_vm_jobs::read_pending(dir).and_then(|pending| pending.key.store_name());
    let beside = records.named();
    for unread in &beside.unread {
        log::note(home, "old keys", id, &format!("not read: {unread}"));
    }
    let by_a_list = if is_all_read { NamedBy::Lists } else { NamedBy::NotKnown };
    let lists = beside.keys.into_iter().map(|name| (name, by_a_list));
    let own = shared(Sources::of(&workspace).names()).chain(shared(of_code)).chain(next_server).map(|name| (name, NamedBy::Workspace));
    let every = shared(Sources::of(&Workspace::default()).names()).map(|name| (name, NamedBy::EveryWorkspace));
    // the last one counts for a name that is there more than once
    lists.chain(own).chain(every).filter(|(name, _)| account_key(name).is_some()).collect()
}

/// The account `id` signed in, and the person showed who they are: what an earlier version left without an account goes to it, or waits for an answer.
/// The system asks no second question here. Blocking.
pub(crate) fn after_sign_in(job: &LoginJob, id: &str, accounts: &AccountsHere, limits: &Limits) -> Found {
    let Some(unnamed) = job.unnamed.as_ref().filter(|_| !job.stop.is_set()) else { return Found::default() };
    if let Err(error) = unnamed.quiet.get(NEVER_THERE) {
        log::note(&job.home, "old keys", id, &format!("not looked for, the keyring does not answer: {error}"));
        return Found::default();
    }
    // an error is no "it is not there"
    let is_there = |name: &String| !matches!(unnamed.quiet.get(name).map(|held| held.map(Zeroizing::new)), Ok(None));
    let there: Vec<(String, NamedBy)> = names(&job.home, &job.dir, &unnamed.records, id, limits).into_iter().filter(|(name, _)| is_there(name)).collect();
    let known = accounts.all().map(|known| known.id().to_string());
    let known: Vec<String> = known.chain(account_remove::left_behind(&job.home, accounts)).collect();
    let whose = match accounts.old_keys() {
        OldKeys::OfTheOnlyAccount if known.iter().all(|other| other == id) => OldKeys::OfTheOnlyAccount,
        OldKeys::OfTheOnlyAccount | OldKeys::NeedAnAnswer => OldKeys::NeedAnAnswer,
    };
    let mut found = Found { rows: Vec::new(), whose, accounts: known, beside: Vec::new(), elsewhere: Vec::new() };
    for (name, by) in there {
        match whose {
            OldKeys::NeedAnAnswer => found.rows.push(Row { name, by, trouble: None, whom: Whom::NotNow }),
            OldKeys::OfTheOnlyAccount => match give(unnamed.quiet.as_ref(), unnamed, &name, &To::one(id)) {
                Ok(Went::Moved) => {}
                Ok(Went::Beside) => found.beside.push(name),
                Ok(Went::Elsewhere) => found.elsewhere.push(name),
                Err(stays) => {
                    log::note(&job.home, "old keys", id, &format!("{name} has no account still: {stays:?}"));
                    found.rows.push(Row { name, by, trouble: Some(stays), whom: Whom::Account(id.to_string()) });
                }
            },
        }
    }
    found
}

// ---- after a press ----

/// The keys go to the accounts that the person chose.
#[derive(Clone)]
pub(crate) struct Job {
    unnamed: Unnamed,
    gives: Vec<(String, To)>,
    home: std::path::PathBuf,
}

/// What became of each of them.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    ends: Vec<(String, Result<Went, Stays>)>,
}

/// Runs `job`. Blocking: the system may ask about each key.
pub(crate) fn run(job: Job) -> Answer {
    let Job { unnamed, gives, home } = job;
    let one = |(name, to): (String, To)| {
        let end = give(unnamed.asking.as_ref(), &unnamed, &name, &to);
        if let Err(stays) = &end {
            log::note(&home, "old keys", &to.first, &format!("{name} has no account still: {stays:?}"));
        }
        (name, end)
    };
    Answer { ends: gives.into_iter().map(one).collect() }
}

// ---- the window ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OldKeysAct {
    Open,
    /// The key of this name goes to `whom`, once "Assign" is pressed.
    For { name: String, whom: Whom },
    Assign,
}

/// The sign-in found these.
pub(crate) fn found(ws: &mut Ws, found: Found) {
    ws.old_keys = found;
}

/// The person is asked about the keys now, unless the window shows them something else: then the line at its foot does.
pub(crate) fn opens(ws: &mut Ws) {
    says_where(ws);
    if !ws.old_keys.rows.is_empty() && ws.sheet == Sheet::None {
        ws.sheet = Sheet::OldKeys;
    }
}

/// "SSH key vps1", "Access to Cloudflare".
fn title(name: &str) -> String {
    let (key, readable) = match account_key(name) {
        Some((AccountKey::Signing, readable)) => ("azworkspace-old-key-signing", readable),
        Some((AccountKey::Ssh, readable)) => ("azworkspace-old-key-ssh", readable),
        Some((AccountKey::PageLink, readable)) => ("azworkspace-old-key-page", readable),
        Some((AccountKey::MailRelay, readable)) => ("azworkspace-old-key-relay", readable),
        Some((AccountKey::ZoneToken, readable)) => ("azworkspace-old-key-zone", readable),
        Some((AccountKey::Cloudflare, readable)) => ("azworkspace-old-key-cloudflare", readable),
        Some((AccountKey::Registrar, readable)) => ("azworkspace-old-key-registrar", readable),
        Some((AccountKey::Provider, readable)) => ("azworkspace-old-key-provider", readable),
        Some((AccountKey::Servers, readable)) => ("azworkspace-old-key-servers", readable),
        Some((AccountKey::Support, readable)) => ("azworkspace-old-key-support", readable),
        None => return name.to_string(),
    };
    say(&Words::new(key).arg("name", readable))
}

/// Says which keys lie beside newer ones now, and which another window gave away. Once.
fn says_where(ws: &mut Ws) {
    let (beside, elsewhere) = (std::mem::take(&mut ws.old_keys.beside), std::mem::take(&mut ws.old_keys.elsewhere));
    for (key, names) in [("azworkspace-old-keys-beside", beside), ("azworkspace-old-keys-elsewhere", elsewhere)] {
        if names.is_empty() {
            continue;
        }
        let words = Words::new(key).arg("keys", names.iter().map(|name| title(name)).collect::<Vec<_>>().join(", "));
        if ws.notice.is_none() {
            ws.notice = Some(words);
        } else {
            ws.log(azul_appkit::update::unix_now(), words);
        }
    }
}

/// The line at the foot of the window as long as a key waits.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    if ws.old_keys.rows.is_empty() || !ws.login.signed_in() {
        return Vec::new();
    }
    let words = Words::new("azworkspace-old-keys-line").arg("count", ws.old_keys.rows.len());
    vec![Line { id: "keys:old".to_string(), level: Level::Warn, source: String::new(), words, fix: None, place: Place::OldKeys }]
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: OldKeysAct, out: &mut Vec<Effect>) {
    match act {
        OldKeysAct::Open => {
            if !ws.old_keys.rows.is_empty() {
                // the button is on the sheet of the recovery code too
                ws.close_sheet();
                ws.sheet = Sheet::OldKeys;
            }
        }
        OldKeysAct::For { name, whom } => {
            if let Some(row) = ws.old_keys.rows.iter_mut().find(|row| row.name == name) {
                row.whom = whom;
            }
        }
        OldKeysAct::Assign => {
            let Some(unnamed) = ws.services.unnamed.clone() else { return };
            let gives: Vec<(String, To)> = ws.old_keys.rows.iter().filter_map(|row| Some((row.name.clone(), ws.old_keys.to(row)?))).collect();
            if gives.is_empty() {
                ws.close_sheet();
                return;
            }
            work(ws, "azworkspace-busy-old-keys", WsJob::OldKeys(Box::new(Job { unnamed, gives, home: ws.home.clone() })), out);
        }
    }
}

/// Puts the answer into the window: what went is off the sheet, and what stayed says why.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut has_moved = false;
    for (name, end) in answer.ends {
        match end {
            Ok(went) => {
                has_moved = true;
                ws.old_keys.rows.retain(|row| row.name != name);
                match went {
                    Went::Moved => {}
                    Went::Beside => ws.old_keys.beside.push(name),
                    Went::Elsewhere => ws.old_keys.elsewhere.push(name),
                }
            }
            Err(stays) => {
                if let Some(row) = ws.old_keys.rows.iter_mut().find(|row| row.name == name) {
                    row.trouble = Some(stays);
                }
            }
        }
    }
    if ws.old_keys.rows.is_empty() && ws.sheet == Sheet::OldKeys {
        ws.close_sheet();
    }
    says_where(ws);
    ws.look_keys();
    // somebody signed out meanwhile: the next sign-in looks at everything anew
    if !has_moved || !ws.login.signed_in() {
        return Next::nothing();
    }
    // the account may have access to a company now that it had none to a moment ago
    crate::ws_cloudflare::saved_tokens_changed(ws);
    Next { jobs: crate::ws_recovery::has_more_keys(ws), ..Next::nothing() }
}

/// For the pages of the recovery code and the backup: the keys of `titles` have no account yet, so they are not in it, and whoever moves to another
/// computer now would leave them behind. The button asks whose they are. `None`: there is no such key.
pub(crate) fn not_saved<'a>(app: &RefAny, titles: impl Iterator<Item = &'a String>) -> Option<Dom> {
    let keys = titles.map(String::as_str).collect::<Vec<_>>().join(", ");
    if keys.is_empty() {
        return None;
    }
    let words = Words::new("azworkspace-old-keys-not-saved").arg("keys", keys);
    let row = vec![
        dot(Level::Warn),
        pieces::block("flex-grow: 1; min-width: 0px; font-size: 13px;", pieces::text(say(&words))),
        button(app, "azworkspace-access-assign", "workspace-old-keys-open", Act::OldKeys(OldKeysAct::Open)),
    ];
    Some(pieces::flex_row("gap: 10px; align-items: center;", row).with_id("workspace-old-keys-not-saved"))
}

/// One key: what it is, whom it goes to, and why it stayed.
fn row(ws: &Ws, app: &RefAny, at: usize, row: &Row) -> Dom {
    let found = &ws.old_keys;
    let name = title(&row.name);
    let mut line = vec![pieces::block("flex-grow: 1; min-width: 0px; font-size: 13px;", pieces::text(name.as_str()))];
    match found.whose {
        // there is one account, and it gets the key
        OldKeys::OfTheOnlyAccount => {}
        OldKeys::NeedAnAnswer => {
            let mut whom = vec![(t("azworkspace-old-keys-not-now"), Whom::NotNow)];
            whom.extend(found.accounts.iter().map(|id| (crate::ws_accounts::title(&ws.login.accounts, id), Whom::Account(id.clone()))));
            if found.accounts.len() > 1 {
                whom.push((t("azworkspace-old-keys-all"), Whom::All));
            }
            let chosen = whom.iter().position(|(_, whom)| *whom == row.whom);
            let options: Vec<Choice<Act>> = whom
                .into_iter()
                .enumerate()
                .map(|(n, (label, whom))| Choice::new(format!("workspace-old-keys-{at}-{n}"), label, Act::OldKeys(OldKeysAct::For { name: row.name.clone(), whom })))
                .collect();
            line.push(choice(app, &format!("workspace-old-keys-{at}"), &name, &options, chosen));
        }
    }
    let mut rows = vec![pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", line)];
    // The servers know one such key. An account without it makes one of its own at the next change, and the servers do not take that one.
    let is_signing = matches!(account_key(&row.name), Some((AccountKey::Signing, _)));
    if is_signing && found.accounts.len() > 1 && matches!(row.whom, Whom::Account(_)) {
        rows.push(plain(&t("azworkspace-old-keys-signing-one")).with_id(format!("workspace-old-keys-{at}-others")));
    }
    let by = match found.whose {
        OldKeys::NeedAnAnswer => row.by.words(),
        OldKeys::OfTheOnlyAccount => None,
    };
    rows.extend(by.map(|words| plain(&t(words)).with_id(format!("workspace-old-keys-{at}-by"))));
    if let Some(stays) = &row.trouble {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t(stays.words()))]).with_id(format!("workspace-old-keys-{at}-stays")));
    }
    pieces::column("gap: 4px; min-width: 0px;", rows)
}

/// The title (a key) and the content of the sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    let what = match ws.old_keys.whose {
        OldKeys::OfTheOnlyAccount => "azworkspace-old-keys-yours",
        OldKeys::NeedAnAnswer => "azworkspace-old-keys-whose",
    };
    let mut rows = vec![plain(&t(what))];
    rows.extend(ws.old_keys.rows.iter().enumerate().map(|(at, key)| row(ws, app, at, key)));
    rows.push(controls(vec![
        button(app, "azworkspace-old-keys-not-now", "workspace-old-keys-later", Act::CloseSheet),
        primary(app, "azworkspace-access-assign", "workspace-old-keys-assign", Act::OldKeys(OldKeysAct::Assign)),
    ]));
    ("azworkspace-old-keys-title", pieces::column("gap: 12px;", rows))
}

#[cfg(test)]
#[path = "ws_old_keys_test.rs"]
mod ws_old_keys_test;
