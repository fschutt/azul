//! The deploy keys of a site: what a CI job may put on its servers. The rules are azproxy's (`deploykey`), and so are the words that go to the
//! servers: `azproxy deploy-key list, create, revoke, approve`. This file holds what the last answer said, the form of a new key, and the way of
//! its secret half: from azproxy straight into a store of secrets, or shown once.
//!
//! The secret half is in a job and in [`KeysUi::shown`] until its sheet is closed, and nowhere else. A key whose secret half could not be stored
//! is stopped again: nobody has it, and it would be one more key that counts.

use std::{collections::BTreeMap, fmt};

use azworkspace_core::{
    access::model::{NeededKey, StoredKey},
    admin_model::Workspace,
    secret_stores::{Scope, ScopeKind, SecretStores, Zeroizing},
    secrets_flow::{self, PutInput},
    words::Words,
};
use serde_json::Value;

use crate::{screen::Facts, ws_site::LOOK_EVERY, ws_site_backend::SiteBackend};

/// The most rows that are read of an answer.
const MOST: usize = 64;
/// The name that a job finds the key under, when nothing else is typed.
pub(crate) const SECRET_NAME: &str = "AZPAGES_KEY";
/// The most characters of a typed text.
pub(crate) const MOST_TYPED: usize = 200;

/// What a key may do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum May {
    #[default]
    Preview,
    Ask,
    Live,
}

impl May {
    pub(crate) const ALL: [May; 3] = [May::Preview, May::Ask, May::Live];

    /// The word of azproxy.
    pub(crate) fn word(self) -> &'static str {
        match self {
            May::Preview => "preview",
            May::Ask => "ask",
            May::Live => "live",
        }
    }

    fn of(word: &str) -> Option<May> {
        May::ALL.into_iter().find(|may| may.word() == word)
    }

    /// The key of its words.
    pub(crate) fn words(self) -> &'static str {
        match self {
            May::Preview => "azworkspace-site-keys-may-preview",
            May::Ask => "azworkspace-site-keys-may-ask",
            May::Live => "azworkspace-site-keys-may-live",
        }
    }
}

/// How long a new key works, in days: the first is the usual one of azproxy.
pub(crate) const DAYS: [u64; 4] = [90, 30, 180, 366];

/// The last upload with a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Last {
    pub(crate) at: u64,
    pub(crate) version: u64,
    pub(crate) commit: String,
    pub(crate) from: String,
}

/// A key on the list of the site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) may: May,
    pub(crate) until: u64,
    /// The account that made it; empty for the owner.
    pub(crate) by: String,
    pub(crate) last: Option<Last>,
}

/// A version that a key uploaded and that goes live after a yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) version: u64,
    pub(crate) build: String,
    pub(crate) commit: String,
    pub(crate) key: String,
    pub(crate) at: u64,
    /// What it asks for that the last version of the owner did not, or why that cannot be said.
    pub(crate) new: Result<Vec<String>, String>,
    /// All that it asks for.
    pub(crate) all: Result<Vec<String>, String>,
    /// The digest of it: the yes names it.
    pub(crate) asks: String,
}

/// A yes to a version: what it asked for when the person saw it, and whether the person was asked about that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Yes {
    pub(crate) build: String,
    pub(crate) version: u64,
    pub(crate) asks: String,
    pub(crate) sure: bool,
}

/// What the servers of the site said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) keys: Vec<Key>,
    pub(crate) waiting: Vec<Waiting>,
    /// The servers that did not answer.
    pub(crate) missed: Vec<String>,
}

fn text_of(value: &Value, name: &str) -> String {
    value.get(name).and_then(Value::as_str).unwrap_or("").chars().take(300).collect()
}

fn number_of(value: &Value, name: &str) -> u64 {
    value.get(name).and_then(Value::as_u64).unwrap_or(0)
}

fn rows<'a>(value: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    value.get(name).and_then(Value::as_array).into_iter().flatten().take(MOST)
}

