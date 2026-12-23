//! What the window does with the stores and the secrets in them, on top of the seam of
//! [`crate::secret_stores`]: the checks of what was typed, the user check before a value is
//! shown, Edit with its conflict, and the delete of a secret that runners may see.
//!
//! Every function is a plain function of the seam and its input, so a test runs it against
//! [`crate::secret_stores_fake`]. The library refuses what it knows (the active store, an account
//! token, a bad name, an old version); this file refuses only what the library cannot know or
//! what must be said before the call: an empty field, a text over a cap, the rule for a target,
//! a person who may not, a person who did not confirm.
//!
//! **Runners see names.** A runner's list holds the names of secrets ([`crate::runners`]), never
//! values. The name in that list and the name in the store are the same text (compared without
//! regard to case). Deleting the last secret of a name takes the name out of the list of the
//! runners first and puts it back when the library does not delete ([`begin_delete`] and
//! [`finish_delete`]); nothing else touches the lists.

use std::fmt;

use zeroize::Zeroizing;

use crate::{
    admin_model::{Action, Workspace},
    cli_line::Line,
    installs::Program,
    limits::Limits,
    runners::{Runners, RunnersCtx},
    secret_stores::{
        Access, Caps, CheckFor, Scope, ScopeKind, SecretInfo, SecretKey, SecretStores, StoreEntry, StoreError, StoreKind, UserCheck,
    },
    secret_stores_fake::valid_target,
    words::{Outcome, Words},
};

/// The name AzCI gives this computer as a runner.
pub const LOCAL_RUNNER: &str = "local";

/// Overwrites a typed text with zeros and empties it: a token or a value that is no longer needed.
pub fn wipe(text: &mut String) {
    zeroize::Zeroize::zeroize(text);
}

// ---- what the page shows ----

/// What a look at the stores found: the stores, the active one, and the secrets in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    /// Why there is no keyring (or no library). When it is set nothing else works, and the page
    /// says so plainly.
    pub keyring: Option<Words>,
    pub stores: Vec<StoreEntry>,
    pub active: String,
    /// The secrets of the active store, no value.
    pub secrets: Vec<SecretInfo>,
    /// Why the list of the secrets could not be read.
    pub problem: Option<Words>,
}

/// Looks at the stores: the keyring, the list, the active one, and the secrets of the active one.
/// Blocking.
#[must_use]
pub fn overview(stores: &dyn SecretStores) -> Overview {
    let keyring = stores.keyring_status().err().map(|e| e.words());
    let list = stores.stores();
    let active = stores.active();
    let mut found = Overview { keyring, ..Overview::default() };
    match (list, active) {
        (Ok(list), Ok(active)) => {
            found.stores = list;
            found.active = active;
        }
        (Err(error), _) | (_, Err(error)) => {
            if found.keyring.is_none() {
                found.problem = Some(error.words());
            }
            return found;
        }
    }
    if found.keyring.is_none() {
        match stores.list(&found.active) {
            Ok(secrets) => found.secrets = secrets,
            Err(error) => found.problem = Some(error.words()),
        }
    }
    found
}

/// The scope in words: "Organization", "Repository azlin/site".
#[must_use]
pub fn scope_words(scope: &Scope) -> Words {
    Words::new(match scope.kind {
        ScopeKind::Org => "azworkspace-kept-scope-line-org",
        ScopeKind::Repo => "azworkspace-kept-scope-line-repo",
        ScopeKind::Env => "azworkspace-kept-scope-line-env",
        ScopeKind::Runner => "azworkspace-kept-scope-line-runner",
    })
    .arg("target", &scope.target)
}

