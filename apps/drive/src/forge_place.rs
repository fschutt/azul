//! The repository's page: what the forge knows of the repository the open folder was cloned from (its files,
//! commits, issues, pull requests and Actions runs on GitHub or GitLab), in the place of the folder's rows.
//!
//! The views and what a click does to them are azlin-forge-ui's [`Place`]. This file is what the window adds to
//! them: the address of the folder's remote (read once by the git look of [`crate::ui_git`], never on the UI
//! thread), the account index and the keys, a [`Thread`] for each [`Job`] (a job blocks on the network), the
//! clipboard, the browser, and the page in the window.
//!
//! The page is in front while [`ForgeView::shown`] is set. Any step to another place, and any command of the ribbon
//! that works on the folder, brings the rows back, so no key and no command reaches rows that cannot be seen.
//!
//! The account steps (Add account, the Git page that says which account serves which repository, the migration)
//! are the forge's [`AccountsPage`], a second controller of the same shape. It takes the page's place
//! ([`ForgeView::on_accounts`]) from the Accounts button of the title row or from a step of the place that asks for
//! it (the sign-in of the source strip); its Back button brings the repository back.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, RefAny, WriteBackCallbackType},
    dom::AttributeType,
    prelude::*,
    str::String as AzString,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
    widgets::{Button, ButtonType},
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg, Phrase, Text},
    pieces,
};
use azul_forge::{
    accounts::{index_path, GrantStore, IndexFile},
    cli::{ProcessSpawner, Spawner},
    connect::RealDoors,
    gitconfig::{ConfigFile, ConfigStore},
    local::Checkout,
    origin::{self, Web},
    remote_url,
};
use azul_forge_ui::{
    accounts_page::{accounts_page_dom, AccountsEnv, AccountsPage, MigrateTarget},
    action::{Action as ForgeAction, Bound},
    errors::error_text,
    copy::GitCopy,
    mapping::RepoRow,
    place::{CopyOpener, Done, ForgeEnv, Job, Place as ForgePlace, Screen, Step},
    place_view::place_dom,
};
use azul_storage::{keyring::Asking, Drive as _, LocalDrive};
use azul_storage_azul::azul_transport::AzulTransport;

use crate::{
    actions::Action,
    copying::Copied,
    ui_command_bar,
    ui_git::{self, NoCheckout},
    DriveState,
};

/// The page.
pub(crate) const PAGE_ID: &str = "__azdrive_forge_page";
/// The button next to the git chip that opens the page.
pub(crate) const OPEN_ID: &str = "__azdrive_forge_open";
/// The title row's buttons.
const ACCOUNTS_ID: &str = "__azdrive_forge_accounts";
const RELOAD_ID: &str = "__azdrive_forge_reload";
const CLOSE_ID: &str = "__azdrive_forge_close";
const BACK_ID: &str = "__azdrive_forge_back";

/// The content width from which the views draw their wide form (columns beside each other).
const WIDE_FROM: f32 = 700.0;

/// Why the page has no repository to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// The open place is no folder of this computer (a cloud drive, This PC).
    NoFolder,
    /// The folder is not in a git repository.
    NoRepository,
    /// The repository has no remote.
    NoRemote,
    /// The remote is no address on a git host.
    NotAForge,
}

impl Why {
    /// The key of the sentence.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Why::NoFolder => "azdrive-forge-why-no-folder",
            Why::NoRepository => "azdrive-forge-why-no-repository",
            Why::NoRemote => "azdrive-forge-why-no-remote",
            Why::NotAForge => "azdrive-forge-why-not-a-forge",
        }
    }

    /// Its id for a scenario's line.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Why::NoFolder => "no-folder",
            Why::NoRepository => "no-repository",
            Why::NoRemote => "no-remote",
            Why::NotAForge => "not-a-forge",
        }
    }
}