impl Seen {
    /// Reads `azproxy deploy-key list --json`; `None` for something else.
    pub(crate) fn of_json(value: &Value) -> Option<Seen> {
        value.get("keys")?.as_array()?;
        let last = |last: &Value| Last { at: number_of(last, "at"), version: number_of(last, "version"), commit: text_of(last, "commit"), from: text_of(last, "from") };
        let keys = rows(value, "keys")
            .filter_map(|key| Some(Key { id: text_of(key, "id"), name: text_of(key, "name"), may: May::of(key.get("may")?.as_str()?)?, until: number_of(key, "until"), by: text_of(key, "by"), last: key.get("last").filter(|used| used.is_object()).map(last) }))
            .collect();
        let waiting = rows(value, "waiting")
            .map(|one| {
                let list = |name: &str| match one.get(name).and_then(Value::as_array) {
                    Some(asks) => Ok(asks.iter().filter_map(Value::as_str).take(400).map(str::to_string).collect()),
                    None => Err(text_of(one, "unsure")),
                };
                Waiting {
                version: number_of(one, "version"),
                build: text_of(one, "build"),
                commit: text_of(one, "commit"),
                key: text_of(one, "key"),
                at: number_of(one, "at"),
                new: list("new"),
                all: list("all"),
                asks: text_of(one, "asks"),
                }
            })
            .collect();
        // One that answers with an older list still takes a key that is over elsewhere.
        let serial = |server: &Value| number_of(server, "serial");
        let newest = rows(value, "servers").map(serial).max().unwrap_or(0);
        let is_behind = |server: &Value| (1..newest).contains(&serial(server));
        // A server that this computer does not know is as silent as one that is off.
        let unknown = rows(value, "unknown").filter_map(Value::as_str).map(|id| id.chars().take(12).collect());
        let missed = rows(value, "servers").filter(|server| server.get("error").is_some() || is_behind(server)).map(|server| text_of(server, "proxy")).chain(unknown).collect();
        Some(Seen { keys, waiting, missed })
    }
}

/// What a new key is asked to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wish {
    pub(crate) name: String,
    pub(crate) may: May,
    pub(crate) days: u64,
    /// The account that makes it.
    pub(crate) by: String,
}

/// A key that was made. Its secret half is here once.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Made {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) key: Zeroizing<String>,
    /// The servers that did not take the list.
    pub(crate) missed: Vec<String>,
}

impl fmt::Debug for Made {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Made").field("id", &self.id).field("name", &self.name).field("key", &"***").field("missed", &self.missed).finish()
    }
}

impl Made {
    /// Reads `azproxy deploy-key create NAME --json`. `missed` are the servers without the new list, from the rows of the command.
    pub(crate) fn of_json(value: &Value, missed: Vec<String>) -> Option<Made> {
        let key = Zeroizing::new(value.get("key")?.as_str()?.to_string());
        Some(Made { id: value.get("id")?.as_str()?.to_string(), name: text_of(value, "name"), key, missed })
    }
}

/// Where the secret half of a new key goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Place {
    /// Into the store of secrets that is in use.
    #[default]
    Store,
    /// On the screen, once.
    Show,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyField {
    Name,
    Secret,
    Repository,
}

/// The form of a new key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) name: String,
    pub(crate) secret: String,
    /// The repository whose jobs get the key; every job of the workspace when it is empty.
    pub(crate) repository: String,
    pub(crate) may: May,
    pub(crate) days: u64,
    pub(crate) place: Place,
}

impl Default for Form {
    fn default() -> Form {
        Form { name: String::new(), secret: SECRET_NAME.to_string(), repository: String::new(), may: May::default(), days: DAYS[0], place: Place::default() }
    }
}

impl Form {
    pub(crate) fn get(&self, field: KeyField) -> &str {
        match field {
            KeyField::Name => &self.name,
            KeyField::Secret => &self.secret,
            KeyField::Repository => &self.repository,
        }
    }

    pub(crate) fn set(&mut self, field: KeyField, text: &str) {
        let text: String = text.chars().take(MOST_TYPED).collect();
        match field {
            KeyField::Name => self.name = text,
            KeyField::Secret => self.secret = text,
            KeyField::Repository => self.repository = text,
        }
    }
}

/// The sheets of the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeySheet {
    /// The form of a new key.
    New,
    /// The secret half of the key that was made, once.
    Shown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeysAct {
    Look,
    /// Opens the form.
    New,
    /// Opens it for a key that was stopped and that the CI needs again: the same name, rights and end, shown once.
    Renew(NeededKey),
    /// The CI needs none any more.
    Enough(NeededKey),
    May(May),
    Days(u64),
    Place(Place),
    /// Makes the key of the form.
    Make,
    CopyShown,
    /// Stops the key with this id; the name is for the question before it.
    Stop { id: String, name: String },
    /// Lets a version go live.
    Let(Yes),
}

