//! The stores of secrets and the secrets kept in them: what the window holds of them while it
//! runs, and what its buttons do.
//!
//! The rules are the core crate's (`secrets_flow`, on the seam `secret_stores`). This file decides
//! who acts, what is open and what a form holds, and it starts the work on a worker: a call of the
//! library may wait for the keyring, the network or the person at the keyboard, so no callback
//! makes one. A refusal of the library comes back as words and is shown inside the sheet that is
//! open. A command that changed the lists of the runners asks for a save.
//!
//! No value is kept here beyond what is on the screen: a value that was asked for is held in
//! `SecretsUi::shown` until its sheet is closed, and the typed texts are wiped when a sheet closes
//! or its work is done. A token or a value is in a job and nowhere else.

use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
};

use azci::{refusal::Refusal, rights::Standing};
use azul_storage::keyring::KeyringStore;
use azul_storage_azul::azul_keyring::AppKeyrings;
use azworkspace_core::{
    runners::RunnersCtx,
    secret_stores::{Access, Caps, CheckFor, ScopeKind, SecretKey, SecretStores, StoreError, StoreKind, UserCheck, Zeroizing},
    secret_stores_fake::{FakeCheck, FakeStores, NoCheck, NoStores},
    secret_stores_library::{LibraryStores, StorageKeyring},
    secrets_flow::{self, ConnectInput, DeletePlan, DeleteTicket, Deleted, Edited, Overview, PutInput, Saved, Shown},
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{Next, WsJob},
    ws_nav::{Section, View},
    ws_person::{Begun, SystemCheck},
    ws_sign_out::Kind,
};

// ---- what the window reaches ----

/// The stores and the question to the person: the real ones, or the stand-ins of a sample run.
#[derive(Clone)]
pub(crate) struct SecretServices {
    pub(crate) stores: Arc<dyn SecretStores>,
    pub(crate) check: Arc<dyn UserCheck>,
    /// The same question as `check`, when it is the one of the system: the window opens the dialog and puts the answer in.
    pub(crate) system: Option<Arc<SystemCheck>>,
    /// The folder where AzCI looks for the program that holds the keyring; none in a sample run.
    pub(crate) keeper: Option<PathBuf>,
}

impl SecretServices {
    /// After a sign-out the question to the person goes on: its dialog may still be on the screen, and it holds no secret.
    pub(crate) fn keep_question(&mut self, before: Option<Arc<SystemCheck>>) {
        if let (Some(system), Some(_)) = (before, &self.system) {
            self.check = system.clone();
            self.system = Some(system);
        }
    }

    /// The real world before the folder is known: the stores say that this build has none. The
    /// window replaces it at its start ([`SecretServices::real_in`]).
    pub(crate) fn real() -> SecretServices {
        SecretServices { stores: Arc::new(NoStores), check: Arc::new(NoCheck), system: None, keeper: None }
    }

    /// The real world: the stores of the shared library in `root` (`~/.azlin/ci`), opened by the
    /// first call on a worker, the keyring of the system, and its question to the person.
    pub(crate) fn real_in(root: PathBuf, keyring: Arc<dyn KeyringStore>) -> SecretServices {
        let system = Arc::new(SystemCheck::of_this_computer());
        SecretServices { stores: Arc::new(LibraryStores::lazy(root.clone(), keyring)), check: system.clone(), system: Some(system), keeper: Some(root) }
    }

    /// The stand-ins: two stores with a few secrets, and a person who says yes.
    pub(crate) fn sample() -> SecretServices {
        SecretServices { stores: Arc::new(FakeStores::sample()), check: Arc::new(FakeCheck::allow()), system: None, keeper: None }
    }
}

// ---- the texts ----

/// The field that holds a text of this section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SecretField {
    /// The name of a store being connected.
    StoreName,
    /// Its address.
    StoreAddress,
    /// Its token. In memory only.
    StoreToken,
    /// The name of a secret being made.
    Name,
    /// What the scope of that secret names (a repository, an environment).
    Target,
    /// Its value. In memory only.
    Value,
    /// The new value of an edit. In memory only.
    NewValue,
}

/// The texts typed in this section. `Debug` prints the token and the values as `***`.
#[derive(Clone, Default)]
pub(crate) struct SecretDrafts {
    pub(crate) store_name: String,
    pub(crate) store_address: String,
    pub(crate) store_token: String,
    pub(crate) name: String,
    pub(crate) target: String,
    pub(crate) value: String,
    pub(crate) new_value: String,
}

