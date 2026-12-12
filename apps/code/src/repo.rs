//! The Repository page: the forge's views of the repository the workspace's folder is in (its files, commits, issues,
//! pull requests and Actions runs on GitHub or GitLab), in the editor's place, under a tab of the strip.
//!
//! The views and what a click does to them are azlin-forge-ui's [`Place`]. This file is what a window has to
//! add to it: the repository (the address of the folder's remote, read from git's own files), the keys of the
//! account index and the doors, a [`Thread`] for each [`Job`] (a job blocks on the network), the clipboard, the
//! browser, and the page in the window.
//!
//! The page is in front while [`RepoState::shown`] is set and the file tab that was in front when it was opened still is
//! ([`visible`]): any other tab, or a file opened by anything, brings the editor back.
//!
//! The account steps (Add account, the Git page that says which account serves which repository, the migration)
//! are the forge's [`AccountsPage`], a second controller of the same shape. It takes the page's place
//! ([`RepoState::on_accounts`]) from the Accounts button of the title row or from a step of the place that asks for it
//! (the sign-in of the source strip); its Back button brings the repository back.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use azul::{
    callbacks::{CallbackInfo, RefAny, WriteBackCallbackType},
    dom::AccessibilityRole,
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_forge::{
    accounts::{index_path, GrantStore, IndexFile},
    cli::{ProcessSpawner, Spawner},
    connect::RealDoors,
    gitconfig::{ConfigFile, ConfigStore},
    remote_url,
};
use azul_forge_ui::{
    accounts_page::{accounts_page_dom, AccountsEnv, AccountsPage, MigrateTarget},
    action::{Action as ForgeAction, Bound},
    mapping::RepoRow,
    copy::GitCopy,
    place::{CopyOpener, Done, ForgeEnv, Job, Place, Screen, Step},
    place_view::place_dom,
};
use azul_storage_azul::{azul_keyring::AppKeyrings, azul_transport::AzulTransport};

use crate::{
    app::AppState,
    commands, ids,
    origin::{self, Web},
    phone, ui,
};

/// What the forge's servers are told AzCode is (the `User-Agent` of every request).
const USER_AGENT: &str = "AzCode (Azlin)";

/// The editor width from which the views draw their wide form (columns beside each other).
const WIDE_FROM: f32 = 720.0;

/// A command of the Repository page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoCommand {
    /// The page in front of the editor, asked again.
    Show,
    /// The accounts pages in front of the editor (the sign-ins the forge views use).
    Accounts,
    /// The editor back in front.
    Hide,
    /// What the screen shows, asked again.
    Reload,
}

/// Every command of the page, in the order the palette lists them.
pub static ALL: [RepoCommand; 4] = [RepoCommand::Show, RepoCommand::Accounts, RepoCommand::Hide, RepoCommand::Reload];

impl RepoCommand {
    /// Its id (what a keymap binds a chord to, and `AZCODE_COMMAND` says).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            RepoCommand::Show => "show-repository",
            RepoCommand::Accounts => "show-repository-accounts",
            RepoCommand::Hide => "hide-repository",
            RepoCommand::Reload => "reload-repository",
        }
    }

    /// The key of its words.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            RepoCommand::Show => "azcode-repo-show",
            RepoCommand::Accounts => "azcode-repo-show-accounts",
            RepoCommand::Hide => "azcode-repo-hide",
            RepoCommand::Reload => "azcode-repo-reload",
        }
    }

    /// Its icon (a Material Icons name).
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            RepoCommand::Show => "cloud",
            RepoCommand::Accounts => "manage_accounts",
            RepoCommand::Hide => "close",
            RepoCommand::Reload => "refresh",
        }
    }
}