/// What the window keeps of the repository's page.
#[derive(Default)]
pub(crate) struct ForgeView {
    /// The page is in front of the folder's rows.
    pub shown: bool,
    /// The views of the repository, once there is one.
    pub place: Option<ForgePlace>,
    /// Why there is no place.
    pub why: Option<Why>,
    /// The top of the repository's working tree (what a file of the page opens from).
    pub root: Option<PathBuf>,
    /// The accounts pages, once they were asked for.
    pub accounts: Option<AccountsPage>,
    /// The accounts pages are in the place of the repository's views.
    pub on_accounts: bool,
    /// The account index, the keys and the doors, made when the page is first asked for.
    env: Option<ForgeEnv>,
    /// The jobs on threads that have not come back.
    pub jobs: u32,
    /// Which place a job was started for: a job that comes back to another place is dropped.
    generation: u64,
}

impl ForgeView {
    /// What a scenario asserts: `none` (the page is not in front), `why:<id>`, `accounts`, `ask`, `problem`,
    /// `loading` or `loaded`.
    pub(crate) fn status(&self) -> String {
        if !self.shown {
            return String::from("none");
        }
        if self.on_accounts {
            return String::from("accounts");
        }
        if let Some(why) = self.why {
            return format!("why:{}", why.name());
        }
        match &self.place {
            None => String::from("none"),
            Some(place) if place.ask.is_some() => String::from("ask"),
            Some(place) if place.problem.is_some() => String::from("problem"),
            // A load under way hides the failure of the one before it.
            Some(_) if self.jobs > 0 => String::from("loading"),
            Some(place) if failed(place) => String::from("problem"),
            Some(_) => String::from("loaded"),
        }
    }
}

/// Whether the screen the place shows holds the failure of its own load (the connection was made, the request was
/// not answered: the page says it in the view's place).
fn failed(place: &ForgePlace) -> bool {
    match place.screen {
        Screen::Code => place.code.error.is_some(),
        Screen::Commits => place.commits.error.is_some(),
        Screen::Commit => place.commit.error.is_some(),
        Screen::Issues | Screen::Pulls => place.items.error.is_some(),
        Screen::Issue(_) | Screen::Pull(_) => place.page.error.is_some(),
        Screen::Actions => place.actions.error.is_some(),
    }
}

/// Why there is no place for what the git look found: the folder (`None` off a folder of this computer), whether it
/// is in a repository, and the address of its remote.
pub(crate) fn why_none(folder: bool, repository: bool, remote: Option<&str>) -> Option<Why> {
    if !folder {
        return Some(Why::NoFolder);
    }
    if !repository {
        return Some(Why::NoRepository);
    }
    match remote {
        None => Some(Why::NoRemote),
        Some(url) if remote_url::parse(url).is_err() => Some(Why::NotAForge),
        Some(_) => None,
    }
}

/// UTC milliseconds now.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Whether this device starts programs (`git`, `gh`, `glab`): a phone does not.
const fn can_run_programs() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios"))
}

/// The folder of the account index: the shared one of the Azlin apps, or - when their config is switched off - one
/// in AzDrive's own data folder (the accounts are then AzDrive's alone).
fn index_location(azlin_config: Option<&str>, home: Option<&std::path::Path>, data_root: &std::path::Path) -> PathBuf {
    index_path(azlin_config, home).unwrap_or_else(|| data_root.join("forge").join("accounts.json"))
}

/// The account index, the grants in the shared keyring and the doors (the stored token over HTTPS, the user's own
/// `gh` and `glab`, no sign-in at all).
fn make_env(s: &DriveState) -> ForgeEnv {
    let var = std::env::var("AZLIN_CONFIG").ok();
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let mut kit = s.kit.clone();
    let data_root = kit
        .downcast_ref::<azul_appkit::ui::Kit>()
        .map(|k| k.data_root.clone())
        .unwrap_or_else(|| PathBuf::from(azul_appkit::data::ROOT_DIR));
    let path = index_location(var.as_deref(), home.as_deref(), &data_root);
    // The page was asked for by the user: the system may ask for the keyring's unlock. The reads are on a Thread.
    let grants = GrantStore::new(s.keyrings.store(Asking::User));
    let doors = RealDoors::new(
        Arc::new(AzulTransport::foreign(crate::USER_AGENT)),
        Arc::new(ProcessSpawner::default()),
    );
    // The copy in the folder's refs is read through git, which a phone has not.
    let copy: Option<Arc<dyn CopyOpener>> =
        can_run_programs().then(|| Arc::new(GitCopy::new(Arc::new(ProcessSpawner::default()))) as Arc<dyn CopyOpener>);
    ForgeEnv {
        index: IndexFile::at(path),
        grants,
        doors: Arc::new(doors),
        refresher: None,
        copy,
    }
}