impl fmt::Debug for SecretDrafts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretDrafts")
            .field("store_name", &self.store_name)
            .field("store_address", &self.store_address)
            .field("name", &self.name)
            .field("target", &self.target)
            .field("secrets", &"***")
            .finish()
    }
}

impl SecretDrafts {
    /// The text of `field`.
    #[cfg(test)]
    pub(crate) fn get(&self, field: SecretField) -> &str {
        match field {
            SecretField::StoreName => &self.store_name,
            SecretField::StoreAddress => &self.store_address,
            SecretField::StoreToken => &self.store_token,
            SecretField::Name => &self.name,
            SecretField::Target => &self.target,
            SecretField::Value => &self.value,
            SecretField::NewValue => &self.new_value,
        }
    }

    /// Keeps `text` as the text of `field`.
    pub(crate) fn set(&mut self, field: SecretField, text: &str) {
        let slot = match field {
            SecretField::StoreName => &mut self.store_name,
            SecretField::StoreAddress => &mut self.store_address,
            SecretField::StoreToken => &mut self.store_token,
            SecretField::Name => &mut self.name,
            SecretField::Target => &mut self.target,
            SecretField::Value => &mut self.value,
            SecretField::NewValue => &mut self.new_value,
        };
        secrets_flow::wipe(slot);
        slot.push_str(text);
    }

    /// Wipes the token and the values; the names stay.
    pub(crate) fn wipe_secrets(&mut self) {
        for slot in [&mut self.store_token, &mut self.value, &mut self.new_value] {
            secrets_flow::wipe(slot);
        }
    }

    /// Wipes every text: the token and the values are overwritten with zeros first.
    pub(crate) fn wipe(&mut self) {
        for slot in [&mut self.store_name, &mut self.store_address, &mut self.store_token, &mut self.name, &mut self.target, &mut self.value, &mut self.new_value] {
            secrets_flow::wipe(slot);
        }
    }
}

/// The most a field keeps while it is typed: one more than the cap of the library, so that the
/// form says "too long" and nothing is cut (a cut value is a wrong value).
pub(crate) fn draft_cap(ws: &Ws, field: SecretField) -> usize {
    let caps = ws.secret_caps();
    let most = match field {
        SecretField::StoreName | SecretField::Target => caps.target_chars,
        SecretField::StoreAddress => ws.limits.store_address_chars,
        SecretField::StoreToken => ws.limits.store_token_chars,
        SecretField::Name => caps.name_chars,
        SecretField::Value | SecretField::NewValue => caps.value_bytes,
    };
    most.saturating_add(1)
}

/// Enter in a field of a form: the button of the form is pressed.
pub(crate) fn enter(field: SecretField) -> Option<Act> {
    match field {
        SecretField::StoreName | SecretField::StoreAddress | SecretField::StoreToken => Some(Act::Secrets(SecretsAct::Connect)),
        SecretField::Name | SecretField::Target => Some(Act::Secrets(SecretsAct::Save)),
        SecretField::Value | SecretField::NewValue => None,
    }
}

// ---- the sheets and the buttons ----

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SecretSheet {
    /// The form that connects a store.
    Connect,
    /// The form of a new secret: name, scope, value.
    New,
    /// A value that was asked for. It is on the screen until the sheet is closed.
    Shown,
    /// Edit: the current value and the field for the new one.
    Edit,
    /// The question before a new random value is made.
    Rotate(SecretKey),
    /// The question before a secret is deleted, with the runners that may see it.
    DeleteSecret(DeletePlan),
    /// The question before a store is forgotten.
    DeleteStore(String),
}

/// What the state op calls the sheet.
pub(crate) fn name(sheet: &SecretSheet) -> &'static str {
    match sheet {
        SecretSheet::Connect => "store-connect",
        SecretSheet::New => "kept-new",
        SecretSheet::Shown => "kept-shown",
        SecretSheet::Edit => "kept-edit",
        SecretSheet::Rotate(_) => "kept-rotate",
        SecretSheet::DeleteSecret(_) => "kept-delete",
        SecretSheet::DeleteStore(_) => "store-delete",
    }
}