/// The line that hands the secret to a job: `azci run --secret GH_TOKEN --repo me/ci -- 'COMMAND'`. AzCI takes it from the active
/// store, so a secret of another store is named with its store. A secret of a runner goes to the jobs on that runner.
#[must_use]
pub fn job_line(store: &str, active: bool, info: &SecretInfo) -> String {
    let line = Line::new("azci").word("run").flag("--secret", &info.name);
    let line = match info.scope.kind {
        ScopeKind::Org => line,
        ScopeKind::Repo => line.flag("--repo", &info.scope.target),
        ScopeKind::Env => line.flag("--env", &info.scope.target),
        ScopeKind::Runner if info.scope.target == LOCAL_RUNNER => line,
        ScopeKind::Runner => line.flag("--node", &info.scope.target),
    };
    let line = if active { line } else { line.flag("--store", store) };
    line.word("--").word("'COMMAND'").finish()
}

// ---- who may ----

/// Why a machine does not get a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unseen {
    /// The runner of this name may see others, but not this one.
    NotTicked(String),
    /// The workspace has no runner that AzCI calls so.
    NoRunner,
}

impl Workspace {
    /// Whether the person who acts may change stores and secrets, and see a value: the same
    /// people who may change the runners.
    ///
    /// # Errors
    ///
    /// The person is not known (`azworkspace-model-unknown`) or may not (`azworkspace-kept-not-allowed`).
    pub fn may_manage_secrets(&self, actor: &str) -> Outcome<()> {
        let role = self.acting_role(actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", actor))?;
        if role.allows(Action::ManageServers) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-kept-not-allowed"))
        }
    }

    /// The runners a secret can be kept for: the name of the server, and the name its AzCI goes by, which is what a job on it is
    /// matched with.
    #[must_use]
    pub fn runner_targets(&self) -> Vec<(String, String)> {
        self.runner_servers().into_iter().map(|server| (server.name.clone(), self.program_name(&server.id, Program::Azci))).collect()
    }

    /// Why a job on the machine that AzCI calls `runner` does not get the secret `name`; `None`: it does. This computer is asked for no
    /// tick. A machine that is no runner here has no list, so it gets nothing of what the workspace decides about: no secret that is in
    /// its list of names, and none at all once there are runners (a runner that goes by another name in the network is such a machine).
    #[must_use]
    pub fn runner_refused(&self, runner: &str, name: &str) -> Option<Unseen> {
        if runner == LOCAL_RUNNER {
            return None;
        }
        let runners = self.runner_servers();
        let listed = self.runners.secrets.iter().find(|s| same_name(&s.name, name));
        let Some(server) = runners.iter().find(|server| self.program_name(&server.id, Program::Azci) == runner) else {
            return (listed.is_some() || !runners.is_empty()).then_some(Unseen::NoRunner);
        };
        let seen = listed.is_some_and(|s| self.runners.setting(&server.id).secrets.contains(&s.id));
        (!seen).then(|| Unseen::NotTicked(server.name.clone()))
    }

    /// The names of the runners that may see the secret with this name, in the order of the
    /// servers.
    #[must_use]
    pub fn runners_seeing_secret(&self, name: &str) -> Vec<String> {
        let Some(secret) = self.runners.secrets.iter().find(|s| same_name(&s.name, name)) else {
            return Vec::new();
        };
        self.runner_servers().into_iter().filter(|server| self.runners.setting(&server.id).secrets.contains(&secret.id)).map(|server| server.name.clone()).collect()
    }

    /// Puts the name of a secret that was just saved into the list of the runners, so that a
    /// runner can be allowed to see it. A name that is there already stays as it is.
    ///
    /// # Errors
    ///
    /// As [`Workspace::add_secret`]: the person may not, the list is full.
    pub fn link_secret_name(&mut self, c: &RunnersCtx<'_>, name: &str) -> Outcome<bool> {
        if self.runners.secrets.iter().any(|s| same_name(&s.name, name)) {
            return Ok(false);
        }
        self.add_secret(c, name).map(|_| true)
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

// ---- the stores ----

/// What the connect form holds.
#[derive(Clone)]
pub struct ConnectInput {
    pub name: String,
    pub kind: StoreKind,
    pub address: String,
    /// The pasted token. Empty for a local file.
    pub token: Zeroizing<String>,
}

impl fmt::Debug for ConnectInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectInput").field("name", &self.name).field("kind", &self.kind).field("address", &self.address).field("token", &"***").finish()
    }
}