fn env_of(s: &mut DriveState) -> ForgeEnv {
    if s.forge.env.is_none() {
        // The page is the person's own action: the grants are read from here on.
        s.open_keyring("forge accounts");
        let env = make_env(s);
        s.forge.env = Some(env);
    }
    match &s.forge.env {
        Some(env) => env.clone(),
        None => make_env(s),
    }
}

/// The environment of the accounts pages: the place's, the user's own programs and the git configuration in the
/// home folder (a phone has neither).
fn accounts_env(s: &mut DriveState) -> AccountsEnv {
    let forge = env_of(s);
    let programs = can_run_programs();
    let spawner: Option<Arc<dyn Spawner>> =
        programs.then(|| Arc::new(ProcessSpawner::default()) as Arc<dyn Spawner>);
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let git_config: Option<Arc<dyn ConfigStore>> = home
        .filter(|_| programs)
        .map(|home| Arc::new(ConfigFile::in_home(&home)) as Arc<dyn ConfigStore>);
    AccountsEnv {
        forge,
        spawner,
        git_config,
    }
}

// ==== Opening and closing ====

/// The repository of the open folder: the top of its working tree and its views, or why there are none.
fn open_place(s: &DriveState) -> Result<(Option<PathBuf>, ForgePlace), Why> {
    let url = s.git.remote_url.as_deref();
    if let Some(why) = why_none(
        ui_git::local_folder(s).is_some(),
        s.git.info().is_some(),
        url,
    ) {
        return Err(why);
    }
    let remote = url
        .and_then(|url| remote_url::parse(url).ok())
        .ok_or(Why::NotAForge)?;
    let root = s.git.info().and_then(|info| info.work_dir.clone());
    let mut place = ForgePlace::new(remote);
    // The folder is here: a pull request has a Check out button, and the copy can be read.
    let programs = can_run_programs();
    place.set_folder(root.as_ref().map(|root| root.display().to_string()), programs, programs);
    Ok((root, place))
}

/// Whether the folder in view has a remote the page can show: the button next to the git chip.
pub(crate) fn can_open(s: &DriveState) -> bool {
    s.git.remote_url.is_some() && s.git.info().is_some()
}

/// The page in front of the folder's rows: the place of the open folder, its first screen asked for.
pub(crate) fn show(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    s.forge.shown = true;
    s.forge.on_accounts = false;
    match open_place(s) {
        Err(why) => {
            s.forge.why = Some(why);
            s.forge.place = None;
            s.forge.root = None;
        }
        Ok((root, place)) => {
            s.forge.why = None;
            s.forge.root = root;
            // The same repository again keeps what it loaded; another one starts afresh (a job of the old one is
            // dropped).
            let same = s
                .forge
                .place
                .as_ref()
                .is_some_and(|p| p.remote == place.remote);
            if !same {
                s.forge.place = Some(place);
                s.forge.generation += 1;
            }
            if s.forge.jobs == 0 || !same {
                reload(info, app, s);
            }
        }
    }
    println!("AZDRIVE_FORGE {}", s.forge.status());
}

/// The rows of the folder back in front.
pub(crate) fn hide(s: &mut DriveState) {
    if s.forge.shown {
        s.forge.shown = false;
        s.forge.on_accounts = false;
        println!("AZDRIVE_FORGE none");
    }
}