/// What the buttons of the stores and the kept secrets do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SecretsAct {
    /// Reads the stores and the secrets of the active one again.
    Reload,
    /// Opens a form or a question, with its texts empty.
    Sheet(SecretSheet),
    /// Opens the question before a secret is deleted.
    AskDelete(SecretKey),
    /// The kind of the store the form connects.
    PickKind(StoreKind),
    /// The scope of the secret the form makes.
    PickScope(ScopeKind),
    /// A runner as the target of the scope.
    PickTarget(String),
    /// "Connect": the token is tested, and only a token that passed is kept.
    Connect,
    /// "Use this store".
    Switch(String),
    /// "Test the token".
    CheckStore(String),
    /// "Forget the store" on its question.
    DeleteStore(String),
    /// "Save" on the form of a new secret.
    Save,
    /// "Make a random value" on the same form.
    MakeRandom,
    /// "Show": the person is asked, then the value is on the screen.
    Show(SecretKey),
    /// "Edit": the person is asked, then the current value and the field for the new one.
    EditOpen(SecretKey),
    /// "Save" of an edit: only when the secret is still at the version that was shown.
    EditSave,
    /// "Reload the value" after a conflict.
    EditReload,
    /// "Make a new value" on its question.
    Rotate(SecretKey),
    /// "Delete" on its question.
    DeleteSecret,
    /// Takes the value off the screen.
    Hide,
}

/// What the window knows of the stores beyond what the library keeps.
#[derive(Clone, Debug)]
pub(crate) struct SecretsUi {
    /// The first look was made (the tab asks for it when it is opened).
    pub(crate) loaded: bool,
    /// What the last look found.
    pub(crate) view: Overview,
    /// What the token of a store may do, as far as this run has tested it.
    pub(crate) access: Vec<(String, Access)>,
    /// The kind of the store the form connects.
    pub(crate) kind: StoreKind,
    /// The scope of the secret the form makes.
    pub(crate) scope: ScopeKind,
    /// The value on the screen. It prints as `***`.
    pub(crate) shown: Option<Shown>,
    /// The version the secret has now, when an edit found that it changed.
    pub(crate) conflict: Option<u64>,
    /// A delete that is on its way: what the lists of the runners were.
    pub(crate) ticket: Option<DeleteTicket>,
    /// Counts the sign-outs. A value that was asked for before one is not shown after it.
    pub(crate) visit: u64,
}

impl Default for SecretsUi {
    fn default() -> SecretsUi {
        SecretsUi { loaded: false, view: Overview::default(), access: Vec::new(), kind: StoreKind::Libsql, scope: ScopeKind::Org, shown: None, conflict: None, ticket: None, visit: 0 }
    }
}

impl SecretsUi {
    /// What the token of the store may do, when it was tested in this run.
    pub(crate) fn access_of(&self, store: &str) -> Option<Access> {
        self.access.iter().find(|(name, _)| name == store).map(|(_, access)| *access)
    }

    fn set_access(&mut self, store: &str, access: Access) {
        match self.access.iter_mut().find(|(name, _)| name == store) {
            Some(entry) => entry.1 = access,
            None => self.access.push((store.to_string(), access)),
        }
    }
}

impl Ws {
    /// The caps of the library, for the texts that say them.
    pub(crate) fn secret_caps(&self) -> Caps {
        self.services.secrets.stores.caps()
    }
}

/// The tab asks for the first look when it is opened. A sample run never does it by itself.
pub(crate) fn due(ws: &Ws, _now: u64) -> Option<SecretsAct> {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open {
        return None;
    }
    // The first look probes the keyring: it waits until the person asked for the stores.
    if !ws.services.keys_ready() {
        return None;
    }
    let on_tab = ws.section == Section::Runners && ws.view() == View::Stores;
    (on_tab && !ws.secrets_ui.loaded).then_some(SecretsAct::Reload)
}

/// A sheet of this section was closed: the value is off the screen and every text is wiped.
pub(crate) fn closed(ws: &mut Ws) {
    ws.secrets_ui.shown = None;
    ws.secrets_ui.conflict = None;
    ws.drafts.secrets.wipe();
}

/// The person signed out: like [`closed`], and a value that is still on its way goes nowhere.
pub(crate) fn signed_out(ws: &mut Ws) {
    closed(ws);
    ws.secrets_ui.visit += 1;
}

/// The window locked by itself: like [`signed_out`], and the names that were typed stay.
pub(crate) fn locked(ws: &mut Ws) {
    ws.secrets_ui.shown = None;
    ws.secrets_ui.conflict = None;
    ws.drafts.secrets.wipe_secrets();
    ws.secrets_ui.visit += 1;
}

// ---- the work ----