fn limit(key: &str, max: usize) -> Words {
    Words::new(key).arg("max", max)
}

/// Connects a store. What was typed is checked first (empty, over a cap); the library tests the
/// token and keeps it only when it passed. The active store does not change.
///
/// # Errors
///
/// The words of a field that is empty or too long, or of the library's refusal (an account token,
/// a token that was not accepted, a store that cannot be reached, a name that is taken, no
/// keyring).
pub fn connect(stores: &dyn SecretStores, input: &ConnectInput, limits: &Limits) -> Outcome<Access> {
    let caps = stores.caps();
    let name = input.name.trim();
    if name.is_empty() {
        return Err(Words::new("azworkspace-store-name-empty"));
    }
    if name.chars().count() > caps.target_chars {
        return Err(limit("azworkspace-store-limit-name", caps.target_chars));
    }
    let address = input.address.trim();
    if address.chars().count() > limits.store_address_chars {
        return Err(limit("azworkspace-store-limit-address", limits.store_address_chars));
    }
    if input.kind.needs_token() && address.is_empty() {
        return Err(Words::new("azworkspace-store-address-empty"));
    }
    let token = if input.kind.needs_token() {
        let token = input.token.trim();
        if token.is_empty() {
            return Err(Words::new("azworkspace-store-token-empty"));
        }
        if token.chars().count() > limits.store_token_chars {
            return Err(limit("azworkspace-store-limit-token", limits.store_token_chars));
        }
        Some(Zeroizing::new(token.to_string()))
    } else {
        None
    };
    stores.connect(name, input.kind, address, token).map_err(|e| e.words())
}

/// Makes a connected store the active one.
///
/// # Errors
///
/// The words of the library's refusal.
pub fn switch(stores: &dyn SecretStores, name: &str) -> Outcome<()> {
    stores.switch(name).map_err(|e| e.words())
}

/// Tests the token of a connected store again.
///
/// # Errors
///
/// The words of the library's refusal.
pub fn check_store(stores: &dyn SecretStores, name: &str) -> Outcome<Access> {
    stores.check_store(name).map_err(|e| e.words())
}

/// Forgets a store: its entry and its items in the keyring. Nothing is deleted at the remote
/// service. The library refuses the active store and the built-in one.
///
/// # Errors
///
/// The words of the library's refusal.
pub fn delete_store(stores: &dyn SecretStores, name: &str) -> Outcome<()> {
    stores.delete_store(name).map_err(|e| e.words())
}

// ---- the secrets ----

/// What the form of a new secret holds.
#[derive(Clone)]
pub struct PutInput {
    pub name: String,
    pub kind: ScopeKind,
    /// The repository, the environment or the runner.
    pub target: String,
    /// The typed value. Empty when the value is made at random.
    pub value: Zeroizing<String>,
}

impl fmt::Debug for PutInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PutInput").field("name", &self.name).field("kind", &self.kind).field("target", &self.target).field("value", &"***").finish()
    }
}

/// The name and the scope of a form, checked: what the library cannot say before a call.
fn key_of(store: &str, input: &PutInput, caps: &Caps) -> Outcome<SecretKey> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(Words::new("azworkspace-kept-name-empty"));
    }
    if name.chars().count() > caps.name_chars {
        return Err(limit("azworkspace-kept-limit-name", caps.name_chars));
    }
    let target = if input.kind.needs_target() { input.target.trim() } else { "" };
    if input.kind.needs_target() && target.is_empty() {
        return Err(Words::new("azworkspace-kept-target-empty"));
    }
    if target.chars().count() > caps.target_chars {
        return Err(limit("azworkspace-kept-limit-target", caps.target_chars));
    }
    if !valid_target(input.kind, target, caps) {
        return Err(Words::new(match input.kind {
            ScopeKind::Repo => "azworkspace-kept-target-rule-repo",
            ScopeKind::Env => "azworkspace-kept-target-rule-env",
            ScopeKind::Runner => "azworkspace-kept-target-rule-runner",
            ScopeKind::Org => "azworkspace-kept-target-rule-org",
        }));
    }
    Ok(SecretKey { store: store.to_string(), scope: Scope::of(input.kind, target), name: name.to_string() })
}

