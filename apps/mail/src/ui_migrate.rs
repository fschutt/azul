//! File > Info > Move Mail (beta): the page for [`crate::migrate`], the copy of an old account's mail into a new one.
//!
//! Both accounts are accounts of the list (the old one is added like any other). The page picks them, starts the copy on
//! a Thread of its own and shows how far it is; Stop ends it after the batch in progress, and the next start goes on
//! where it ended (the journal of the new account's folder). While it runs, Send / Receive waits: the copy reads and
//! writes the same local folders.
//!
//! The method is a setting (`migration_method`, File > Options > Mail): Pull is the default and the only one that needs
//! nothing at the old provider. The IMAP copy runs the same engine. The forwarding methods need an OAuth app of ours at
//! the provider: the page says so and starts nothing for them.

use azul::{
    callbacks::{ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    option::OptionThreadSendMsg,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{DropDown, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    backstage::{command_button, note, page as backstage_page},
    help::with_help,
    l10n::{self, t, t_args, Arg},
};

use crate::{
    account::{self, Account, Protocol, Secret},
    ids,
    migrate::{self, Method, Provider},
    sources,
    store::{DriveFolder, MailStore},
    ui_backstage, with_app, KeyringCall, KeyringOp, MailApp, SyncState,
};

/// What the copy is doing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Run {
    /// Nothing started.
    Idle,
    /// The system keyring is read for the passwords of the two accounts.
    Waiting,
    /// The Thread copies: `folder` is the one it is at (empty while it connects), `done` the messages of it so far.
    Running {
        thread: ThreadId,
        folder: String,
        done: u64,
    },
    /// Stop was pressed: the Thread ends after its batch.
    Stopping { thread: ThreadId },
    /// The last run is over: what it did, and the messages that could not be moved.
    Ended { text: String, notes: Vec<String> },
}

/// The page's state: which accounts, and the run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Page {
    /// The id of the old account.
    pub(crate) from: String,
    /// The id of the new account.
    pub(crate) to: String,
    pub(crate) run: Run,
}

impl Page {
    pub(crate) fn new() -> Page {
        Page {
            from: String::new(),
            to: String::new(),
            run: Run::Idle,
        }
    }

    /// A run is going or about to go: the accounts' folders are the copy's.
    pub(crate) fn busy(&self) -> bool {
        matches!(self.run, Run::Waiting | Run::Running { .. } | Run::Stopping { .. })
    }
}

/// The accounts mail can be moved from: every one that is no Azlin drive (its mail is files in a drive, not a server's).
pub(crate) fn old_accounts(accounts: &[Account]) -> Vec<&Account> {
    accounts.iter().filter(|a| !a.is_azlin()).collect()
}

/// The accounts mail can be moved into: the ones whose server takes a message filed (IMAP and JMAP). A POP3 server
/// takes none.
pub(crate) fn new_accounts(accounts: &[Account]) -> Vec<&Account> {
    accounts
        .iter()
        .filter(|a| !a.is_azlin() && !matches!(a.protocol, Protocol::Pop3 { .. }))
        .collect()
}

/// Whether two different accounts can be chosen.
pub(crate) fn can_choose(accounts: &[Account]) -> bool {
    let olds = old_accounts(accounts);
    new_accounts(accounts).iter().any(|n| olds.iter().any(|o| o.id != n.id))
}

/// `page`'s accounts, kept when they are still in the list, else the first ones that make a pair.
pub(crate) fn settle(page: &mut Page, accounts: &[Account]) {
    let olds = old_accounts(accounts);
    let news = new_accounts(accounts);
    if !news.iter().any(|a| a.id == page.to) {
        page.to = news.first().map(|a| a.id.clone()).unwrap_or_default();
    }
    if !olds.iter().any(|a| a.id == page.from && a.id != page.to) {
        page.from = olds
            .iter()
            .find(|a| a.id != page.to)
            .map(|a| a.id.clone())
            .unwrap_or_default();
    }
}

/// Opens the page (the run in progress, if any, stays).
pub(crate) fn open(s: &mut MailApp) {
    let page = s.migration.get_or_insert_with(Page::new);
    settle(page, &s.accounts);
    s.editor = None;
    s.backstage = Some(ui_backstage::PAGE_MIGRATE);
}

/// Whether a copy is going, or about to go: Send / Receive waits ([`crate::start_sync_for`]).
pub(crate) fn busy(s: &MailApp) -> bool {
    s.migration.as_ref().is_some_and(Page::busy)
}