/// The window went to another place: the rows are in front again.
pub(crate) fn place_changed(s: &mut DriveState) {
    hide(s);
}

/// What the screen shows, asked again.
pub(crate) fn reload(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.forge.on_accounts {
        let env = accounts_env(s);
        let Some(page) = s.forge.accounts.as_mut() else {
            return;
        };
        let step = page.reload(&env, now_ms());
        run_step(s, info, app, step, true);
        return;
    }
    let env = env_of(s);
    let Some(place) = s.forge.place.as_mut() else {
        return;
    };
    // A page that failed asks again from the connection (the sign-in may have changed).
    let step = if place.problem.is_some() {
        place.act(ForgeAction::Retry, &env, now_ms())
    } else {
        place.reload(&env, now_ms())
    };
    run_step(s, info, app, step, false);
}

/// A command of the ribbon is about to run: the page gives way to the folder's rows when the command works on them,
/// and F5 or Refresh reads the page again. Whether the page took the command (it is not run then).
pub(crate) fn before_action(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    action: &Action,
) -> bool {
    if !s.forge.shown {
        return false;
    }
    match action {
        Action::Refresh => {
            reload(info, app, s);
            true
        }
        // The window's own commands and the steps to another place leave the page where it is (a step to
        // another place closes it by itself).
        Action::Options
        | Action::About
        | Action::Shortcuts
        | Action::Toggle(_)
        | Action::CloseWindow
        | Action::NewWindow
        | Action::ImportOther
        | Action::NewTab
        | Action::OpenInNewTab
        | Action::TabOverview
        | Action::ShowTransfers
        | Action::Go(_)
        | Action::Back
        | Action::Forward
        | Action::Up
        | Action::AddDrive
        | Action::AddLocalDrive => false,
        _ => {
            hide(s);
            false
        }
    }
}

// ==== What a click does ====

/// What a click of the page asks. Whether the window is built again.
fn act(s: &mut DriveState, info: &mut CallbackInfo, app: &RefAny, action: ForgeAction) -> bool {
    if s.forge.on_accounts {
        return act_accounts(s, info, app, action);
    }
    let env = env_of(s);
    let Some(place) = s.forge.place.as_mut() else {
        return false;
    };
    let step = place.act(action, &env, now_ms());
    run_step(s, info, app, step, false)
}

/// What a click of the accounts pages asks.
fn act_accounts(
    s: &mut DriveState,
    info: &mut CallbackInfo,
    app: &RefAny,
    action: ForgeAction,
) -> bool {
    let env = accounts_env(s);
    let Some(page) = s.forge.accounts.as_mut() else {
        return false;
    };
    let step = page.act(action, &env, now_ms());
    run_step(s, info, app, step, true)
}

/// The accounts pages in front, `action` their first step (the page is made at the first one). `OpenAccounts` shows
/// the list.
fn enter_accounts(
    s: &mut DriveState,
    info: &mut CallbackInfo,
    app: &RefAny,
    action: ForgeAction,
) -> bool {
    let env = accounts_env(s);
    s.forge.on_accounts = true;
    let remote = s.forge.place.as_ref().map(|p| p.remote.clone());
    let root = s.forge.root.clone();
    let page = s
        .forge
        .accounts
        .get_or_insert_with(|| AccountsPage::new(can_run_programs()));
    // The repository of the window is what the Git page lists and what the migration is about.
    if let Some(remote) = remote {
        page.set_repos(vec![RepoRow {
            host: remote.host.clone(),
            path: remote.repo_path(),
        }]);
        if page.target.as_ref().map(|target| &target.remote) != Some(&remote) {
            page.set_target(root.map(|root| MigrateTarget {
                remote,
                folder: root.display().to_string(),
            }));
        }
    }
    let step = page.act(action, &env, now_ms());
    run_step(s, info, app, step, true);
    true
}