/// A value, checked: 1 byte to the cap, no zero byte.
fn check_value(value: &str, caps: &Caps) -> Outcome<()> {
    if value.is_empty() {
        return Err(Words::new("azworkspace-kept-value-empty"));
    }
    if value.len() > caps.value_bytes {
        return Err(limit("azworkspace-kept-limit-value", caps.value_bytes));
    }
    if value.contains('\0') {
        return Err(Words::new("azworkspace-kept-value-nul"));
    }
    Ok(())
}

/// What was saved: the secret and its new version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub key: SecretKey,
    pub version: u64,
}

/// Saves the typed value as a new version of the secret, in the scope of the form, in `store`.
///
/// # Errors
///
/// The words of a field that is empty, too long or against the rule of its scope, or of the
/// library's refusal (read-only token, a name that is not a variable name or that differs from
/// another only in case, a full store).
pub fn put(stores: &dyn SecretStores, store: &str, input: &PutInput) -> Outcome<Saved> {
    let caps = stores.caps();
    let key = key_of(store, input, &caps)?;
    check_value(&input.value, &caps)?;
    let version = stores.put(&key, &input.value).map_err(|e| e.words())?;
    Ok(Saved { key, version })
}

/// Makes a new random value for the secret of the form and saves it as a new version. A secret
/// that is not there yet is made. The value is not shown.
///
/// # Errors
///
/// As [`put`] for the name and the scope.
pub fn rotate(stores: &dyn SecretStores, store: &str, input: &PutInput) -> Outcome<Saved> {
    let caps = stores.caps();
    let key = key_of(store, input, &caps)?;
    let version = stores.rotate(&key).map_err(|e| e.words())?;
    Ok(Saved { key, version })
}

/// Makes a new random value for a secret that is in the list.
///
/// # Errors
///
/// The words of the library's refusal.
pub fn rotate_key(stores: &dyn SecretStores, key: &SecretKey) -> Outcome<u64> {
    stores.rotate(key).map_err(|e| e.words())
}

/// A value that was read, with the version it has. It prints as `***`.
#[derive(Clone, PartialEq, Eq)]
pub struct Shown {
    pub key: SecretKey,
    pub version: u64,
    pub value: Zeroizing<String>,
}

impl fmt::Debug for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shown").field("key", &self.key).field("version", &self.version).field("value", &"***").finish()
    }
}

/// Asks the person at this computer, and only when they say yes reads the value. This is the one
/// door a value comes through: "Show" and the first step of "Edit".
///
/// # Errors
///
/// The person said no, closed the question, or the computer cannot ask; or the words of the
/// library's refusal. The library is not asked after a no.
pub fn reveal(stores: &dyn SecretStores, check: &dyn UserCheck, key: &SecretKey, why: CheckFor) -> Outcome<Shown> {
    check.confirm(&why.words(&key.name)).map_err(|e| e.words())?;
    let (version, value) = stores.get(key).map_err(|e| e.words())?;
    Ok(Shown { key: key.clone(), version, value })
}

/// How an edit ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edited {
    /// The new value is the new version.
    Saved { version: u64 },
    /// Somebody changed the secret since the version the edit was made against. Nothing was
    /// written. The person reloads, then edits again.
    Conflict { current: u64 },
}