// ==== The page ====

/// The page's content.
pub(crate) fn page(s: &MailApp, app: &RefAny) -> Dom {
    let mut children = vec![note("azmail-migrate-intro")];
    let method = s.migration_method;
    let line = note(&t_args(
        "azmail-migrate-method",
        &[("method", Arg::from(t(&format!("azmail-migrate-choice-{}", method.word()))))],
    ));
    if startable(method) {
        children.push(with_help(line, "azmail-migrate-pull-what"));
    } else {
        children.push(line);
        children.push(note("azmail-migrate-unfinished"));
    }
    if let Some(provider) = method.needs_app() {
        children.extend(app_rows(s, app, provider));
    }
    let Some(state) = s.migration.as_ref().filter(|_| can_choose(&s.accounts)) else {
        children.push(note("azmail-migrate-need-two"));
        return backstage_page("azmail-migrate-title", children);
    };
    let olds = old_accounts(&s.accounts);
    let news = new_accounts(&s.accounts);
    children.push(label_row("azmail-migrate-from", picker(&olds, &state.from, app, ids::MIGRATE_FROM, "azmail-migrate-from", on_from)));
    children.push(label_row("azmail-migrate-to", picker(&news, &state.to, app, ids::MIGRATE_TO, "azmail-migrate-to", on_to)));
    match &state.run {
        Run::Idle => {}
        Run::Waiting => children.push(note("azmail-migrate-waiting-key")),
        Run::Running { folder, .. } if folder.is_empty() => children.push(note("azmail-migrate-connecting")),
        Run::Running { folder, done, .. } => children.push(note(&t_args(
            "azmail-migrate-running",
            &[("folder", Arg::from(folder.as_str())), ("done", Arg::from(*done))],
        ))),
        Run::Stopping { .. } => children.push(note("azmail-migrate-stopping")),
        Run::Ended { text, notes } => {
            children.push(note(text));
            for line in notes {
                children.push(note(line));
            }
        }
    }
    let button = match &state.run {
        Run::Running { .. } => Some(command_button(
            "azmail-migrate-stop",
            "stop",
            ids::MIGRATE_STOP,
            app.clone(),
            on_stop as ButtonOnClickCallbackType,
        )),
        _ if startable(method) && !state.busy() => Some(command_button(
            "azmail-migrate-start",
            "play_arrow",
            ids::MIGRATE_START,
            app.clone(),
            on_start as ButtonOnClickCallbackType,
        )),
        _ => None,
    };
    if let Some(button) = button {
        children.push(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; margin-top: 8px;")
                .with_child(button),
        );
    }
    backstage_page("azmail-migrate-title", children)
}

/// The OAuth app of `provider`: the ID there is, why the team's cannot be used, and a field for one's own.
fn app_rows(s: &MailApp, app: &RefAny, provider: Provider) -> Vec<Dom> {
    let (found, problem) = migrate::app_among(provider, &s.app_folders(), &s.app_ids);
    let name = Arg::from(provider.name());
    let mut rows = vec![note(&match &found {
        Some(app) => t_args(
            "azmail-app-id-is",
            &[("provider", name), ("id", Arg::from(app.client_id.as_str()))],
        ),
        None => t_args("azmail-app-id-missing", &[("provider", name)]),
    })];
    if let Some(why) = problem {
        rows.push(note(&t_args("azmail-app-id-problem", &[("why", Arg::from(why))])));
    }
    let typed = s.app_ids.clone().slot(provider).clone().unwrap_or_default();
    rows.push(label_row(
        "azmail-app-id-own",
        TextInput::create()
            .with_text(typed.as_str())
            .with_on_text_input(
                RefAny::new(AppIdRef {
                    app: app.clone(),
                    provider,
                }),
                on_app_id as TextInputOnTextInputCallbackType,
            )
            .dom()
            .with_id(ids::MIGRATE_APP_ID),
    ));
    // The app IDs of a team lie in its drive in a bucket.
    let teams: Vec<&Account> = s.accounts.iter().filter(|account| account.is_azlin() && !account.is_on_servers()).collect();
    for (index, account) in teams.iter().enumerate() {
        let waiting = s.apps_for_team.iter().find(|app| app.account == account.id && app.provider == provider && app.id == typed);
        let there = waiting.and_then(|app| app.there.as_deref());
        if let Some(id) = there {
            rows.push(note(&t_args("azmail-app-id-other", &[("provider", Arg::from(provider.name())), ("id", Arg::from(id))])));
        }
        if waiting.is_some_and(migrate::ForTeam::goes) {
            rows.push(note("azmail-app-id-waits"));
        }
        let words = match there {
            Some(_) => t("azmail-app-id-replace"),
            None if teams.len() > 1 => t_args("azmail-app-id-share-of", &[("account", Arg::from(account.email.as_str()))]),
            None => t("azmail-app-id-share"),
        };
        let id = if index == 0 { ids::MIGRATE_APP_TEAM } else { AzString::from(format!("{}_{index}", ids::MIGRATE_APP_TEAM.as_str())) };
        rows.push(
            Dom::create_div().with_css("display: flex; flex-direction: row; margin-bottom: 8px;").with_child(command_button(
                &words,
                "group",
                id,
                RefAny::new(TeamAppRef { app: app.clone(), provider, account: account.id.clone() }),
                on_share_app as ButtonOnClickCallbackType,
            )),
        );
    }
    rows
}