/// Why the page has no repository to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// No folder is open.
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
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Why::NoFolder => "azcode-repo-why-no-folder",
            Why::NoRepository => "azcode-repo-why-no-repository",
            Why::NoRemote => "azcode-repo-why-no-remote",
            Why::NotAForge => "azcode-repo-why-not-a-forge",
        }
    }

    /// Its id for a scenario's assertion.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Why::NoFolder => "no-folder",
            Why::NoRepository => "no-repository",
            Why::NoRemote => "no-remote",
            Why::NotAForge => "not-a-forge",
        }
    }
}

/// What the window keeps of the Repository page.
#[derive(Default)]
pub struct RepoState {
    /// The page was asked for (it is in front while [`visible`] says so).
    pub shown: bool,
    /// The identity of the file tab that was in front when the page was opened (`None`: no file was open).
    pub over: Option<String>,
    /// The views of the repository, once there is one.
    pub place: Option<Place>,
    /// Why there is no place.
    pub why: Option<Why>,
    /// The top of the repository's working tree (what a file of the page opens from).
    pub root: Option<PathBuf>,
    /// The accounts pages, once they were asked for.
    pub accounts: Option<AccountsPage>,
    /// The accounts pages are in the place of the repository's views.
    pub on_accounts: bool,
    /// The account index, the keys and the doors, built when the page is first asked for.
    env: Option<ForgeEnv>,
    /// The jobs on threads that have not come back.
    pub jobs: u32,
    /// Which place a job was started for: a job that comes back to another place is dropped.
    generation: u64,
}

/// Whether the screen the place shows holds the failure of its own load (the connection was made, the request was not
/// answered: the page says it in the view's place).
fn failed(place: &Place) -> bool {
    match place.screen {
        Screen::Code => place.code.error.is_some(),
        Screen::Commits => place.commits.error.is_some(),
        Screen::Commit => place.commit.error.is_some(),
        Screen::Issues | Screen::Pulls => place.items.error.is_some(),
        Screen::Issue(_) | Screen::Pull(_) => place.page.error.is_some(),
        Screen::Actions => place.actions.error.is_some(),
    }
}

impl RepoState {
    /// The page goes when its tab is not the one in front any more.
    pub fn settle(&mut self, active: Option<&str>) {
        if self.shown && self.over.as_deref() != active {
            self.shown = false;
        }
    }

    /// Whether the page is in front when the file tab `active` is.
    #[must_use]
    pub fn is_visible(&self, active: Option<&str>) -> bool {
        self.shown && self.over.as_deref() == active
    }