/// Does what a [`Step`] says; whether the window is built again.
fn run_step(
    s: &mut DriveState,
    info: &mut CallbackInfo,
    app: &RefAny,
    step: Step,
    from_accounts: bool,
) -> bool {
    let mut redraw = step.redraw;
    if let Some(text) = step.copy {
        crate::ui_bridge::clipboard(info, &text);
        s.copying.asked(Copied::CommandBar(Text::key("azdrive-forge-copied")));
        redraw = true;
    }
    if let Some(job) = step.job {
        spawn(s, info, app, job);
    }
    // An action the accounts pages leave over has nowhere to go: the place's steps are not theirs.
    if let Some(action) = step.outward.filter(|_| !from_accounts) {
        redraw |= outward(s, info, app, action);
    }
    redraw
}

/// The file of the working tree in `root` that the forge names `file`. `None`: there is none. The server of the forge chooses the name, so one such as
/// `../../notes.txt` and one that leads through a link are none.
fn local_file(root: &Path, file: &str) -> Option<PathBuf> {
    LocalDrive::without_manifest(root).contained().head(file).ok()?;
    Some(root.join(file))
}

/// An action the place leaves to the window: what AzDrive can do with it. Whether the window is built again.
///
/// A file of the repository opens from the working tree when it is there; the clone address goes to the clipboard
/// (the folder is a clone already); a release and a new issue open on the forge's website. The steps of the account
/// pages say how to sign in with `gh` or `glab`, whose login the connection uses as its second door.
fn outward(s: &mut DriveState, info: &mut CallbackInfo, app: &RefAny, action: ForgeAction) -> bool {
    let Some((host, path)) = s
        .forge
        .place
        .as_ref()
        .map(|p| (p.remote.host.clone(), p.remote.repo_path()))
    else {
        return false;
    };
    match action {
        ForgeAction::OpenFile(file) => {
            match s.forge.root.as_ref().and_then(|root| local_file(root, &file)) {
                Some(local) => say_opened(s, &local.to_string_lossy(), azul_appkit::files::open_file(&local)),
                None => ui_command_bar::say(
                    s,
                    Text::from(Phrase::new("azdrive-forge-no-local-file").arg("path", file)),
                ),
            }
            true
        }
        ForgeAction::Clone => {
            let address = format!("https://{host}/{path}.git");
            crate::ui_bridge::clipboard(info, &address);
            let said = Phrase::new("azdrive-forge-clone-copied").arg("address", address);
            s.copying.asked(Copied::CommandBar(said.into()));
            true
        }
        ForgeAction::OpenRelease(tag) => open_web(s, &origin::web_url(&host, &path, Web::Release(&tag))),
        ForgeAction::OpenReleases => open_web(s, &origin::web_url(&host, &path, Web::Releases)),
        ForgeAction::NewItem => open_web(s, &origin::web_url(&host, &path, Web::NewIssue)),
        ForgeAction::Checkout(number) => {
            let forge = s.forge.place.as_ref().and_then(|place| place.forge);
            let started = forge.is_some_and(|forge| ui_git::request_checkout(info, app, s, number, forge));
            let text = if started {
                Text::from(Phrase::new("azdrive-forge-checking-out").arg("number", number.to_string()))
            } else {
                Text::key("azdrive-forge-checkout-no-folder")
            };
            ui_command_bar::say(s, text);
            true
        }
        // A key press in a field goes to the views straight (see `act`).
        ForgeAction::Typed(..) => false,
        // The account steps: sign in, add, sign out, the Git page, the migration.
        other => enter_accounts(s, info, app, other),
    }
}

/// What the check-out of a pull request did: the notice names the branch, or says why not.
pub(crate) fn checked_out(s: &mut DriveState, number: u64, result: Result<Checkout, NoCheckout>) {
    let text = match result {
        Ok(done) => Text::from(
            Phrase::new("azdrive-forge-checked-out")
                .arg("number", number.to_string())
                .arg("branch", done.branch),
        ),
        Err(error) => Text::from(
            Phrase::new("azdrive-forge-checkout-failed")
                .arg("number", number.to_string())
                .arg(
                    "why",
                    match &error {
                        NoCheckout::Git(why) => azul_appkit::l10n::t_text(&why.text()),
                        NoCheckout::Forge(why) => error_text(why),
                    },
                ),
        ),
    };
    ui_command_bar::say(s, text);
}