/// Which drive a "Use for the whole team" is about.
struct TeamAppRef {
    app: RefAny,
    provider: Provider,
    account: String,
}

/// "Use for the whole team": the typed ID goes into the drive of the account with a Send / Receive of it. When the drive has
/// another one, the same button says "Replace".
extern "C" fn on_share_app(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, provider, account)) = data.downcast_ref::<TeamAppRef>().map(|r| (r.app.clone(), r.provider, r.account.clone())) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    with_app(&mut app, |s, _| {
        let typed = s.app_ids.slot(provider).clone().unwrap_or_default();
        if let Err(why) = migrate::app_file(provider, &typed) {
            s.notice = t_args("azmail-app-id-not-shared", &[("why", Arg::from(why))]);
            return;
        }
        migrate::give(&mut s.apps_for_team, &account, provider, &typed);
        crate::start_sync_for(s, &mut info, handle, &account);
    });
    Update::RefreshDom
}

/// Whose app ID a field is for.
struct AppIdRef {
    app: RefAny,
    provider: Provider,
}

/// The settings key of a pasted app ID.
fn set_app_id(provider: Provider) -> String {
    format!("app_id_{}", provider.word())
}

/// The app IDs the settings hold.
pub(crate) fn app_ids_setting(settings: &azul_appkit::AppSettings) -> migrate::AppIds {
    let of = |provider: Provider| settings.get(&set_app_id(provider)).map(str::to_string);
    migrate::AppIds {
        google: of(Provider::Google),
        microsoft: of(Provider::Microsoft),
    }
}