    /// What a scenario asserts, with the file tab `active` in front: `none` (the page is not in front), `why:<id>`, `loading`,
    /// `loaded`, `problem` or `ask`.
    #[must_use]
    pub fn status(&self, active: Option<&str>) -> String {
        if !self.is_visible(active) {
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

    /// `host/owner/name` of the place, "" while there is none.
    #[must_use]
    pub fn remote(&self) -> String {
        self.place.as_ref().map(|p| p.remote.key()).unwrap_or_default()
    }
}

/// Whether the page is in front of the editor.
#[must_use]
pub fn visible(st: &AppState) -> bool {
    st.repo.is_visible(st.tabs.active().map(|d| d.ident.as_str()))
}

/// UTC milliseconds now.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// The account index, the grants in the shared keyring and the doors (the stored token over HTTPS, the user's own
/// `gh` and `glab`, no sign-in at all). The index is the Azlin apps' shared one; when that config is switched off, it is
/// a file of AzCode's own data folder (the accounts are then AzCode's alone).
fn make_env(data_root: &Path) -> ForgeEnv {
    let var = std::env::var("AZLIN_CONFIG").ok();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let path = index_location(var.as_deref(), home.as_deref(), data_root);
    // The page was asked for by the user: the system may ask for the keyring's unlock. The reads are on a Thread.
    // The environment is made when the page opens, never at the start of AzCode: the gate is open from here.
    let grants = GrantStore::new(AppKeyrings::opened_for("the repository page").user());
    let doors = RealDoors::new(Arc::new(AzulTransport::foreign(USER_AGENT)), Arc::new(ProcessSpawner::default()));
    // The copy of the forge in the repository's refs is read with `git`, which a phone does not run.
    let copy: Option<Arc<dyn CopyOpener>> =
        can_run_programs().then(|| Arc::new(GitCopy::new(Arc::new(ProcessSpawner::default()))) as Arc<dyn CopyOpener>);
    ForgeEnv { index: IndexFile::at(path), grants, doors: Arc::new(doors), refresher: None, copy }
}

/// The file of the account index: the shared one of the Azlin apps, or - when their config is switched off - one in AzCode's
/// own data folder.
fn index_location(azlin_config: Option<&str>, home: Option<&Path>, data_root: &Path) -> PathBuf {
    index_path(azlin_config, home).unwrap_or_else(|| data_root.join("forge").join("accounts.json"))
}

/// The repository of `folder`: the top of its working tree and its views, or why there are none.
///
/// # Errors
///
/// [`Why`] for a folder that is in no repository, a repository without a remote, a remote that is no address of a git host.
pub fn open_place(folder: Option<&Path>) -> Result<(PathBuf, Place), Why> {
    let folder = folder.ok_or(Why::NoFolder)?;
    let repo = origin::find_repo(folder).ok_or(Why::NoRepository)?;
    let url = origin::remote_url(folder).ok_or(Why::NoRemote)?;
    let remote = remote_url::parse(&url).map_err(|_| Why::NotAForge)?;
    let mut place = Place::new(remote);
    // AzCode has no Check out of its own yet: the page does not offer one.
    place.set_folder(Some(repo.root.display().to_string()), can_run_programs(), false);
    Ok((repo.root, place))
}

/// Runs `command` of the page.
pub fn run(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, command: RepoCommand) {
    match command {
        RepoCommand::Show => show(st, info, app),
        RepoCommand::Accounts => {
            // The page of the repository first (its place is what the Git page and the migration are about).
            show(st, info, app);
            enter_accounts(st, info, app, ForgeAction::OpenAccounts);
        }
        RepoCommand::Hide => st.repo.shown = false,
        RepoCommand::Reload => {
            if visible(st) {
                reload(st, info, app);
            } else {
                show(st, info, app);
            }
        }
    }
}

/// The page in front of the editor, over the file tab in front now: the place of the workspace's folder, its first screen
/// asked for.
fn show(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    st.repo.shown = true;
    st.repo.on_accounts = false;
    st.repo.over = st.tabs.active().map(|d| d.ident.clone());
    st.phone.drawer = false;
    let folder = st.workspace.as_ref().map(|w| w.root.folder());
    match open_place(folder.as_deref()) {
        Err(why) => {
            st.repo.why = Some(why);
            st.repo.place = None;
            st.repo.root = None;
        }
        Ok((root, place)) => {
            st.repo.why = None;
            st.repo.root = Some(root);
            // The same repository again keeps what it loaded; another one starts afresh (a job of the old one is dropped).
            let same = st.repo.place.as_ref().is_some_and(|p| p.remote == place.remote);
            if !same {
                st.repo.place = Some(place);
                st.repo.generation += 1;
            }
            if st.repo.jobs == 0 || !same {
                reload(st, info, app);
            }
        }
    }
}

/// What the screen shows, asked again.
fn reload(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if st.repo.on_accounts {
        reload_accounts(st, info, app);
        return;
    }
    let env = env_of(st);
    let Some(place) = st.repo.place.as_mut() else {
        return;
    };
    // A page that failed asks again from the connection (the sign-in may have changed).
    let step = if place.problem.is_some() { place.act(ForgeAction::Retry, &env, now_ms()) } else { place.reload(&env, now_ms()) };
    run_step(st, info, app, step, false);
}

/// The accounts pages, read again (the page they are on stays).
fn reload_accounts(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let env = accounts_env(st);
    let Some(page) = st.repo.accounts.as_mut() else {
        return;
    };
    let step = page.reload(&env, now_ms());
    run_step(st, info, app, step, true);
}

/// The environment of the jobs, made once.
fn env_of(st: &mut AppState) -> ForgeEnv {
    st.repo.env.get_or_insert_with(|| make_env(&st.data_root)).clone()
}

/// What a click of the page asks.
fn act(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, action: ForgeAction) -> bool {
    if st.repo.on_accounts {
        return act_accounts(st, info, app, action);
    }
    let env = env_of(st);
    let Some(place) = st.repo.place.as_mut() else {
        return false;
    };
    let step = place.act(action, &env, now_ms());
    run_step(st, info, app, step, false)
}

/// What a click of the accounts pages asks.
fn act_accounts(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, action: ForgeAction) -> bool {
    let env = accounts_env(st);
    let Some(page) = st.repo.accounts.as_mut() else {
        return false;
    };
    let step = page.act(action, &env, now_ms());
    run_step(st, info, app, step, true)
}

/// The accounts pages in front, `action` their first step (the page is made at the first one). `OpenAccounts` shows the list.
fn enter_accounts(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, action: ForgeAction) -> bool {
    let env = accounts_env(st);
    st.repo.on_accounts = true;
    let remote = st.repo.place.as_ref().map(|p| p.remote.clone());
    let root = st.repo.root.clone();
    let page = st.repo.accounts.get_or_insert_with(|| AccountsPage::new(can_run_programs()));
    // The repository of the window is what the Git page lists and what the migration is about.
    if let Some(remote) = remote {
        page.set_repos(vec![RepoRow { host: remote.host.clone(), path: remote.repo_path() }]);
        if page.target.as_ref().map(|target| &target.remote) != Some(&remote) {
            page.set_target(root.map(|root| MigrateTarget { remote, folder: root.display().to_string() }));
        }
    }
    let step = page.act(action, &env, now_ms());
    run_step(st, info, app, step, true);
    true
}

/// Whether this device starts programs (`git`, `gh`, `glab`): a phone does not.
const fn can_run_programs() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios"))
}

/// The environment of the accounts pages: the place's, the user's own programs and the git configuration in the home
/// folder (a phone has neither).
fn accounts_env(st: &mut AppState) -> AccountsEnv {
    let forge = env_of(st);
    let programs = can_run_programs();
    let spawner: Option<Arc<dyn Spawner>> = programs.then(|| Arc::new(ProcessSpawner::default()) as Arc<dyn Spawner>);
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let git_config: Option<Arc<dyn ConfigStore>> =
        home.filter(|_| programs).map(|home| Arc::new(ConfigFile::in_home(&home)) as Arc<dyn ConfigStore>);
    AccountsEnv { forge, spawner, git_config }
}

/// Does what a [`Step`] says; whether the window is built again.
fn run_step(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, step: Step, from_accounts: bool) -> bool {
    let mut redraw = step.redraw;
    if let Some(text) = step.copy {
        commands::to_clipboard(st, info, &text);
        st.notice = t("azcode-repo-copied");
        redraw = true;
    }
    if let Some(job) = step.job {
        spawn(st, info, app, job);
    }
    // An action the accounts pages leave over has nowhere to go: the place's steps are not theirs.
    if let Some(action) = step.outward.filter(|_| !from_accounts) {
        redraw |= outward(st, info, app, action);
    }
    redraw
}

/// An action the place leaves to the app: what AzCode can do with it. Whether the window is built again.
///
/// A file of the repository opens from the working tree when it is there; the clone address goes to the clipboard (the
/// folder is a clone already); a release and a new issue open on the forge's website. The steps of the account pages
/// say how to sign in with `gh` or `glab`, whose login the connection uses as its second door.
fn outward(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, action: ForgeAction) -> bool {
    let Some((host, path)) = st.repo.place.as_ref().map(|p| (p.remote.host.clone(), p.remote.repo_path())) else {
        return false;
    };
    match action {
        ForgeAction::OpenFile(file) => {
            let local = st.repo.root.as_ref().map(|root| root.join(&file));
            match local.filter(|p| p.is_file()) {
                Some(local) => {
                    st.repo.shown = false;
                    commands::open_path(st, info, app, &local);
                }
                None => st.notice = t_args("azcode-repo-no-local-file", &[("path", Arg::from(file.as_str()))]),
            }
            true
        }
        ForgeAction::Clone => {
            let address = format!("https://{host}/{path}.git");
            commands::to_clipboard(st, info, &address);
            st.notice = t_args("azcode-repo-clone-copied", &[("address", Arg::from(address.as_str()))]);
            true
        }
        ForgeAction::OpenRelease(tag) => open_web(st, &origin::web_url(&host, &path, Web::Release(&tag))),
        ForgeAction::OpenReleases => open_web(st, &origin::web_url(&host, &path, Web::Releases)),
        ForgeAction::NewItem => open_web(st, &origin::web_url(&host, &path, Web::NewIssue)),
        // The editor does not say its folder is a place to check out into (see `Place::set_local`), so
        // the button is not there and this does not arrive.
        ForgeAction::Checkout(_) => false,
        // A key press in a field of the accounts pages goes to them straight (see `act`).
        ForgeAction::Typed(..) => false,
        // The account steps: sign in, add, sign out, the Git page, the migration.
        other => enter_accounts(st, info, app, other),
    }
}

/// `address` in the browser; the notice says which, or why not.
fn open_web(st: &mut AppState, address: &str) -> bool {
    st.notice = match azul_appkit::files::open_external(address) {
        Ok(()) => t_args("azcode-repo-opened", &[("address", Arg::from(address))]),
        Err(why) => t_args("azcode-repo-open-failed", &[("why", Arg::from(why.as_str()))]),
    };
    true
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
    let Some((job, generation, on_done)) =
        init.downcast_mut::<JobInit>().and_then(|mut i| Some((i.job.take()?, i.generation, i.on_done)))
    else {
        return;
    };
    // Blocks: the connection (the keyring, a CLI) and the request.
    let done = job.run();
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(JobReply { generation, done: Some(done) }),
    )));
}