/// `address` in the browser; the notice says which, or why not.
fn open_web(s: &mut DriveState, address: &str) -> bool {
    say_opened(s, address, azul_appkit::files::open_link(address));
    true
}

/// The notice after `target` (an address or a file) went to its program: which it was, or why it did not open.
fn say_opened(s: &mut DriveState, target: &str, opened: Result<(), String>) {
    let text = match opened {
        Ok(()) => Text::from(Phrase::new("azdrive-forge-opened").arg("address", target.to_string())),
        Err(why) => Text::from(Phrase::new("azdrive-forge-open-failed").arg("why", why)),
    };
    ui_command_bar::say(s, text);
}

// ==== Jobs ====

/// What the thread of a job is given. `generation` is the place a repository job is for (`None` for an accounts job:
/// the accounts do not depend on the folder).
struct JobInit {
    job: Option<Job>,
    generation: Option<u64>,
    on_done: WriteBackCallbackType,
}

/// What a job brings back: the place it was for, and the answer.
struct JobReply {
    generation: Option<u64>,
    done: Option<Done>,
}

extern "C" fn job_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((job, generation, on_done)) = init
        .downcast_mut::<JobInit>()
        .and_then(|mut i| Some((i.job.take()?, i.generation, i.on_done)))
    else {
        return;
    };
    // Blocks: the connection (the keyring, a CLI) and the request.
    let done = job.run();
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(JobReply {
            generation,
            done: Some(done),
        }),
    )));
}

/// `job` on an azul Thread; [`on_job_done`] takes what it brings back.
fn spawn(s: &mut DriveState, info: &mut CallbackInfo, app: &RefAny, job: Job) {
    s.forge.jobs += 1;
    let generation = match &job {
        Job::Repo(_) => Some(s.forge.generation),
        Job::Accounts(_) => None,
    };
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit {
                job: Some(job),
                generation,
                on_done: on_job_done,
            }),
            app.clone(),
            job_thread,
        ),
    );
}