/// One piece of work on a worker.
#[derive(Clone)]
pub(crate) struct Job {
    stores: Arc<dyn SecretStores>,
    check: Arc<dyn UserCheck>,
    keeper: Option<PathBuf>,
    visit: u64,
    call: Call,
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Refresh | Call::CheckStore(_) | Call::Reveal(..) => Kind::Looks,
            Call::Connect(_) | Call::Switch(_) | Call::DeleteStore(_) | Call::Put(..) | Call::MakeRandom(..) | Call::Rotate(_) | Call::Edit { .. } | Call::DeleteSecret(_) => Kind::Changes,
        }
    }
}

#[derive(Clone)]
enum Call {
    /// Looks at the stores.
    Refresh,
    Connect(ConnectInput),
    Switch(String),
    CheckStore(String),
    DeleteStore(String),
    /// Saves a typed value (the store is the active one, named here).
    Put(String, PutInput),
    /// Makes a random value for the secret of the form.
    MakeRandom(String, PutInput),
    Rotate(SecretKey),
    /// Asks the person, then reads the value.
    Reveal(SecretKey, CheckFor),
    Edit { key: SecretKey, expected: u64, value: Zeroizing<String> },
    DeleteSecret(SecretKey),
}

/// What the work found, and the stores as they stand after it (none when nothing changed).
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    /// The visit that asked ([`SecretsUi::visit`]).
    visit: u64,
    done: Done,
    overview: Option<Overview>,
}

#[derive(Clone, Debug)]
enum Done {
    Refreshed,
    Connected { name: String, result: Outcome<Access> },
    Switched { name: String, result: Outcome<()> },
    Checked { name: String, result: Outcome<Access> },
    StoreDeleted { name: String, result: Outcome<()> },
    Saved(Outcome<Saved>),
    Rotated(Outcome<(SecretKey, u64)>),
    Revealed { key: SecretKey, why: CheckFor, result: Outcome<Shown> },
    Edited { key: SecretKey, result: Outcome<Edited> },
    /// What the library said, as it said it: the lists of the runners are put back on an error.
    SecretDeleted(Result<u64, StoreError>),
}

/// Tells the AzCI of this computer that this program holds the keyring with the secrets of its jobs ([`azci::keeper`]).
fn note_keeper(root: Option<&Path>) {
    let (Some(root), Ok(program)) = (root, std::env::current_exe()) else { return };
    if let Err(why) = azci::keeper::note(root, &program) {
        eprintln!("[workspace] the note for azci: {why}");
    }
}

/// A library built for tests reads its switches (`AZ_KEYRING=file`) when azul creates an app, and a program without a window creates
/// none. The library of a release has no such switches: there this does nothing but look for the variable.
fn read_test_switches() {
    if std::env::var_os("AZ_KEYRING").is_some() {
        use azul::prelude::{App, AppConfig, RefAny};
        // kept: nothing is gained by taking it apart again
        std::mem::forget(App::create(RefAny::new(0u8), AppConfig::create()));
    }
}

/// Why a job on `runner` does not get the secret `name`; `None`: it does. `rights` is what azci knows of the machines. In a network its
/// signed settings decide, and a machine outside it gets nothing. In no network nobody can say so for a machine: then no other one gets a
/// secret of a computer that has a workspace in `dir`. What cannot be read refuses, and the file stays where it is for the window to
/// find. A job on this computer is asked by azci itself.
fn refusal(rights: &dyn Fn(&str) -> Result<Standing, Refusal>, dir: &Path, runner: &str, name: &str) -> Option<String> {
    if runner == secrets_flow::LOCAL_RUNNER {
        return None;
    }
    match rights(runner) {
        Ok(standing @ (Standing::Member(_) | Standing::Stranger)) => standing.may_see(name).err().map(|why| format!("{runner}: {why}")),
        Ok(Standing::NoNetwork) => match azworkspace_core::admin_model::look(dir, &azworkspace_core::limits::Limits::default()) {
            Ok(workspace) if workspace == azworkspace_core::admin_model::Workspace::default() && matches!(azworkspace_core::team_file::load(dir), Ok(None)) => None,
            Ok(_) => Some(format!("this computer is in no network of runners, so {runner} does not get the secret {name}")),
            Err(why) => Some(format!("the workspace cannot be read, so {runner} gets no secret. Open AzWorkspace: {why}")),
        },
        Err(why) => Some(format!("the settings of the machines cannot be read, so {runner} gets no secret: {why}")),
    }
}