/// A call to the servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeysCall {
    Look,
    Make { wish: Wish, into: Option<Kept> },
    Stop { id: String, name: String },
    Let(Yes),
}

/// The secret that a new key becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) secret: String,
    pub(crate) repository: String,
}

impl Kept {
    fn scope(&self) -> Scope {
        let target = self.repository.trim().to_string();
        Scope { kind: if target.is_empty() { ScopeKind::Org } else { ScopeKind::Repo }, target }
    }
}

impl KeysCall {
    /// Whether a closed window would stop it in the middle.
    pub(crate) fn is_change(&self) -> bool {
        *self != KeysCall::Look
    }

    pub(crate) fn busy(&self) -> &'static str {
        match self {
            KeysCall::Look => "azworkspace-busy-site",
            KeysCall::Make { .. } => "azworkspace-busy-site-key-make",
            KeysCall::Stop { .. } => "azworkspace-busy-site-key-stop",
            KeysCall::Let(_) => "azworkspace-busy-site-key-let",
        }
    }
}

/// What came of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Done {
    /// The key is made; its secret half is here when it is to be shown.
    Made { name: String, shown: Option<Made>, stored: Option<StoredKey>, missed: Vec<String> },
    Stopped { name: String, missed: Vec<String> },
    Let { version: u64 },
}

#[derive(Clone, Debug)]
pub(crate) struct KeysAnswer {
    /// What a change came to; `None` after a look.
    pub(crate) done: Option<Result<Done, Words>>,
    /// What the servers say after it.
    pub(crate) seen: Result<Seen, Words>,
}

impl KeysAnswer {
    /// Nobody is signed in any more: the secret half is dropped, and the key is named so that it is stopped.
    pub(crate) fn drop_secret(&mut self) {
        if let Some(Ok(Done::Made { name, shown: Some(_), .. })) = &self.done {
            self.done = Some(Err(Words::new("azworkspace-site-keys-left-over").arg("name", name)));
        }
    }
}

/// Makes the key and brings its secret half to its place.
fn make(backend: &dyn SiteBackend, stores: Option<&dyn SecretStores>, network: &str, host: &str, wish: &Wish, into: Option<&Kept>) -> Result<Done, Words> {
    // Before a key is on the servers: a store that is not there is no reason to make one.
    let store = match (into, stores) {
        (None, _) => None,
        (Some(into), Some(stores)) => {
            stores.keyring_status().map_err(|error| error.words())?;
            let active = stores.active().map_err(|error| error.words())?;
            if active.is_empty() {
                return Err(Words::new("azworkspace-site-keys-no-store"));
            }
            // The same name may hold the key of another site.
            let overview = secrets_flow::overview(stores);
            if let Some(problem) = overview.problem {
                return Err(problem);
            }
            let (name, scope) = (into.secret.trim(), into.scope());
            if overview.secrets.iter().any(|secret| secret.name.eq_ignore_ascii_case(name) && secret.scope == scope) {
                return Err(Words::new("azworkspace-site-keys-taken").arg("name", name));
            }
            Some((into, stores, active))
        }
        (Some(_), None) => return Err(Words::new("azworkspace-site-keys-no-store")),
    };
    let made = backend.deploy_key_make(network, host, wish)?;
    let missed = made.missed.clone();
    let Some((into, stores, active)) = store else { return Ok(Done::Made { name: made.name.clone(), shown: Some(made), stored: None, missed }) };
    let scope = into.scope();
    let input = PutInput { name: into.secret.trim().to_string(), kind: scope.kind, target: scope.target, value: made.key.clone() };
    match secrets_flow::put(stores, &active, &input) {
        Ok(_) => {
            let stored = StoredKey { key: made.id, store: active, secret: into.secret.trim().to_string(), repository: into.repository.trim().to_string(), was: String::new() };
            Ok(Done::Made { name: made.name, shown: None, stored: Some(stored), missed })
        }
        // Nobody has the secret half: the key goes again.
        Err(why) => match backend.deploy_key_stop(network, host, &made.id) {
            Ok(_) => Err(why),
            Err(_) => Err(Words::new("azworkspace-site-keys-left-over").arg("name", made.name.as_str())),
        },
    }
}