/// Saves the new value as the next version, but only when the newest version is still the one
/// that was shown. The check and the write are one transaction in the library.
///
/// # Errors
///
/// The words of a value that is empty or too long, or of the library's refusal (read-only token,
/// the secret is gone). A change in between is [`Edited::Conflict`], not an error.
pub fn edit(stores: &dyn SecretStores, key: &SecretKey, expected: u64, value: &str) -> Outcome<Edited> {
    check_value(value, &stores.caps())?;
    match stores.edit(key, expected, value) {
        Ok(version) => Ok(Edited::Saved { version }),
        Err(StoreError::Conflict { current }) => Ok(Edited::Conflict { current }),
        Err(other) => Err(other.words()),
    }
}

// ---- deleting a secret ----

/// What the question before a delete says: the secret, whether it is the last one of its name,
/// and the runners that may see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletePlan {
    pub key: SecretKey,
    /// No other secret of this name is in the store (another scope's would still serve the
    /// runners that see the name).
    pub last_of_name: bool,
    /// The names of the runners that may see the secret. Empty unless it is the last of its name.
    pub runners: Vec<String>,
}

/// The facts the confirmation shows. `listed` is the list of the store the secret is in.
#[must_use]
pub fn plan_delete(ws: &Workspace, listed: &[SecretInfo], key: &SecretKey) -> DeletePlan {
    let last_of_name = !listed.iter().any(|info| same_name(&info.name, &key.name) && info.scope != key.scope);
    let runners = if last_of_name { ws.runners_seeing_secret(&key.name) } else { Vec::new() };
    DeletePlan { key: key.clone(), last_of_name, runners }
}

/// The first step of a delete: the name leaves the lists of the runners, and what the lists were is
/// kept in the ticket.
#[derive(Clone, Debug)]
pub struct DeleteTicket {
    pub key: SecretKey,
    /// The runners that saw the name.
    pub runners: Vec<String>,
    /// The lists as they were; `None` when nothing was changed.
    backup: Option<Runners>,
}

/// What a delete came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deleted {
    pub key: SecretKey,
    /// How many versions the library removed.
    pub versions: u64,
    /// From how many runners the name was taken away.
    pub runners: usize,
}

/// The first step: the person may; the name leaves the list of the runners and every runner's
/// list, when the secret is the last of its name. The second step is the library's delete, then
/// [`finish_delete`].
///
/// # Errors
///
/// The person may not. Nothing is changed.
pub fn begin_delete(ws: &mut Workspace, c: &RunnersCtx<'_>, plan: &DeletePlan) -> Outcome<DeleteTicket> {
    ws.may_manage_secrets(c.actor)?;
    let mut ticket = DeleteTicket { key: plan.key.clone(), runners: Vec::new(), backup: None };
    if !plan.last_of_name {
        return Ok(ticket);
    }
    let Some(id) = ws.runners.secrets.iter().find(|s| same_name(&s.name, &plan.key.name)).map(|s| s.id.clone()) else {
        return Ok(ticket);
    };
    let before = ws.runners.clone();
    ws.remove_secret(c, &id)?;
    ticket.runners = plan.runners.clone();
    ticket.backup = Some(before);
    Ok(ticket)
}

/// The second step, with what the library answered. When it did not delete, the lists of the
/// runners are put back as they were.
///
/// # Errors
///
/// The words of the library's refusal. The lists are what they were before [`begin_delete`].
pub fn finish_delete(ws: &mut Workspace, ticket: DeleteTicket, result: Result<u64, StoreError>) -> Outcome<Deleted> {
    match result {
        Ok(versions) => Ok(Deleted { key: ticket.key, versions, runners: ticket.runners.len() }),
        Err(error) => {
            if let Some(before) = ticket.backup {
                ws.runners = before;
            }
            Err(error.words())
        }
    }
}

#[cfg(test)]
#[path = "secrets_flow_test.rs"]
mod secrets_flow_test;