/// `AzWorkspace ci-secrets`: the secrets of a job for the AzCI that asks on stdin, without a window. The keyring is opened by the
/// person's own command (`azci run --secret`) and never shows a dialog, as in AzCI.
pub(crate) fn answer_azci() -> i32 {
    read_test_switches();
    let keyring = AppKeyrings::opened_in(azworkspace_core::secret_stores_library::KEYRING_SERVICE, "a job of AzCI").background();
    let answered = azci::nodehome::node_dir().and_then(|root| {
        // the workspace is in the folder above the node folder (`Ws::open`)
        let dir = root.parent().ok_or("the node folder of azci has no folder above it")?.to_path_buf();
        let refused = |runner: &str, name: &str| refusal(&azci::rights::of_machine, &dir, runner, name);
        azci::keeper::serve(&root, Box::new(StorageKeyring::new(keyring)), &refused, std::io::stdin().lock(), std::io::stdout().lock())
    });
    match answered {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("{}{why}", azci::keeper::SAYS);
            1
        }
    }
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job, limits: &azworkspace_core::limits::Limits) -> Answer {
    let (stores, check) = (job.stores.as_ref(), job.check.as_ref());
    let (done, changed) = match job.call {
        Call::Refresh => (Done::Refreshed, true),
        Call::Connect(input) => (Done::Connected { name: input.name.trim().to_string(), result: secrets_flow::connect(stores, &input, limits) }, true),
        Call::Switch(name) => {
            let result = secrets_flow::switch(stores, &name);
            (Done::Switched { name, result }, true)
        }
        Call::CheckStore(name) => {
            let result = secrets_flow::check_store(stores, &name);
            (Done::Checked { name, result }, false)
        }
        Call::DeleteStore(name) => {
            let result = secrets_flow::delete_store(stores, &name);
            (Done::StoreDeleted { name, result }, true)
        }
        Call::Put(store, input) => (Done::Saved(secrets_flow::put(stores, &store, &input)), true),
        Call::MakeRandom(store, input) => (Done::Saved(secrets_flow::rotate(stores, &store, &input)), true),
        Call::Rotate(key) => {
            let result = secrets_flow::rotate_key(stores, &key).map(|version| (key, version));
            (Done::Rotated(result), true)
        }
        Call::Reveal(key, why) => {
            let result = secrets_flow::reveal(stores, check, &key, why);
            (Done::Revealed { key, why, result }, false)
        }
        Call::Edit { key, expected, value } => {
            let result = secrets_flow::edit(stores, &key, expected, &value);
            (Done::Edited { key, result }, true)
        }
        Call::DeleteSecret(key) => (Done::SecretDeleted(stores.delete_secret(&key)), true),
    };
    if changed {
        note_keeper(job.keeper.as_deref());
    }
    Answer { visit: job.visit, done, overview: changed.then(|| secrets_flow::overview(stores)) }
}

fn start(ws: &mut Ws, busy: &str, call: Call, out: &mut Vec<Effect>) {
    let check = ws.services.secrets.check.clone();
    start_asked(ws, busy, check, call, out);
}

/// Starts work that asks the person through `check`.
fn start_asked(ws: &mut Ws, busy: &str, check: Arc<dyn UserCheck>, call: Call, out: &mut Vec<Effect>) {
    let job = Job { stores: ws.services.secrets.stores.clone(), check, keeper: ws.services.secrets.keeper.clone(), visit: ws.secrets_ui.visit, call };
    work(ws, busy, WsJob::Secrets(Box::new(job)), out);
}

// ---- the buttons ----

/// Whether the person who acts may change stores and secrets and see a value. When not, the
/// words say so and nothing else happens.
fn allowed(ws: &mut Ws) -> bool {
    match ws.workspace.may_manage_secrets(&ws.actor()) {
        Ok(()) => true,
        Err(words) => {
            ws.notice = Some(words);
            false
        }
    }
}

/// The active store; when there is none to write to, the words that say why.
fn active_store(ws: &mut Ws) -> Option<String> {
    let active = ws.secrets_ui.view.active.clone();
    if active.is_empty() {
        ws.notice = Some(ws.secrets_ui.view.keyring.clone().unwrap_or_else(|| Words::new("azworkspace-kept-not-loaded")));
        return None;
    }
    Some(active)
}

fn open_sheet(ws: &mut Ws, sheet: SecretSheet) {
    ws.drafts.secrets.wipe();
    ws.secrets_ui.shown = None;
    ws.secrets_ui.conflict = None;
    ws.secrets_ui.kind = StoreKind::Libsql;
    ws.secrets_ui.scope = ScopeKind::Org;
    ws.field = Field::None;
    ws.notice = None;
    ws.sheet = Sheet::Secrets(sheet);
}