/// Runs a call. Blocking: on a worker.
pub(crate) fn run(backend: &dyn SiteBackend, stores: Option<&dyn SecretStores>, network: &str, host: &str, call: KeysCall) -> KeysAnswer {
    let done = match call {
        KeysCall::Look => None,
        KeysCall::Make { wish, into } => Some(make(backend, stores, network, host, &wish, into.as_ref())),
        KeysCall::Stop { id, name } => Some(backend.deploy_key_stop(network, host, &id).map(|missed| Done::Stopped { name, missed })),
        KeysCall::Let(yes) => Some(backend.deploy_key_let(network, host, &yes).map(|()| Done::Let { version: yes.version })),
    };
    KeysAnswer { done, seen: backend.deploy_keys(network, host) }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct KeysUi {
    seen: BTreeMap<String, Seen>,
    asked: BTreeMap<String, u64>,
    problem: BTreeMap<String, Words>,
    pub(crate) form: Form,
    /// The key that is shown once.
    pub(crate) shown: Option<Made>,
    /// A change runs: the next one waits, so that no answer meets the sheet of another.
    changing: bool,
}

impl KeysUi {
    pub(crate) fn seen(&self, host: &str) -> Option<&Seen> {
        self.seen.get(host)
    }

    pub(crate) fn problem(&self, host: &str) -> Option<&Words> {
        self.problem.get(host)
    }

    pub(crate) fn is_due(&self, host: &str, now: u64) -> bool {
        self.asked.get(host).is_none_or(|at| now.saturating_sub(*at) >= LOOK_EVERY)
    }

    pub(crate) fn ask(&mut self, host: &str, now: u64) {
        self.asked.insert(host.to_string(), now);
    }

    /// The sheet that held the secret half was closed.
    pub(crate) fn closed(&mut self) {
        self.shown = None;
        self.form = Form::default();
    }
}

/// What a press comes to for the screen.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Nothing,
    Open(KeySheet),
    /// The secret half of a key.
    Copy(Zeroizing<String>),
    Call(KeysCall),
    /// It cannot be done, and why.
    Refused(Words),
}

/// `networks` are the ones that serve the site.
pub(crate) fn update(st: &mut KeysUi, model: &Workspace, f: &Facts<'_>, networks: usize, act: KeysAct) -> Step {
    let refused = |key: &'static str| Step::Refused(Words::new(key));
    let changes = !matches!(act, KeysAct::Look | KeysAct::Enough(_) | KeysAct::May(_) | KeysAct::Days(_) | KeysAct::Place(_) | KeysAct::CopyShown);
    if changes && !f.may_manage_servers(model) {
        return refused("azworkspace-pages-not-allowed");
    }
    // Each network has servers of its own and a list of its own: a key that is made on one would be missing on the other.
    if changes && networks > 1 {
        return refused("azworkspace-site-keys-several-networks");
    }
    if changes && !matches!(act, KeysAct::New | KeysAct::Renew(_)) && st.changing {
        return refused("azworkspace-site-keys-running");
    }
    let step = step(st, model, f, act);
    st.changing |= matches!(&step, Step::Call(call) if call.is_change());
    step
}

fn step(st: &mut KeysUi, model: &Workspace, f: &Facts<'_>, act: KeysAct) -> Step {
    let refused = |key: &'static str| Step::Refused(Words::new(key));
    match act {
        KeysAct::Look => Step::Call(KeysCall::Look),
        KeysAct::New => {
            st.closed();
            Step::Open(KeySheet::New)
        }
        KeysAct::Renew(old) => {
            st.closed();
            let days = if old.until == 0 { DAYS[0] } else { old.until.saturating_sub(f.now).div_ceil(86_400).clamp(1, DAYS[3]) };
            st.form = Form { name: old.name, may: May::of(&old.may).unwrap_or_default(), days, place: Place::Show, ..Form::default() };
            Step::Open(KeySheet::New)
        }
        // The window takes the line out of the workspace ([`crate::ws_host_site`]).
        KeysAct::Enough(_) => Step::Nothing,
        KeysAct::May(may) => {
            st.form.may = may;
            Step::Nothing
        }
        KeysAct::Days(days) => {
            st.form.days = days;
            Step::Nothing
        }
        KeysAct::Place(place) => {
            st.form.place = place;
            Step::Nothing
        }
        KeysAct::Make => {
            let name = st.form.name.trim().to_string();
            if name.is_empty() {
                return refused("azworkspace-site-keys-no-name");
            }
            let into = match st.form.place {
                Place::Show => None,
                Place::Store => {
                    if let Err(words) = model.may_manage_secrets(f.actor) {
                        return Step::Refused(words);
                    }
                    Some(Kept { secret: st.form.secret.clone(), repository: st.form.repository.clone() })
                }
            };
            Step::Call(KeysCall::Make { wish: Wish { name, may: st.form.may, days: st.form.days, by: model.person(f.actor).and_then(|person| person.account.clone()).unwrap_or_default() }, into })
        }
        KeysAct::CopyShown => st.shown.as_ref().map_or(Step::Nothing, |made| Step::Copy(made.key.clone())),
        KeysAct::Stop { id, name } => Step::Call(KeysCall::Stop { id, name }),
        KeysAct::Let(yes) => Step::Call(KeysCall::Let(yes)),
    }
}