extern "C" fn on_app_id(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let target = data.downcast_ref::<AppIdRef>().map(|r| (r.app.clone(), r.provider));
    if let Some((mut app, provider)) = target {
        let id = state.get_text().as_str().trim().to_string();
        with_app(&mut app, |s, _| {
            azul_appkit::ui::set_value(&s.kit, &mut info, &set_app_id(provider), &id);
            *s.app_ids.slot(provider) = Some(id);
        });
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// The methods the page can start: the copy runs for Pull and for the IMAP copy.
pub(crate) fn startable(method: Method) -> bool {
    matches!(method, Method::Pull | Method::ImapCopy)
}

/// A line of text over a control.
fn label_row(text: &str, control: Dom) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-bottom: 8px; max-width: 420px;")
        .with_child(note(text))
        .with_child(control)
}

/// A drop-down of `accounts` with `selected` (an id) chosen.
fn picker(
    accounts: &[&Account],
    selected: &str,
    app: &RefAny,
    id: AzString,
    name: &str,
    callback: DropDownOnChoiceChangeCallbackType,
) -> Dom {
    let names: Vec<AzString> = accounts.iter().map(|a| AzString::from(a.sender())).collect();
    DropDown::create(StringVec::from_vec(names))
        .with_selected(accounts.iter().position(|a| a.id == selected).unwrap_or(0))
        .with_accessibility_name(l10n::label(name))
        .with_on_choice_change(app.clone(), callback)
        .dom()
        .with_id(id)
}

extern "C" fn on_from(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        let id = old_accounts(&s.accounts).get(index).map(|a| a.id.clone());
        if let (Some(id), Some(page)) = (id, s.migration.as_mut()) {
            if !page.busy() {
                page.from = id;
                settle(page, &s.accounts);
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_to(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        let id = new_accounts(&s.accounts).get(index).map(|a| a.id.clone());
        if let (Some(id), Some(page)) = (id, s.migration.as_mut()) {
            if !page.busy() {
                page.to = id;
                settle(page, &s.accounts);
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        start(s, &mut info, app);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_stop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, _| {
        if let Some(page) = s.migration.as_mut() {
            if let Run::Running { thread, .. } = page.run {
                info.stop_thread(thread);
                page.run = Run::Stopping { thread };
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

// ==== Starting ====

/// The secret of `id` in memory (typed this run, read from the keyring before, or the headless test password).
fn secret_of(s: &MailApp, id: &str) -> Option<Secret> {
    s.secrets.get(id).cloned().or_else(crate::test_secret)
}

/// Start moving: the accounts' passwords first (the keyring is asked for the ones this run does not have), then the Thread.
pub(crate) fn start(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    if !startable(s.migration_method) {
        return;
    }
    let sync_running = matches!(s.sync, SyncState::Running { .. });
    let Some(page) = s.migration.as_mut() else {
        return;
    };
    if page.busy() {
        return;
    }
    if sync_running {
        page.run = Run::Ended {
            text: t("azmail-migrate-wait-for-sync"),
            notes: Vec::new(),
        };
        return;
    }
    if page.from.is_empty() || page.from == page.to {
        page.run = Run::Ended {
            text: t("azmail-migrate-same"),
            notes: Vec::new(),
        };
        return;
    }
    let (from, to) = (page.from.clone(), page.to.clone());
    let missing: Vec<Account> = [&from, &to]
        .into_iter()
        .filter(|id| secret_of(s, id).is_none())
        .filter_map(|id| s.accounts.iter().find(|a| &a.id == id).cloned())
        .collect();
    if missing.is_empty() {
        launch(s, info, app);
        return;
    }
    if let Some(page) = s.migration.as_mut() {
        page.run = Run::Waiting;
    }
    for account in missing {
        crate::ask_keyring(
            s,
            info,
            &app,
            KeyringCall {
                op: KeyringOp::GetMigrate {
                    account: account.id.clone(),
                },
                key: account::secret_keyring_key(&account),
                secret: None,
            },
        );
    }
}

/// The keyring gave the password of an account (it is in `MailApp::secrets` now): the copy starts when both are there.
pub(crate) fn key_arrived(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let ready = match s.migration.as_ref() {
        Some(page) if page.run == Run::Waiting => {
            secret_of(s, &page.from).is_some() && secret_of(s, &page.to).is_some()
        }
        _ => false,
    };
    if ready {
        launch(s, info, app);
    }
}

/// The keyring has no password of `account`: the run ends with that said.
pub(crate) fn key_missing(s: &mut MailApp, account: &str, outcome: &str) {
    let name = s
        .accounts
        .iter()
        .find(|a| a.id == account)
        .map_or_else(|| account.to_string(), Account::sender);
    if let Some(page) = s.migration.as_mut().filter(|p| p.run == Run::Waiting) {
        page.run = Run::Ended {
            text: t_args(
                "azmail-migrate-no-key",
                &[("account", Arg::from(name)), ("outcome", Arg::from(outcome))],
            ),
            notes: Vec::new(),
        };
    }
}

/// What the Thread starts with.
#[derive(Clone)]
struct MigrateInit {
    thread: ThreadId,
    old: Account,
    old_secret: Secret,
    old_root: DriveFolder,
    new: Account,
    new_secret: Secret,
    new_root: DriveFolder,
    extra_ca: Option<std::path::PathBuf>,
}

/// Starts the Thread (both passwords are in memory).
fn launch(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let Some((from, to)) = s.migration.as_ref().map(|p| (p.from.clone(), p.to.clone())) else {
        return;
    };
    let find = |id: &str| s.accounts.iter().find(|a| a.id == id).cloned();
    let (Some(old), Some(new)) = (find(&from), find(&to)) else {
        return;
    };
    let (Some(old_secret), Some(new_secret)) = (secret_of(s, &old.id), secret_of(s, &new.id)) else {
        return;
    };
    let thread = ThreadId::unique();
    let init = MigrateInit {
        thread,
        old_root: account::mail_root(&s.root, &old),
        new_root: account::mail_root(&s.root, &new),
        old,
        old_secret,
        new,
        new_secret,
        extra_ca: crate::test_ca(),
    };
    if let Some(page) = s.migration.as_mut() {
        page.run = Run::Running {
            thread,
            folder: String::new(),
            done: 0,
        };
    }
    println!("AZMAIL_MIGRATE_START {} {}", init.old.id, init.new.id);
    info.add_thread(thread, Thread::create(RefAny::new(init), app, migrate_thread));
}

// ==== The Thread ====

/// Why the copy did not run to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The old account could not be opened.
    Old(String),
    /// The new account could not be opened.
    New(String),
    /// A server refused a command the copy cannot do without.
    Copy(String),
    /// The Thread panicked.
    Crashed,
}

/// What the Thread reports.
#[derive(Clone)]
enum Event {
    Progress { folder: String, done: u64 },
    /// The copy is over: its report, and whether Stop ended it early.
    Finished(Result<(migrate::Report, bool), Failure>),
}

struct Message {
    thread: ThreadId,
    event: Event,
}

fn post(sender: &mut ThreadSender, thread: ThreadId, event: Event) -> bool {
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
        refany: RefAny::new(Message { thread, event }),
        callback: WriteBackCallback {
            cb: on_event,
            ctx: OptionRefAny::None,
        },
    }))
}

/// Copies: opens both accounts, then [`migrate::copy_all`]. The connections block here, never in a callback.
extern "C" fn migrate_thread(mut init: RefAny, mut sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some(job) = init.downcast_ref::<MigrateInit>().map(|job| MigrateInit::clone(&job)) else {
        return;
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&job, &mut sender, &mut receiver)))
        .unwrap_or(Err(Failure::Crashed));
    post(&mut sender, job.thread, Event::Finished(outcome));
}

fn run(
    job: &MigrateInit,
    sender: &mut ThreadSender,
    receiver: &mut ThreadReceiver,
) -> Result<(migrate::Report, bool), Failure> {
    let roots = azul_appkit::ui::trusted_roots_pem();
    let now = crate::now_unix();
    let new_store = MailStore::new(job.new_root.clone());
    let mut old = sources::open(
        &job.old,
        &job.old_secret,
        Some(&roots),
        job.extra_ca.as_deref(),
        MailStore::new(job.old_root.clone()),
        now,
        // A migration opens each server once: there is nothing to remember between connections.
        &azmail_core::tls::TlsMemory::new(),
    )
    .map_err(|e| Failure::Old(e.to_string()))?;
    let mut new = match sources::open(
        &job.new,
        &job.new_secret,
        Some(&roots),
        job.extra_ca.as_deref(),
        new_store.clone(),
        now,
        &azmail_core::tls::TlsMemory::new(),
    ) {
        Ok(source) => source,
        Err(e) => {
            old.close();
            return Err(Failure::New(e.to_string()));
        }
    };
    let existing = migrate::existing_ids(&new_store);
    let mut stopped = false;
    let result = {
        let mut progress = |folder: &str, done: u64| -> bool {
            let delivered = post(
                sender,
                job.thread,
                Event::Progress {
                    folder: folder.to_string(),
                    done,
                },
            );
            while let OptionThreadSendMsg::Some(message) = receiver.recv() {
                if matches!(message, ThreadSendMsg::TerminateThread) {
                    stopped = true;
                }
            }
            delivered && !stopped
        };
        migrate::copy_all(&mut *old, &mut *new, &new_store, &existing, &mut progress)
    };
    old.close();
    new.close();
    result.map(|report| (report, stopped)).map_err(|e| Failure::Copy(e.to_string()))
}

// ==== The window's side ====

/// A report from the Thread, on the UI thread.
extern "C" fn on_event(mut app: RefAny, mut payload: RefAny, mut info: CallbackInfo) -> Update {
    let Some((thread, event)) = payload
        .downcast_ref::<Message>()
        .map(|m| (m.thread, m.event.clone()))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| handle(s, &mut info, app, thread, event)).unwrap_or(Update::DoNothing)
}

/// Whether `thread` is the one the page waits for.
fn is_current(page: &Page, thread: ThreadId) -> bool {
    matches!(page.run, Run::Running { thread: t, .. } | Run::Stopping { thread: t } if t == thread)
}

fn handle(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, thread: ThreadId, event: Event) -> Update {
    let Some(page) = s.migration.as_mut().filter(|p| is_current(p, thread)) else {
        return Update::DoNothing;
    };
    match event {
        Event::Progress { folder, done } => {
            progress(page, folder, done);
            Update::RefreshDom
        }
        Event::Finished(result) => {
            let to = page.to.clone();
            let name_of = |id: &str| {
                s.accounts
                    .iter()
                    .find(|a| a.id == id)
                    .map_or_else(|| id.to_string(), Account::sender)
            };
            let (old_name, new_name) = (
                name_of(s.migration.as_ref().map_or("", |p| p.from.as_str())),
                name_of(&to),
            );
            let copied = result.as_ref().map_or(0, |(report, _)| report.copied);
            if let Some(page) = s.migration.as_mut() {
                page.run = ended(&result, &old_name, &new_name);
            }
            println!("AZMAIL_MIGRATE_DONE {copied}");
            // Send / Receive waited for the copy: it is free again, and the new account's folders are read to show what
            // arrived.
            if matches!(s.sync, SyncState::Waiting(_)) {
                s.sync = SyncState::Idle;
            }
            if copied > 0 {
                crate::start_sync_for(s, info, app, &to);
            }
            Update::RefreshDom
        }
    }
}

/// The copy is at `folder`, `done` messages into it. Said after a Stop, it changes nothing: the page says it stops.
fn progress(page: &mut Page, folder: String, done: u64) {
    if let Run::Running { folder: shown, done: count, .. } = &mut page.run {
        *shown = folder;
        *count = done;
    }
}

/// How many of the messages that could not be moved the page lists.
const MOST_FAILURES_SHOWN: usize = 5;

/// What a copy that ended says.
pub(crate) fn ended(result: &Result<(migrate::Report, bool), Failure>, old: &str, new: &str) -> Run {
    let failed = |why: &str, key: &str, account: &str| Run::Ended {
        text: t_args(key, &[("account", Arg::from(account)), ("why", Arg::from(why))]),
        notes: Vec::new(),
    };
    match result {
        Ok((report, stopped)) => {
            let text = if *stopped {
                t_args("azmail-migrate-done-stopped", &[("copied", Arg::from(report.copied))])
            } else {
                t_args(
                    "azmail-migrate-done",
                    &[
                        ("copied", Arg::from(report.copied)),
                        ("skipped", Arg::from(report.skipped)),
                        ("failed", Arg::from(report.failed.len())),
                    ],
                )
            };
            let mut notes: Vec<String> = Vec::new();
            if !report.folders_made.is_empty() {
                notes.push(t_args(
                    "azmail-migrate-folders-made",
                    &[("folders", Arg::from(report.folders_made.join(", ")))],
                ));
            }
            notes.extend(report.failed.iter().take(MOST_FAILURES_SHOWN).cloned());
            Run::Ended { text, notes }
        }
        Err(Failure::Old(why)) => failed(why, "azmail-migrate-old-failed", old),
        Err(Failure::New(why)) => failed(why, "azmail-migrate-new-failed", new),
        Err(Failure::Copy(why)) => Run::Ended {
            text: t_args("azmail-migrate-copy-failed", &[("why", Arg::from(why.as_str()))]),
            notes: Vec::new(),
        },
        Err(Failure::Crashed) => Run::Ended {
            text: t("azmail-migrate-crashed"),
            notes: Vec::new(),
        },
    }
}

// ==== The method (File > Options > Mail) ====

/// The settings key of the method.
pub(crate) const SET_MIGRATION_METHOD: &str = "migration_method";

/// The method the settings name: Pull for none, or a word no method has.
pub(crate) fn method_setting(value: Option<&str>) -> Method {
    value.and_then(Method::of_word).unwrap_or_default()
}

/// The Options page's drop-down of the methods.
pub(crate) fn method_picker(s: &MailApp, app: &RefAny) -> Dom {
    let names: Vec<AzString> = Method::ALL
        .iter()
        .map(|m| l10n::label(&format!("azmail-migrate-choice-{}", m.word())))
        .collect();
    DropDown::create(StringVec::from_vec(names))
        .with_selected(Method::ALL.iter().position(|m| *m == s.migration_method).unwrap_or(0))
        .with_on_choice_change(app.clone(), on_method as DropDownOnChoiceChangeCallbackType)
        .dom()
        .with_id(ids::OPTION_MIGRATION_METHOD)
}

extern "C" fn on_method(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        let method = Method::ALL.get(index).copied().unwrap_or_default();
        s.migration_method = method;
        azul_appkit::ui::set_value(&s.kit, &mut info, SET_MIGRATION_METHOD, method.word());
        Update::RefreshDomAllWindows
    })
    .unwrap_or(Update::DoNothing)
}

#[cfg(test)]
#[path = "ui_migrate_test.rs"]
mod ui_migrate_test;