/// `job` on an azul Thread; [`on_job_done`] takes what it brings back.
fn spawn(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, job: Job) {
    st.repo.jobs += 1;
    let generation = match &job {
        Job::Repo(_) => Some(st.repo.generation),
        Job::Accounts(_) => None,
    };
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit { job: Some(job), generation, on_done: on_job_done }),
            app.clone(),
            job_thread,
        ),
    );
}

/// A job came back, on the UI thread: the place takes the answer (one for another place is dropped).
extern "C" fn on_job_done(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some((generation, done)) = msg.downcast_mut::<JobReply>().map(|mut r| (r.generation, r.done.take())) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    st.repo.jobs = st.repo.jobs.saturating_sub(1);
    if generation.is_some_and(|g| g != st.repo.generation) {
        return Update::DoNothing;
    }
    let Some(done) = done else {
        return Update::DoNothing;
    };
    // Each controller takes the answer of its own jobs.
    let redraw = if matches!(done, Done::Accounts(_)) {
        st.repo.accounts.as_mut().is_some_and(|page| page.finish(done))
    } else {
        st.repo.place.as_mut().is_some_and(|place| place.finish(done))
    };
    if redraw && st.repo.shown {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// What a click in the page's views says (the handler of their [`Bound`]).
fn on_forge_action(app: &mut RefAny, action: ForgeAction, info: &mut CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if act(&mut guard, info, &handle, action) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

// ==== The page ====

/// The page: its title row (Accounts, Reload, Close) over the views of the place, or over the sentence that says why there
/// is none; or, with the accounts pages in front, the title row (Back, Reload, Close) over them.
#[must_use]
pub fn page(app: &RefAny, st: &AppState) -> Dom {
    let compact = st.compact;
    let size = if compact { phone::TOUCH } else { 22.0 };
    let wide = !compact && ui::editor_size(st).0 >= WIDE_FROM;
    let bound = Bound::new(app, on_forge_action);
    let accounts = st.repo.accounts.as_ref().filter(|_| st.repo.on_accounts);
    let (title, body) = match (accounts, &st.repo.place, st.repo.why) {
        (Some(page), _, _) => (t("azcode-repo-accounts"), accounts_page_dom(page, now_ms(), wide, &bound)),
        (None, Some(place), _) => {
            let title = t_args(
                "azcode-repo-title",
                &[("repo", Arg::from(place.remote.repo_path().as_str())), ("host", Arg::from(place.remote.host.as_str()))],
            );
            (title, place_dom(place, now_ms(), wide, &bound))
        }
        (None, None, why) => {
            let key = why.map_or("azcode-repo-why-no-folder", Why::key);
            (t("azcode-repo-tab"), ui::label(key, "font-size: 13px; padding: 16px 20px; white-space: normal;").with_id(ids::REPO_WHY))
        }
    };
    let first = if accounts.is_some() {
        // Back to the repository: the tab's own action.
        ui::icon_button_sized(ids::REPO_BACK, "arrow_back", "azcode-repo-back", app.clone(), on_show, size)
    } else {
        ui::icon_button_sized(ids::REPO_ACCOUNTS, "manage_accounts", "azcode-repo-accounts", app.clone(), on_accounts, size)
    };
    let buttons = vec![
        first,
        ui::icon_button_sized(ids::REPO_RELOAD, "refresh", "azcode-repo-reload", app.clone(), on_reload, size),
        ui::icon_button_sized(ids::REPO_CLOSE, "close", "azcode-repo-hide", app.clone(), on_close, size),
    ];
    let title_row = ui::side_title_sized(&title, buttons, if compact { phone::TOUCH } else { 35.0 });
    Dom::create_div()
        .with_id(ids::REPO_PAGE)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(title_row)
        .with_child(body)
}

/// The page's tab in the strip over the editor: in front while the page is.
#[must_use]
pub fn tab(app: &RefAny) -> Dom {
    ui::clickable(
        ids::REPO_TAB,
        &format!(
            "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; padding: 0px 12px; cursor: pointer; \
             border-right: 1px solid {}; border-top: 1px solid var(--az-accent, #0078D4); \
             border-bottom: 1px solid transparent; @theme(flora) {{ border-top: 1px solid system:accent; }}",
            ui::RULE
        ),
        "azcode-repo-tab",
        AccessibilityRole::PageTab,
        app.clone(),
        on_show,
    )
    .with_class(ids::TAB_CLASS)
    .with_class(ids::TAB_ACTIVE_CLASS)
    .with_child(Dom::create_icon("cloud").with_css(format!("font-size: 16px; padding-right: 6px; {}", ui::SOFT_GLYPH)))
    .with_child(ui::label("azcode-repo-tab", "font-size: 13px; white-space: nowrap;"))
}

extern "C" fn on_show(mut data: RefAny, mut info: CallbackInfo) -> Update {
    ui::with_state(&mut data, &mut info, |st, info, app| run(st, info, app, RepoCommand::Show))
}

extern "C" fn on_accounts(mut data: RefAny, mut info: CallbackInfo) -> Update {
    ui::with_state(&mut data, &mut info, |st, info, app| {
        enter_accounts(st, info, app, ForgeAction::OpenAccounts);
    })
}

extern "C" fn on_reload(mut data: RefAny, mut info: CallbackInfo) -> Update {
    ui::with_state(&mut data, &mut info, |st, info, app| run(st, info, app, RepoCommand::Reload))
}

extern "C" fn on_close(mut data: RefAny, mut info: CallbackInfo) -> Update {
    ui::with_state(&mut data, &mut info, |st, info, app| run(st, info, app, RepoCommand::Hide))
}

#[cfg(test)]
#[path = "repo_test.rs"]
mod tests;