/// The form of a new secret as a input.
fn put_input(ws: &Ws) -> PutInput {
    let drafts = &ws.drafts.secrets;
    PutInput { name: drafts.name.clone(), kind: ws.secrets_ui.scope, target: drafts.target.clone(), value: Zeroizing::new(drafts.value.clone()) }
}

/// What the buttons of the stores and the kept secrets do.
pub(crate) fn reduce(ws: &mut Ws, act: SecretsAct, out: &mut Vec<Effect>) {
    match act {
        SecretsAct::Reload => {
            ws.notice = None;
            start(ws, "azworkspace-busy-store-look", Call::Refresh, out);
        }
        SecretsAct::Sheet(sheet) => {
            if allowed(ws) {
                open_sheet(ws, sheet);
            }
        }
        SecretsAct::AskDelete(key) => {
            if allowed(ws) {
                let plan = secrets_flow::plan_delete(&ws.secrets_ui.view.secrets, &key);
                open_sheet(ws, SecretSheet::DeleteSecret(plan));
            }
        }
        SecretsAct::PickKind(kind) => ws.secrets_ui.kind = kind,
        SecretsAct::PickScope(kind) => {
            ws.secrets_ui.scope = kind;
            secrets_flow::wipe(&mut ws.drafts.secrets.target);
        }
        SecretsAct::PickTarget(text) => ws.drafts.secrets.set(SecretField::Target, &text),
        SecretsAct::Connect => {
            if !allowed(ws) {
                return;
            }
            let drafts = &ws.drafts.secrets;
            let input = ConnectInput { name: drafts.store_name.clone(), kind: ws.secrets_ui.kind, address: drafts.store_address.clone(), token: Zeroizing::new(drafts.store_token.clone()) };
            ws.notice = None;
            start(ws, "azworkspace-busy-store-connect", Call::Connect(input), out);
        }
        SecretsAct::Switch(name) => {
            if allowed(ws) {
                ws.notice = None;
                start(ws, "azworkspace-busy-store-work", Call::Switch(name), out);
            }
        }
        SecretsAct::CheckStore(name) => {
            if allowed(ws) {
                ws.notice = None;
                start(ws, "azworkspace-busy-store-connect", Call::CheckStore(name), out);
            }
        }
        SecretsAct::DeleteStore(name) => {
            if allowed(ws) {
                ws.notice = None;
                start(ws, "azworkspace-busy-store-work", Call::DeleteStore(name), out);
            }
        }
        SecretsAct::Save | SecretsAct::MakeRandom => {
            if !allowed(ws) {
                return;
            }
            let Some(store) = active_store(ws) else { return };
            let input = put_input(ws);
            ws.notice = None;
            let call = if act == SecretsAct::Save { Call::Put(store, input) } else { Call::MakeRandom(store, input) };
            start(ws, "azworkspace-busy-kept-work", call, out);
        }
        SecretsAct::Show(key) => reveal(ws, key, CheckFor::Show, out),
        SecretsAct::EditOpen(key) => {
            if ws.services.secrets.check.can_ask() {
                reveal(ws, key, CheckFor::Edit, out);
            } else {
                edit_blind(ws, &key);
            }
        }
        SecretsAct::EditReload => {
            let Some((key, version)) = ws.secrets_ui.shown.as_ref().map(|s| (s.key.clone(), s.version)) else { return };
            match ws.secrets_ui.conflict {
                // nobody shows the old value here: the next save replaces what is there now
                Some(current) if !ws.services.secrets.check.can_ask() => {
                    ws.secrets_ui.shown = Some(blind(key, current));
                    ws.secrets_ui.conflict = None;
                    ws.notice = Some(Words::new("azworkspace-kept-edit-blind-reload").arg("version", current));
                }
                _ if !ws.services.secrets.check.can_ask() => ws.notice = Some(Words::new("azworkspace-kept-edit-blind-same").arg("version", version)),
                _ => reveal(ws, key, CheckFor::Edit, out),
            }
        }
        SecretsAct::EditSave => {
            if !allowed(ws) {
                return;
            }
            let Some((key, expected)) = ws.secrets_ui.shown.as_ref().map(|s| (s.key.clone(), s.version)) else { return };
            let value = Zeroizing::new(ws.drafts.secrets.new_value.clone());
            ws.notice = None;
            start(ws, "azworkspace-busy-kept-work", Call::Edit { key, expected, value }, out);
        }
        SecretsAct::Rotate(key) => {
            if allowed(ws) {
                ws.notice = None;
                start(ws, "azworkspace-busy-kept-work", Call::Rotate(key), out);
            }
        }
        SecretsAct::DeleteSecret => delete_secret(ws, out),
        SecretsAct::Hide => {
            ws.close_sheet();
        }
    }
}