/// A job came back, on the UI thread: the place takes the answer (one for another place is dropped).
extern "C" fn on_job_done(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some((generation, done)) = msg
        .downcast_mut::<JobReply>()
        .map(|mut r| (r.generation, r.done.take()))
    else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    s.forge.jobs = s.forge.jobs.saturating_sub(1);
    if generation.is_some_and(|g| g != s.forge.generation) {
        return Update::DoNothing;
    }
    let Some(done) = done else {
        return Update::DoNothing;
    };
    // Each controller takes the answer of its own jobs.
    let redraw = if matches!(done, Done::Accounts(_)) {
        s.forge
            .accounts
            .as_mut()
            .is_some_and(|page| page.finish(done))
    } else {
        s.forge
            .place
            .as_mut()
            .is_some_and(|place| place.finish(done))
    };
    if redraw && s.forge.shown {
        println!("AZDRIVE_FORGE {}", s.forge.status());
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

// ==== The page ====

/// What a click in the page's views says (the handler of their [`Bound`]).
fn on_forge_action(app: &mut RefAny, action: ForgeAction, info: &mut CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    if act(&mut guard, info, &handle, action) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The content pane while the page is in front: its title row (Accounts, Reload, Close) over the views of the
/// place, or over the sentence that says why there is none; or, with the accounts pages in front, the title row
/// (Back, Reload, Close) over them. `size` is what the pane has.
pub(crate) fn content(s: &DriveState, app: &RefAny, size: (f32, f32)) -> Dom {
    let wide = !s.phone && size.0 >= WIDE_FROM;
    let bound = Bound::new(app, on_forge_action);
    let accounts = s.forge.accounts.as_ref().filter(|_| s.forge.on_accounts);
    let (title, body) = match (accounts, &s.forge.place, s.forge.why) {
        (Some(page), _, _) => (
            t("azdrive-forge-accounts"),
            accounts_page_dom(page, now_ms(), wide, &bound),
        ),
        (None, Some(place), _) => (
            t_args(
                "azdrive-forge-title",
                &[
                    ("repo", Arg::from(place.remote.repo_path().as_str())),
                    ("host", Arg::from(place.remote.host.as_str())),
                ],
            ),
            place_dom(place, now_ms(), wide, &bound),
        ),
        (None, None, why) => {
            let key = why.map_or("azdrive-forge-why-no-folder", Why::key);
            (
                t("azdrive-forge-tab"),
                Dom::create_div()
                    .with_css("padding: 16px 20px; white-space: normal;")
                    .with_child(Dom::create_span_with_text(AzString::from(t(key)))),
            )
        }
    };
    let first = if accounts.is_some() {
        // Back to the repository: the page's own action.
        pieces::icon_button(
            "azdrive-forge-back",
            "arrow_back",
            AzString::from(BACK_ID),
            app,
            on_back as ButtonOnClickCallbackType,
        )
    } else {
        pieces::icon_button(
            "azdrive-forge-accounts",
            "manage_accounts",
            AzString::from(ACCOUNTS_ID),
            app,
            on_accounts as ButtonOnClickCallbackType,
        )
    };
    let buttons = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-shrink: 0; align-items: center;")
        .with_child(first.with_css("margin-left: 6px;"))
        .with_child(
            pieces::icon_button(
                "azdrive-forge-reload",
                "refresh",
                AzString::from(RELOAD_ID),
                app,
                on_reload as ButtonOnClickCallbackType,
            )
            .with_css("margin-left: 6px;"),
        )
        .with_child(
            pieces::icon_button(
                "azdrive-forge-close",
                "close",
                AzString::from(CLOSE_ID),
                app,
                on_close as ButtonOnClickCallbackType,
            )
            .with_css("margin-left: 6px;"),
        );
    let title_row = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; min-width: 0px; \
             padding: 6px 12px;",
        )
        .with_child(
            Dom::create_div()
                .with_css(
                    "flex-grow: 1; min-width: 0px; overflow: hidden; text-overflow: ellipsis; \
                     white-space: nowrap; font-size: 14px;",
                )
                .with_child(Dom::create_span_with_text(AzString::from(title))),
        )
        .with_child(buttons);
    Dom::create_div()
        .with_id(PAGE_ID)
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px; \
             overflow: auto;",
        )
        .with_child(title_row)
        .with_child(body)
}

/// The button next to the git chip, or `None` where the folder has no remote.
pub(crate) fn open_button(s: &DriveState, app: &RefAny) -> Option<Dom> {
    if !can_open(s) {
        return None;
    }
    Some(
        Button::with_type(label("azdrive-forge-open"), ButtonType::Default)
            .with_icon(AzString::from("cloud"))
            .with_on_click(app.clone(), on_open as ButtonOnClickCallbackType)
            .dom()
            .with_id(OPEN_ID)
            .with_css("margin-right: 8px; flex-shrink: 0;")
            .with_attribute(AttributeType::Title(label("azdrive-forge-open-tip"))),
    )
}

extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_state(&mut data, &mut info, |info, app, s| {
        if s.forge.shown {
            hide(s);
        } else {
            show(info, app, s);
        }
    })
}

extern "C" fn on_accounts(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_state(&mut data, &mut info, |info, app, s| {
        enter_accounts(s, info, app, ForgeAction::OpenAccounts);
    })
}

extern "C" fn on_back(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_state(&mut data, &mut info, |_info, _app, s| {
        s.forge.on_accounts = false;
    })
}

extern "C" fn on_reload(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_state(&mut data, &mut info, reload)
}

extern "C" fn on_close(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_state(&mut data, &mut info, |_info, _app, s| hide(s))
}

#[cfg(test)]
#[path = "forge_place_tests.rs"]
mod forge_place_tests;