/// What an answer comes to for the window.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum After {
    Nothing,
    Say(Words),
    /// Say it, and close the form of the key.
    Stored(Words),
    /// Say it, and leave the form as it is.
    Fault(Words),
    /// Show the secret half.
    Show,
}

pub(crate) fn apply(st: &mut KeysUi, host: &str, answer: KeysAnswer) -> After {
    match answer.seen {
        Ok(seen) => {
            st.problem.remove(host);
            st.seen.insert(host.to_string(), seen);
        }
        // The last answer stays, and the reason is over it.
        Err(words) => {
            st.problem.insert(host.to_string(), words);
        }
    }
    st.changing &= answer.done.is_none();
    let without = |key: &'static str, missed: &[String]| Words::new(key).arg("servers", missed.join(", "));
    match answer.done {
        None => After::Nothing,
        Some(Err(words)) => After::Fault(words),
        Some(Ok(Done::Made { shown: Some(made), .. })) => {
            st.shown = Some(made);
            After::Show
        }
        Some(Ok(Done::Made { name, missed, .. })) if missed.is_empty() => After::Stored(Words::new("azworkspace-site-keys-stored-done").arg("name", name)),
        Some(Ok(Done::Made { name, missed, .. })) => After::Stored(without("azworkspace-site-keys-stored-without", &missed).arg("name", name)),
        Some(Ok(Done::Stopped { name, missed })) if missed.is_empty() => After::Say(Words::new("azworkspace-site-keys-stopped-done").arg("name", name)),
        Some(Ok(Done::Stopped { name, missed })) => After::Say(without("azworkspace-site-keys-stopped-without", &missed).arg("name", name)),
        Some(Ok(Done::Let { version })) => After::Say(Words::new("azworkspace-site-keys-let-done").arg("version", version)),
    }
}

/// The keys of a shop, for the pictures.
pub(crate) fn sample(now: u64) -> Seen {
    let day = 86_400;
    let key = |id: &str, name: &str, may: May, until: u64, last: Option<(u64, u64, &str, &str)>| Key {
        id: id.repeat(32),
        name: name.to_string(),
        may,
        until,
        by: String::new(),
        last: last.map(|(ago, version, commit, from)| Last { at: now.saturating_sub(ago), version, commit: commit.to_string(), from: from.to_string() }),
    };
    Seen {
        keys: vec![
            key("3c", "GitHub previews", May::Preview, now + 74 * day, Some((2 * 3_600, 44, "1f2e3d4c5b6a", "203.0.113.24"))),
            key("a7", "Release job", May::Ask, now + 21 * day, Some((26 * 3_600, 43, "9b0c77aa91d4", "203.0.113.24"))),
            key("51", "Old laptop", May::Live, now.saturating_sub(3 * day), None),
        ],
        waiting: vec![
            Waiting { version: 43, build: "9b".repeat(32), commit: "9b0c77aa91d4".to_string(), key: "Release job".to_string(), at: now.saturating_sub(26 * 3_600), new: Ok(vec!["outgoing connect-src https://api.example.net".to_string()]), all: Ok(vec!["host shop.example.net".to_string(), "outgoing connect-src https://api.example.net".to_string()]), asks: "5d".repeat(32) },
        ],
        missed: Vec::new(),
    }
}

#[cfg(test)]
#[path = "ws_site_keys_test.rs"]
mod ws_site_keys_test;