/// An edit that starts without the old value: the check cannot be asked here, so nothing is shown.
/// The save is still made against the version of the list.
fn blind(key: SecretKey, version: u64) -> Shown {
    Shown { key, version, value: Zeroizing::new(String::new()) }
}

fn edit_blind(ws: &mut Ws, key: &SecretKey) {
    if !allowed(ws) {
        return;
    }
    let listed = ws.secrets_ui.view.secrets.iter().find(|info| info.name == key.name && info.scope == key.scope).map(|info| info.version);
    match listed {
        Some(version) => {
            secrets_flow::wipe(&mut ws.drafts.secrets.new_value);
            ws.secrets_ui.shown = Some(blind(key.clone(), version));
            ws.secrets_ui.conflict = None;
            ws.sheet = Sheet::Secrets(SecretSheet::Edit);
        }
        None => ws.notice = Some(StoreError::NotFound.words()),
    }
}

fn reveal(ws: &mut Ws, key: SecretKey, why: CheckFor, out: &mut Vec<Effect>) {
    if allowed(ws) {
        ws.notice = None;
        let check: Arc<dyn UserCheck> = match &ws.services.secrets.system {
            // a sample run: its person answers without a dialog
            None => ws.services.secrets.check.clone(),
            Some(system) => match SystemCheck::begin(system) {
                Begun::Asked(asked) => Arc::new(asked),
                Begun::StillOpen => {
                    ws.notice = Some(Words::new("azworkspace-kept-check-open"));
                    return;
                }
            },
        };
        if ws.services.secrets.system.is_some() {
            out.push(Effect::AskPerson(why.words(&key.name)));
        }
        start_asked(ws, "azworkspace-busy-kept-ask", check, Call::Reveal(key, why), out);
    }
}

/// "Delete" on its question: the name leaves the lists of the runners, then the library deletes.
fn delete_secret(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Sheet::Secrets(SecretSheet::DeleteSecret(plan)) = ws.sheet.clone() else { return };
    if ws.secrets_ui.ticket.is_some() {
        return;
    }
    let actor = ws.actor();
    let c = RunnersCtx { actor: &actor, limits: &ws.limits };
    match secrets_flow::begin_delete(&mut ws.workspace, &c, &plan) {
        Ok(ticket) => {
            ws.secrets_ui.ticket = Some(ticket);
            ws.notice = None;
            start(ws, "azworkspace-busy-kept-work", Call::DeleteSecret(plan.key), out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

// ---- the answers ----

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let Answer { visit, done, overview } = answer;
    if let Some(found) = overview {
        ws.secrets_ui.view = found;
    }
    ws.secrets_ui.loaded = true;
    match done {
        Done::Refreshed => Next::default(),
        Done::Connected { name, result } => {
            match result {
                Ok(access) => {
                    ws.secrets_ui.set_access(&name, access);
                    ws.close_sheet();
                    let key = if access == Access::ReadOnly { "azworkspace-store-connected-ro" } else { "azworkspace-store-connected-rw" };
                    ws.notice = Some(Words::new(key).arg("name", &name));
                }
                Err(words) => {
                    // a token the store would not take is not kept: the field is cleared with the refusal
                    if matches!(words.key.as_str(), "azworkspace-store-err-account-token" | "azworkspace-store-err-token-rejected") {
                        secrets_flow::wipe(&mut ws.drafts.secrets.store_token);
                    }
                    ws.notice = Some(words);
                }
            }
            Next::default()
        }
        Done::Switched { name, result } => {
            ws.notice = Some(match result {
                Ok(()) => Words::new("azworkspace-store-switched").arg("name", name),
                Err(words) => words,
            });
            Next::default()
        }
        Done::Checked { name, result } => {
            ws.notice = Some(match result {
                Ok(access) => {
                    ws.secrets_ui.set_access(&name, access);
                    Words::new(if access == Access::ReadOnly { "azworkspace-store-tested-ro" } else { "azworkspace-store-tested-rw" }).arg("name", name)
                }
                Err(words) => words,
            });
            Next::default()
        }
        Done::StoreDeleted { name, result } => {
            match result {
                Ok(()) => {
                    ws.secrets_ui.access.retain(|(store, _)| *store != name);
                    ws.close_sheet();
                    ws.notice = Some(Words::new("azworkspace-store-deleted").arg("name", name));
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        Done::Saved(result) => saved(ws, result),
        Done::Rotated(result) => {
            match result {
                Ok((key, version)) => {
                    ws.close_sheet();
                    ws.notice = Some(Words::new("azworkspace-kept-rotated").arg("name", key.name).arg("version", version));
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        // somebody signed out while the value was on its way: whoever is here now did not ask for it
        Done::Revealed { .. } if visit != ws.secrets_ui.visit => Next::default(),
        Done::Revealed { key, why, result } => {
            match result {
                Ok(shown) => {
                    let same = ws.secrets_ui.shown.as_ref().is_some_and(|before| before.key == shown.key);
                    if !same || why == CheckFor::Show {
                        secrets_flow::wipe(&mut ws.drafts.secrets.new_value);
                    }
                    ws.secrets_ui.shown = Some(shown);
                    ws.secrets_ui.conflict = None;
                    ws.notice = None;
                    ws.sheet = Sheet::Secrets(if why == CheckFor::Show { SecretSheet::Shown } else { SecretSheet::Edit });
                }
                // the first answer of a computer that cannot ask: the edit goes on without the old value
                Err(_) if why == CheckFor::Edit && !ws.services.secrets.check.can_ask() => edit_blind(ws, &key),
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        Done::Edited { key, result } => {
            match result {
                Ok(Edited::Saved { version }) => {
                    ws.close_sheet();
                    ws.notice = Some(Words::new("azworkspace-kept-edited").arg("name", key.name).arg("version", version));
                }
                Ok(Edited::Conflict { current }) => {
                    ws.secrets_ui.conflict = Some(current);
                    ws.notice = Some(StoreError::Conflict { current }.words());
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        Done::SecretDeleted(result) => deleted(ws, result),
    }
}

/// A secret was saved or made: its name is put into the lists of the runners, where a runner may
/// be allowed to see it.
fn saved(ws: &mut Ws, result: Outcome<Saved>) -> Next {
    let saved = match result {
        Ok(saved) => saved,
        Err(words) => {
            ws.notice = Some(words);
            return Next::default();
        }
    };
    ws.close_sheet();
    let actor = ws.actor();
    let c = RunnersCtx { actor: &actor, limits: &ws.limits };
    let linked = ws.workspace.link_secret_name(&c, &saved.key.name);
    ws.notice = Some(Words::new("azworkspace-kept-saved").arg("name", &saved.key.name).arg("version", saved.version));
    match linked {
        Ok(added) => Next { save: added, ..Next::default() },
        Err(words) => {
            // the secret is kept; only its name could not go into the list of the runners
            ws.notice = Some(words);
            Next::default()
        }
    }
}

/// The library answered the delete: the lists of the runners stay as they are, or come back.
fn deleted(ws: &mut Ws, result: Result<u64, StoreError>) -> Next {
    let Some(ticket) = ws.secrets_ui.ticket.take() else { return Next::default() };
    match secrets_flow::finish_delete(&mut ws.workspace, ticket, result) {
        Ok(Deleted { key, versions }) => {
            ws.close_sheet();
            ws.notice = Some(Words::new("azworkspace-kept-deleted").arg("name", key.name).arg("versions", versions));
            Next { save: true, ..Next::default() }
        }
        Err(words) => {
            ws.notice = Some(words);
            Next::default()
        }
    }
}

/// What the state op shows of this section.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    state["stores"] = serde_json::json!({
        "loaded": ws.secrets_ui.loaded,
        "keyring": ws.secrets_ui.view.keyring.as_ref().map(|w| w.key.clone()),
        "problem": ws.secrets_ui.view.problem.as_ref().map(|w| w.key.clone()),
        "names": ws.secrets_ui.view.stores.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
        "active": ws.secrets_ui.view.active,
        "kept": ws.secrets_ui.view.secrets.iter().map(|s| format!("{} {} v{}", s.name, s.scope.id(), s.version)).collect::<Vec<_>>(),
        "shown": ws.secrets_ui.shown.is_some(),
        "conflict": ws.secrets_ui.conflict,
        "ticket": ws.secrets_ui.ticket.is_some(),
    });
}

#[cfg(test)]
#[path = "ws_secrets_test.rs"]
mod ws_secrets_test;

#[cfg(test)]
#[path = "ws_secrets_job_test.rs"]
mod ws_secrets_job_test;
