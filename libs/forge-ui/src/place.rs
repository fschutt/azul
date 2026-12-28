//! The place: the state of one repository's views and what a click does to it.
//!
//! The views are plain functions of view states. An app that embeds them needs one more thing: the
//! controller. This is it, and it knows nothing about windows or threads.
//!
//! - [`Place`] holds the state of every tab of one repository.
//! - [`Place::act`] takes an [`Action`], changes the state and says what the app has to do next
//!   in a [`Step`]: draw again, copy a text, hand an action to the app's own pages, or run a
//!   [`Job`].
//! - [`Job::run`] blocks. The app runs it on a thread of its own (any kind) and hands the
//!   [`Done`] it returns to [`Place::finish`] on the UI thread.
//!
//! A job connects first, through [`azul_forge::connect`]: the account the mapping chose and its
//! first door that works. The connection is kept between jobs ([`Done`] carries it back), so a
//! click costs one request, not a new sign-in check. Several accounts that fit are a question
//! ([`Place::ask`]) the app answers with [`Action::PickAccount`]. A rejected sign-in and a host
//! that does not answer end in the source strip's words, not in a crash.
//!
//! A job that is outrun by a newer click is dropped when it comes back; its connection is kept.

use std::sync::Arc;

use azul_forge::{
    accounts::{AccountId, GrantStore, IndexFile, Refresher},
    connect::{Connector, DoorMaker, Outcome, Reach},
    error::ForgeError,
    mapping::{choose_for_repo, Choice},
    model::{ForgeKind, ItemKind},
    provider::{ItemFilter, Provider, RepoPath, StateFilter},
    remote_url::RemoteRef,
};

use crate::{
    accounts_page::{AccountsDone, AccountsJob},
    action::{Action, Field},
    actions::{load_actions, ActionsRequest, ActionsView, LogState},
    change::{ChangeParts, PrTab},
    code::{parent_of, CodeView},
    compose::{create_then_load, Composer, CreateRequest, Created},
    commit::{load_commit, CommitRequest, CommitView},
    commits::{load_commits, CommitsRequest, CommitsView, Since},
    items::{load_items, ItemsRequest, ItemsView},
    loader::{load_code, CodeRequest},
    page::{load_page, PageRequest, PageView},
    strip::Source,
    tabs::RepoTab,
    write_ui::{run_then_load, write_then_load, Offers, RunOp, RunWrite, WriteOp, WriteRequest},
};

/// What the app owns so that a job can open a repository: the account index, the grants, the doors.
/// Cheap to clone; every job gets its own copy.
#[derive(Clone)]
pub struct ForgeEnv {
    pub index: IndexFile,
    pub grants: GrantStore,
    pub doors: Arc<dyn DoorMaker>,
    /// Renews a token near its end; `None` when no sign-in of this build can.
    pub refresher: Option<Arc<dyn Refresher>>,
    /// Reads the copy of a repository's issues and pull requests that its own refs hold; `None`
    /// where the device has no git (a phone).
    pub copy: Option<Arc<dyn CopyOpener>>,
}

/// The copy of the issues and pull requests in a repository's own refs, opened for reading.
pub struct OpenedCopy {
    /// Answers the lists and the item page from the copy; the rest is not found.
    pub provider: Box<dyn Provider + Send>,
    /// When the host was last read into the copy (UTC milliseconds); `None` when never.
    pub drained_ms: Option<i64>,
}

impl std::fmt::Debug for OpenedCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedCopy").field("drained_ms", &self.drained_ms).finish_non_exhaustive()
    }
}

/// How an app reads the copy in a folder. It is the app's part because only the app knows how the
/// device runs git.
pub trait CopyOpener: Send + Sync {
    /// Reads the copy of `remote` that the repository in `folder` holds. `forge` is the kind of
    /// host that answered before, when one did. A repository with no copy yet answers with an
    /// empty one. Blocks: a worker thread calls it.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Store`] when the refs cannot be read; [`ForgeError::Limit`] for a host of no
    /// known kind.
    fn open(&self, remote: &RemoteRef, folder: &str, forge: Option<ForgeKind>) -> Result<OpenedCopy, ForgeError>;
}

impl std::fmt::Debug for ForgeEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForgeEnv").finish_non_exhaustive()
    }
}

/// Which screen of the repository is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Code,
    /// The commits of the branch shown.
    Commits,
    /// One commit ([`Place::commit_sha`]).
    Commit,
    Issues,
    Pulls,
    /// One issue (its number).
    Issue(u64),
    /// One pull request (its number).
    Pull(u64),
    Actions,
}

impl Screen {
    /// The tab the screen belongs to.
    #[must_use]
    pub fn tab(self) -> RepoTab {
        match self {
            Screen::Code | Screen::Commits | Screen::Commit => RepoTab::Code,
            Screen::Issues | Screen::Issue(_) => RepoTab::Issues,
            Screen::Pulls | Screen::Pull(_) => RepoTab::Pulls,
            Screen::Actions => RepoTab::Actions,
        }
    }
}

/// What a job asks the provider for. The source is filled in by the job once it is connected.
#[derive(Debug, Clone)]
enum Request {
    Code(CodeRequest),
    Commits(CommitsRequest),
    MoreCommits(CommitsRequest),
    Commit(CommitRequest),
    Items(ItemsRequest),
    MoreItems(ItemsRequest),
    Page(PageRequest),
    Actions(ActionsRequest),
    /// A change to an item, then the page again.
    Write(WriteRequest),
    /// A change to a run, then the runs again.
    RunOp(RunWrite),
    /// A new issue or pull request, then its page.
    Create(CreateRequest),
}

/// What a job found.
#[derive(Debug, Clone)]
enum Loaded {
    Code(CodeView),
    Commits(CommitsView),
    MoreCommits(CommitsView),
    Commit(CommitView),
    Items(ItemsView),
    MoreItems(ItemsView),
    Page(PageView),
    Actions(ActionsView),
    /// The page after a write: its error says what the host refused.
    Wrote(PageView),
    /// The runs after a change to one: the error says what the host refused.
    Ran(ActionsView),
    /// The item that was created, with its page.
    Created(Box<Created>),
    /// The host did not create the item; the form says why.
    Refused(ForgeError),
}

/// Work for a thread: connect, ask, give the connection back. Made by [`Place::act`].
pub struct RepoJob {
    serial: u64,
    request: Request,
    remote: RemoteRef,
    /// The account the person picked from a question; `None` lets the mapping choose.
    chosen: Option<AccountId>,
    env: ForgeEnv,
    link: Option<Reach>,
    /// Read the copy in `folder` and not the host.
    copy: bool,
    copy_link: Option<OpenedCopy>,
    folder: Option<String>,
    /// The kind of host that answered before; the copy is named after it.
    forge: Option<ForgeKind>,
    now_ms: i64,
}

impl std::fmt::Debug for RepoJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RepoJob")
            .field("serial", &self.serial)
            .field("request", &self.request)
            .field("connected", &self.link.is_some())
            .finish_non_exhaustive()
    }
}

/// Why a job found nothing.
#[derive(Debug)]
pub(crate) enum Blocked {
    /// Several accounts fit.
    Ask(Vec<AccountId>),
    /// The repository could not be opened.
    Failed {
        error: ForgeError,
        account: Option<AccountId>,
    },
}

/// What a job brings back. Hand it to [`Place::finish`].
pub struct RepoDone {
    serial: u64,
    result: Result<Loaded, Blocked>,
    source: Option<Source>,
    link: Option<Reach>,
    copy_link: Option<OpenedCopy>,
}

impl std::fmt::Debug for RepoDone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RepoDone")
            .field("serial", &self.serial)
            .field("ok", &self.result.is_ok())
            .finish_non_exhaustive()
    }
}

/// The source strip's words for what the connection is.
pub(crate) fn source_of(reach: &Reach, now_ms: i64) -> Source {
    Source::live(
        &reach.host,
        reach.login.as_deref(),
        reach.door,
        &reach.provider.rate(),
        now_ms,
    )
}

fn fetch(provider: &mut dyn Provider, request: &Request) -> Loaded {
    match request {
        Request::Code(r) => Loaded::Code(load_code(provider, r)),
        Request::Commits(r) => Loaded::Commits(load_commits(provider, r)),
        Request::MoreCommits(r) => Loaded::MoreCommits(load_commits(provider, r)),
        Request::Commit(r) => Loaded::Commit(load_commit(provider, r)),
        Request::Items(r) => Loaded::Items(load_items(provider, r)),
        Request::MoreItems(r) => Loaded::MoreItems(load_items(provider, r)),
        Request::Page(r) => Loaded::Page(load_page(provider, r)),
        Request::Actions(r) => Loaded::Actions(load_actions(provider, r)),
        Request::Write(r) => Loaded::Wrote(write_then_load(provider, r)),
        Request::RunOp(r) => Loaded::Ran(run_then_load(provider, r)),
        Request::Create(r) => match create_then_load(provider, r) {
            Ok(created) => Loaded::Created(Box::new(created)),
            Err(error) => Loaded::Refused(error),
        },
    }
}

/// Says which controls a page offers: what the host's flags allow, for the sign-in the page was
/// read with.
fn stamp_offers(loaded: &mut Loaded, reach: &mut Reach) {
    match loaded {
        Loaded::Page(view) | Loaded::Wrote(view) => {
            view.offers = Offers::of(reach.forge, &view.source, reach.provider.writer().is_some());
        }
        Loaded::Actions(view) | Loaded::Ran(view) => {
            view.offers = Offers::of(reach.forge, &view.source, reach.provider.writer().is_some());
        }
        Loaded::Created(created) => {
            let page = &mut created.page;
            page.offers = Offers::of(reach.forge, &page.source, reach.provider.writer().is_some());
        }
        _ => {}
    }
}

fn with_source(request: &mut Request, source: &Source) {
    let slot = match request {
        Request::Code(r) => &mut r.source,
        Request::Commits(r) | Request::MoreCommits(r) => &mut r.source,
        Request::Commit(r) => &mut r.source,
        Request::Items(r) | Request::MoreItems(r) => &mut r.source,
        Request::Page(r) => &mut r.source,
        Request::Actions(r) => &mut r.source,
        Request::Write(r) => &mut r.page.source,
        Request::RunOp(r) => &mut r.actions.source,
        Request::Create(r) => &mut r.page.source,
    };
    *slot = source.clone();
}

impl ForgeEnv {
    /// Opens `remote`. The account that fails is named, so the strip can say whose sign-in it is.
    pub(crate) fn connect(
        &self,
        remote: &RemoteRef,
        chosen: Option<&AccountId>,
        now_ms: i64,
    ) -> Result<Outcome, Blocked> {
        let index = self.index.read().map_err(|error| Blocked::Failed {
            error,
            account: None,
        })?;
        let connector = Connector {
            index: &index,
            grants: &self.grants,
            doors: self.doors.as_ref(),
            refresher: self.refresher.as_deref(),
        };
        let account = match chosen {
            Some(id) => Some(id.clone()),
            None => match choose_for_repo(&index, remote) {
                Choice::Account { id, .. } => Some(id),
                _ => None,
            },
        };
        let result = match chosen {
            Some(id) => connector.reach_account(id, now_ms).map(Outcome::Reached),
            None => connector.reach(remote, now_ms),
        };
        result.map_err(|error| Blocked::Failed { error, account })
    }
}

impl RepoJob {
    /// Connects when there is no connection yet, asks, and gives the connection back. Blocks: run
    /// it on a worker, never in a callback of the window.
    #[must_use]
    pub fn run(mut self) -> RepoDone {
        let serial = self.serial;
        if self.copy {
            return self.run_copy();
        }
        let mut reach = match self.link.take() {
            Some(reach) => reach,
            None => match self
                .env
                .connect(&self.remote, self.chosen.as_ref(), self.now_ms)
            {
                Ok(Outcome::Reached(reach)) => reach,
                Ok(Outcome::Ambiguous(ids)) => {
                    return RepoDone {
                        serial,
                        result: Err(Blocked::Ask(ids)),
                        source: None,
                        link: None,
                        copy_link: None,
                    }
                }
                Err(blocked) => {
                    return RepoDone {
                        serial,
                        result: Err(blocked),
                        source: None,
                        link: None,
                        copy_link: None,
                    }
                }
            },
        };
        let source = source_of(&reach, self.now_ms);
        with_source(&mut self.request, &source);
        let mut loaded = fetch(reach.provider.as_mut(), &self.request);
        stamp_offers(&mut loaded, &mut reach);
        // A repository that answered is remembered with its account. The index being unwritable
        // must not take the page away, so a failure here is let go.
        if self.chosen.is_none() && reach.account.is_some() {
            let _ = reach.remember(&self.env.index, &self.remote, self.now_ms);
        }
        RepoDone {
            serial,
            result: Ok(loaded),
            source: Some(source),
            link: Some(reach),
            copy_link: None,
        }
    }

    /// The same for the copy in the repository's own refs: opened when it is not yet, asked, given back.
    fn run_copy(mut self) -> RepoDone {
        let serial = self.serial;
        let failed = |error: ForgeError| RepoDone {
            serial,
            result: Err(Blocked::Failed { error, account: None }),
            source: None,
            link: None,
            copy_link: None,
        };
        let mut copy = match self.copy_link.take() {
            Some(copy) => copy,
            None => {
                let (Some(opener), Some(folder)) = (self.env.copy.as_ref(), self.folder.as_ref()) else {
                    return failed(ForgeError::Limit(String::from("this device has no folder to read a copy from")));
                };
                match opener.open(&self.remote, folder, self.forge) {
                    Ok(copy) => copy,
                    Err(error) => return failed(error),
                }
            }
        };
        let source = Source::Offline { host: self.remote.host.clone(), drained_ms: copy.drained_ms };
        with_source(&mut self.request, &source);
        let loaded = fetch(copy.provider.as_mut(), &self.request);
        RepoDone {
            serial,
            result: Ok(loaded),
            source: Some(source),
            link: None,
            copy_link: Some(copy),
        }
    }
}

/// Work for a thread: connect, ask, give the connection back; or a step of the accounts pages.
/// Made by [`Place::act`] or [`crate::accounts_page::AccountsPage::act`]. Blocks: run it on a
/// thread of the app's own, never in a callback of the window.
#[derive(Debug)]
pub enum Job {
    Repo(Box<RepoJob>),
    Accounts(Box<AccountsJob>),
}

impl Job {
    /// Runs the work and returns what it found. Hand the [`Done`] to the `finish` of the page
    /// that made the job.
    #[must_use]
    pub fn run(self) -> Done {
        match self {
            Job::Repo(job) => Done::Repo(Box::new(job.run())),
            Job::Accounts(job) => Done::Accounts(Box::new(job.run())),
        }
    }
}

/// What a [`Job`] brings back. It is `Send`.
#[derive(Debug)]
pub enum Done {
    Repo(Box<RepoDone>),
    Accounts(Box<AccountsDone>),
}

/// What the app does after an action.
#[derive(Debug, Default)]
pub struct Step {
    /// The window is built again.
    pub redraw: bool,
    /// Work for a thread; its [`Done`] comes back through [`Place::finish`].
    pub job: Option<Job>,
    /// A text for the clipboard (a commit id).
    pub copy: Option<String>,
    /// An action of the app's own pages (accounts, mapping, the migration, a release, the clone
    /// dialog). The place leaves it alone.
    pub outward: Option<Action>,
}

impl Step {
    pub(crate) fn draw() -> Step {
        Step {
            redraw: true,
            ..Step::default()
        }
    }
}

/// The state of one repository's views.
#[derive(Debug)]
pub struct Place {
    pub remote: RemoteRef,
    pub repo: RepoPath,
    /// What the strip says; set by the jobs.
    pub source: Source,
    pub screen: Screen,
    /// The branch, tag or commit the person picked; `None` is the default branch.
    pub rev: Option<String>,
    /// The folder of the file table.
    pub path: String,
    pub code: CodeView,
    pub commits: CommitsView,
    pub commit: CommitView,
    /// The commit of the Commit screen, and what was typed in the commits search field.
    pub commit_sha: String,
    pub commit_search: String,
    /// The comment being written on the page of an item.
    pub comment: String,
    /// The label, assignee or reviewer being named on the page of an item.
    pub name: String,
    /// The form for a new issue or pull request, while one is open.
    pub compose: Option<Composer>,
    /// What the connection of the last answer allows: whether the list's button opens a form.
    pub offers: Offers,
    /// The folder of this repository on this computer. The app says so with [`Place::set_folder`]:
    /// a pull request can then be checked out, and the copy in the folder's refs can be read.
    pub folder: Option<String>,
    /// The app can read the copy: the strip offers it.
    pub copy_offered: bool,
    /// The app can check out a pull request into the folder: the page offers it.
    pub checkout: bool,
    /// The views read the copy and not the host.
    pub use_copy: bool,
    /// The kind of host that answered last; `None` before the first answer.
    pub forge: Option<ForgeKind>,
    pub items: ItemsView,
    pub page: PageView,
    pub actions: ActionsView,
    pub pr_tab: PrTab,
    pub file: Option<String>,
    pub viewed: Vec<String>,
    pub run: Option<String>,
    pub job: Option<String>,
    /// Several accounts fit this repository: the app asks which one, once.
    pub ask: Option<Vec<AccountId>>,
    /// The account the person picked for this repository.
    pub chosen: Option<AccountId>,
    /// The repository could not be opened. The strip says why; the views are as they were.
    pub problem: Option<ForgeError>,
    link: Option<Reach>,
    copy_link: Option<OpenedCopy>,
    serial: u64,
}

fn empty_code(source: &Source) -> CodeView {
    CodeView {
        source: source.clone(),
        repo: azul_forge::model::Repo::default(),
        rev: String::new(),
        branches: Vec::new(),
        tags: Vec::new(),
        path: String::new(),
        rows: Vec::new(),
        latest: None,
        commit_total: None,
        readme: None,
        readme_open: false,
        languages: Vec::new(),
        release: None,
        release_total: None,
        loading: true,
        error: None,
    }
}

impl Place {
    /// A place for `remote`, on the Code screen, with nothing loaded. Call [`Place::reload`] to
    /// start the first load.
    #[must_use]
    pub fn new(remote: RemoteRef) -> Place {
        let repo = RepoPath::new(&remote.owner(), remote.name());
        let source = Source::Offline {
            host: remote.host.clone(),
            drained_ms: None,
        };
        Place {
            repo,
            code: empty_code(&source),
            commits: CommitsView {
                source: source.clone(),
                rev: String::new(),
                branches: Vec::new(),
                tags: Vec::new(),
                commits: Vec::new(),
                checks: std::collections::BTreeMap::new(),
                next_page: None,
                user: None,
                since: Since::Any,
                search: String::new(),
                loading: true,
                error: None,
            },
            commit: CommitView {
                source: source.clone(),
                sha: String::new(),
                detail: None,
                checks: Vec::new(),
                loading: true,
                error: None,
            },
            commit_sha: String::new(),
            commit_search: String::new(),
            comment: String::new(),
            name: String::new(),
            compose: None,
            offers: Offers::default(),
            folder: None,
            copy_offered: false,
            checkout: false,
            use_copy: false,
            forge: None,
            items: ItemsView {
                source: source.clone(),
                kind: ItemKind::Issue,
                filter: ItemFilter::default(),
                items: Vec::new(),
                next_page: None,
                loading: true,
                error: None,
            },
            page: PageView {
                source: source.clone(),
                kind: ItemKind::Issue,
                number: 0,
                item: None,
                comments: Vec::new(),
                reviews: Vec::new(),
                checks: Vec::new(),
                comments_cut: false,
                tab: PrTab::Conversation,
                parts: ChangeParts::default(),
                file: None,
                viewed: Vec::new(),
                loading: true,
                error: None,
                offers: Offers::default(),
                draft: String::new(),
                name: String::new(),
            },
            actions: ActionsView {
                source: source.clone(),
                runs: Vec::new(),
                next_page: None,
                run: None,
                jobs: Vec::new(),
                job: None,
                log: LogState::None,
                toggled: Vec::new(),
                loading: true,
                error: None,
                offers: Offers::default(),
            },
            source,
            remote,
            screen: Screen::Code,
            rev: None,
            path: String::new(),
            pr_tab: PrTab::Conversation,
            file: None,
            viewed: Vec::new(),
            run: None,
            job: None,
            ask: None,
            chosen: None,
            problem: None,
            link: None,
            copy_link: None,
            serial: 0,
        }
    }

    /// The request that fills the screen shown.
    fn request_for_screen(&self, now_ms: i64) -> Request {
        let repo = self.repo.clone();
        let source = self.source.clone();
        match self.screen {
            Screen::Code => Request::Code(CodeRequest {
                repo,
                rev: self.rev.clone(),
                path: self.path.clone(),
                source,
                now_ms,
            }),
            Screen::Commits => Request::Commits(CommitsRequest {
                repo,
                rev: self.rev.clone(),
                page: 1,
                source,
                now_ms,
            }),
            Screen::Commit => Request::Commit(CommitRequest {
                repo,
                sha: self.commit_sha.clone(),
                source,
                now_ms,
            }),
            Screen::Issues | Screen::Pulls => Request::Items(ItemsRequest {
                repo,
                kind: if self.screen == Screen::Issues {
                    ItemKind::Issue
                } else {
                    ItemKind::Change
                },
                filter: ItemFilter {
                    state: self.items.filter.state,
                    ..ItemFilter::default()
                },
                page: 1,
                source,
                now_ms,
            }),
            Screen::Issue(number) | Screen::Pull(number) => Request::Page(PageRequest {
                repo,
                kind: if matches!(self.screen, Screen::Issue(_)) {
                    ItemKind::Issue
                } else {
                    ItemKind::Change
                },
                number,
                tab: self.pr_tab,
                file: self.file.clone(),
                viewed: self.viewed.clone(),
                source,
                now_ms,
            }),
            Screen::Actions => Request::Actions(ActionsRequest {
                repo,
                branch: None,
                run: self.run.clone(),
                job: self.job.clone(),
                source,
                now_ms,
            }),
        }
    }

    /// Makes the job for `request`. The newest job is the only one whose answer counts.
    fn job_for(&mut self, request: Request, env: &ForgeEnv, now_ms: i64) -> Job {
        self.serial += 1;
        Job::Repo(Box::new(RepoJob {
            serial: self.serial,
            request,
            remote: self.remote.clone(),
            chosen: self.chosen.clone(),
            env: env.clone(),
            link: if self.use_copy { None } else { self.link.take() },
            copy: self.use_copy,
            copy_link: if self.use_copy { self.copy_link.take() } else { None },
            folder: self.folder.clone(),
            forge: self.forge,
            now_ms,
        }))
    }

    /// Says where the folder of this repository is on this computer (`None`: nowhere), whether the
    /// app can read the copy in its refs (the strip then offers it), and whether it can check out a
    /// pull request there (the page then has a Check out button, and a click on it is an `outward`
    /// step for the app).
    pub fn set_folder(&mut self, folder: Option<String>, copy: bool, checkout: bool) {
        self.copy_offered = copy && folder.is_some();
        self.checkout = checkout && folder.is_some();
        self.page.offers.checkout = self.checkout;
        self.folder = folder;
    }

    /// Asks again for what the screen shows. The old content stays until the answer comes.
    pub fn reload(&mut self, env: &ForgeEnv, now_ms: i64) -> Step {
        match self.screen {
            Screen::Code => self.code.loading = true,
            Screen::Commits => self.commits.loading = true,
            Screen::Commit => self.commit.loading = true,
            Screen::Issues | Screen::Pulls => self.items.loading = true,
            Screen::Issue(_) | Screen::Pull(_) => self.page.loading = true,
            Screen::Actions => self.actions.loading = true,
        }
        let request = self.request_for_screen(now_ms);
        let job = self.job_for(request, env, now_ms);
        Step {
            redraw: true,
            job: Some(job),
            ..Step::default()
        }
    }

    /// What a click does. The app calls this on the UI thread and acts on the [`Step`]:
    /// builds the window again when `redraw`, runs `job` on a thread, copies `copy`, and handles
    /// `outward` itself.
    pub fn act(&mut self, action: Action, env: &ForgeEnv, now_ms: i64) -> Step {
        // Typing keeps the text and builds nothing: a new window would empty the field.
        if let Action::Typed(field, text) = &action {
            if *field == Field::CommitSearch {
                self.commit_search = text.with(str::to_string);
                return Step::default();
            }
            if *field == Field::Comment {
                self.comment = text.with(str::to_string);
                return Step::default();
            }
            if *field == Field::Name {
                self.name = text.with(str::to_string);
                self.page.name = self.name.clone();
                return Step::default();
            }
            if let Some(form) = self.compose.as_mut() {
                if text.with(|text| form.set(*field, text)) {
                    return Step::default();
                }
            }
            return Step {
                outward: Some(action),
                ..Step::default()
            };
        }
        // What only changes what is shown from what is loaded.
        match &action {
            Action::SetCommitUser(user) => {
                self.commits.user = user.clone();
                return Step::draw();
            }
            Action::SetCommitSince(since) => {
                self.commits.since = *since;
                return Step::draw();
            }
            Action::ApplyCommitSearch => {
                self.commits.search = self.commit_search.clone();
                return Step::draw();
            }
            Action::ToggleGroup(group) => {
                self.actions.toggle(*group);
                return Step::draw();
            }
            Action::UseCopy => {
                if !self.copy_offered || self.use_copy {
                    return Step::default();
                }
                self.use_copy = true;
                self.copy_link = None;
                self.problem = None;
                self.compose = None;
                // The copy holds the issues and the pull requests, nothing else.
                if !matches!(self.screen, Screen::Issues | Screen::Pulls | Screen::Issue(_) | Screen::Pull(_)) {
                    self.screen = Screen::Issues;
                }
                return self.reload(env, now_ms);
            }
            Action::UseHost => {
                if !self.use_copy {
                    return Step::default();
                }
                self.use_copy = false;
                self.copy_link = None;
                self.problem = None;
                return self.reload(env, now_ms);
            }
            Action::Checkout(number) => {
                // The app does it, in the folder: the place only says which pull request.
                let asked = matches!(self.screen, Screen::Pull(open) if open == *number);
                if !self.checkout || !asked {
                    return Step::default();
                }
                return Step {
                    outward: Some(Action::Checkout(*number)),
                    ..Step::default()
                };
            }
            Action::NewItem => {
                let kind = match self.screen {
                    Screen::Issues => ItemKind::Issue,
                    Screen::Pulls => ItemKind::Change,
                    _ => return Step::default(),
                };
                let allowed = match kind {
                    ItemKind::Issue => self.offers.create_issue,
                    ItemKind::Change => self.offers.create_change,
                };
                // A host or a sign-in that cannot write: the website's own form.
                if !allowed {
                    return Step {
                        outward: Some(Action::NewItem),
                        ..Step::default()
                    };
                }
                if self.compose.as_ref().is_none_or(|form| form.kind != kind) {
                    self.compose = Some(Composer::new(kind, &self.code.repo.default_branch));
                }
                return Step::draw();
            }
            Action::CancelCompose => {
                self.compose = None;
                return Step::draw();
            }
            Action::ToggleComposeDraft => {
                if let Some(form) = self.compose.as_mut() {
                    form.draft = !form.draft;
                }
                return Step::draw();
            }
            Action::SubmitCompose => {
                let Some(form) = self.compose.as_mut().filter(|form| form.ready() && !form.busy) else {
                    return Step::default();
                };
                form.busy = true;
                form.error = None;
                let request = Request::Create(CreateRequest {
                    page: PageRequest {
                        repo: self.repo.clone(),
                        kind: form.kind,
                        number: 0,
                        tab: PrTab::Conversation,
                        file: None,
                        viewed: Vec::new(),
                        source: self.source.clone(),
                        now_ms,
                    },
                    form: form.clone(),
                });
                return Step {
                    redraw: true,
                    job: Some(self.job_for(request, env, now_ms)),
                    ..Step::default()
                };
            }
            Action::Write(op) => {
                let (kind, number) = match self.screen {
                    Screen::Issue(n) => (ItemKind::Issue, n),
                    Screen::Pull(n) => (ItemKind::Change, n),
                    _ => return Step::default(),
                };
                // No control is shown without these, so a stray action does nothing.
                let needs_text = matches!(op, WriteOp::Comment | WriteOp::RequestChanges);
                let offers = &self.page.offers;
                let offered = match op {
                    WriteOp::AddLabel | WriteOp::RemoveLabel => offers.edit_labels,
                    WriteOp::AddAssignee | WriteOp::RemoveAssignee => offers.edit_assignees,
                    WriteOp::RequestReviewer => offers.request_reviewers && kind == ItemKind::Change,
                    _ => offers.any(),
                };
                // The text of a named operation is the name typed into the fields' box.
                let text = if op.is_named() { self.name.clone() } else { self.comment.clone() };
                if !offered || ((needs_text || op.is_named()) && text.trim().is_empty()) {
                    return Step::default();
                }
                let head = self
                    .page
                    .item
                    .as_ref()
                    .and_then(|i| i.change.as_ref())
                    .map(|c| c.head.sha.clone())
                    .filter(|sha| !sha.is_empty());
                let request = Request::Write(WriteRequest {
                    page: PageRequest {
                        repo: self.repo.clone(),
                        kind,
                        number,
                        tab: self.pr_tab,
                        file: self.file.clone(),
                        viewed: self.viewed.clone(),
                        source: self.source.clone(),
                        now_ms,
                    },
                    op: *op,
                    text,
                    head,
                });
                self.page.loading = true;
                return Step {
                    redraw: true,
                    job: Some(self.job_for(request, env, now_ms)),
                    ..Step::default()
                };
            }
            Action::RunOp(op) => {
                let Some(run_id) = self.actions.run.clone().filter(|_| matches!(self.screen, Screen::Actions)) else {
                    return Step::default();
                };
                // No button is shown without these, so a stray action does nothing.
                let offers = &self.actions.offers;
                let allowed = match op {
                    RunOp::RerunAll => offers.rerun_all,
                    RunOp::RerunFailed => offers.rerun_failed,
                    RunOp::Cancel => offers.cancel,
                };
                if !allowed {
                    return Step::default();
                }
                let request = Request::RunOp(RunWrite {
                    actions: ActionsRequest {
                        repo: self.repo.clone(),
                        branch: None,
                        run: Some(run_id.clone()),
                        job: self.actions.job.clone(),
                        source: self.source.clone(),
                        now_ms,
                    },
                    run_id,
                    op: *op,
                });
                self.actions.loading = true;
                return Step {
                    redraw: true,
                    job: Some(self.job_for(request, env, now_ms)),
                    ..Step::default()
                };
            }
            Action::CopySha(sha) => {
                return Step {
                    copy: Some(sha.clone()),
                    ..Step::default()
                }
            }
            Action::MoreCommits => {
                let Some(page) = self.commits.next_page else {
                    return Step::default();
                };
                let request = Request::MoreCommits(CommitsRequest {
                    repo: self.repo.clone(),
                    rev: Some(self.commits.rev.clone()),
                    page,
                    source: self.commits.source.clone(),
                    now_ms,
                });
                self.commits.loading = true;
                return Step {
                    redraw: true,
                    job: Some(self.job_for(request, env, now_ms)),
                    ..Step::default()
                };
            }
            Action::MoreItems => {
                let Some(page) = self.items.next_page else {
                    return Step::default();
                };
                let request = Request::MoreItems(ItemsRequest {
                    repo: self.repo.clone(),
                    kind: self.items.kind,
                    filter: self.items.filter.clone(),
                    page,
                    source: self.items.source.clone(),
                    now_ms,
                });
                self.items.loading = true;
                return Step {
                    redraw: true,
                    job: Some(self.job_for(request, env, now_ms)),
                    ..Step::default()
                };
            }
            _ => {}
        }
        // What changes the screen or what it is asked.
        match action {
            Action::Tab(RepoTab::Code) => self.screen = Screen::Code,
            Action::Tab(RepoTab::Issues) => self.screen = Screen::Issues,
            Action::Tab(RepoTab::Pulls) => self.screen = Screen::Pulls,
            Action::Tab(RepoTab::Actions) => self.screen = Screen::Actions,
            Action::Tab(RepoTab::Insights) => return Step::default(),
            Action::OpenCommits => self.screen = Screen::Commits,
            Action::OpenCommit(sha) => {
                self.commit_sha = sha;
                self.screen = Screen::Commit;
            }
            Action::BrowseAt(sha) => {
                self.rev = Some(sha);
                self.path = String::new();
                self.screen = Screen::Code;
            }
            Action::OpenFolder(path) => self.path = path,
            Action::GoUp => self.path = parent_of(&self.path).to_string(),
            Action::Switch(rev) => self.rev = Some(rev),
            Action::SetState(state) => self.items.filter.state = state,
            Action::OpenItem(number) => {
                self.screen = if self.screen == Screen::Pulls {
                    Screen::Pull(number)
                } else {
                    Screen::Issue(number)
                };
                self.pr_tab = PrTab::Conversation;
                self.file = None;
            }
            Action::CloseItem => {
                self.screen = if matches!(self.screen, Screen::Pull(_)) {
                    Screen::Pulls
                } else {
                    Screen::Issues
                };
                self.items.filter.state = StateFilter::Open;
            }
            Action::SetPrTab(tab) => self.pr_tab = tab,
            Action::SelectFile(path) => self.file = Some(path),
            Action::ToggleViewed(path) => {
                if let Some(at) = self.viewed.iter().position(|p| *p == path) {
                    self.viewed.remove(at);
                } else {
                    self.viewed.push(path);
                }
            }
            Action::SelectRun(id) => {
                self.run = Some(id);
                self.job = None;
                self.actions.toggled.clear();
            }
            Action::SelectJob(id) => {
                self.job = Some(id);
                self.actions.toggled.clear();
            }
            Action::PickAccount(id) => {
                self.chosen = Some(id);
                self.ask = None;
                self.problem = None;
                self.link = None;
            }
            Action::Retry => {
                self.problem = None;
                self.link = None;
            }
            other => {
                return Step {
                    outward: Some(other),
                    ..Step::default()
                }
            }
        }
        self.reload(env, now_ms)
    }

    /// Takes what a job brought back. Returns whether the window is built again. A job that a newer
    /// click outran changes nothing but keeps its connection.
    pub fn finish(&mut self, done: Done) -> bool {
        match done {
            Done::Repo(done) => self.finish_repo(*done),
            // The answer of an accounts page job: not this place's.
            Done::Accounts(_) => false,
        }
    }

    fn finish_repo(&mut self, done: RepoDone) -> bool {
        let current = done.serial == self.serial;
        if let Some(link) = done.link {
            if self.link.is_none() {
                self.link = Some(link);
            }
        }
        if let Some(copy) = done.copy_link {
            if self.copy_link.is_none() && self.use_copy {
                self.copy_link = Some(copy);
            }
        }
        if !current {
            return false;
        }
        match done.result {
            Ok(loaded) => {
                self.ask = None;
                self.problem = None;
                if let Some(source) = done.source {
                    self.source = source;
                }
                if let Some(reach) = self.link.as_mut() {
                    self.offers = Offers::of(reach.forge, &self.source, reach.provider.writer().is_some());
                    self.forge = Some(reach.forge);
                }
                self.apply(loaded);
            }
            Err(Blocked::Ask(ids)) => {
                self.ask = Some(ids);
                self.stop_loading();
            }
            Err(Blocked::Failed { error, account }) => {
                self.source =
                    source_after_failure(&self.remote.host, &error, account.as_ref(), &self.source);
                self.problem = Some(error);
                self.stop_loading();
            }
        }
        true
    }

    fn stop_loading(&mut self) {
        self.code.loading = false;
        self.commits.loading = false;
        self.commit.loading = false;
        self.items.loading = false;
        self.page.loading = false;
        self.actions.loading = false;
        if let Some(form) = self.compose.as_mut() {
            form.busy = false;
        }
    }

    fn apply(&mut self, loaded: Loaded) {
        match loaded {
            Loaded::Code(view) => self.code = view,
            Loaded::Commits(mut view) => {
                // The filters the person set stay while the list is read again.
                view.user = self.commits.user.take();
                view.since = self.commits.since;
                view.search = std::mem::take(&mut self.commits.search);
                self.commits = view;
            }
            Loaded::MoreCommits(more) => self.commits.append(more),
            Loaded::Commit(view) => self.commit = view,
            Loaded::Items(view) => self.items = view,
            Loaded::MoreItems(more) => self.items.append(more),
            Loaded::Page(mut view) => {
                // The fields are built again empty; what was typed goes back into them.
                view.draft = self.comment.clone();
                view.name = self.name.clone();
                view.offers.checkout = self.checkout;
                self.page = view;
            }
            Loaded::Wrote(mut view) => {
                self.comment = view.draft.clone();
                self.name = view.name.clone();
                view.offers.checkout = self.checkout;
                self.page = view;
            }
            Loaded::Actions(mut view) | Loaded::Ran(mut view) => {
                // The folds the person flipped stay while the same job is shown.
                view.toggled = std::mem::take(&mut self.actions.toggled);
                self.actions = view;
            }
            Loaded::Created(created) => {
                let created = *created;
                self.compose = None;
                self.comment = String::new();
                self.name = String::new();
                self.pr_tab = PrTab::Conversation;
                self.file = None;
                self.viewed = Vec::new();
                self.screen = match created.kind {
                    ItemKind::Issue => Screen::Issue(created.number),
                    ItemKind::Change => Screen::Pull(created.number),
                };
                self.page = created.page;
                self.page.offers.checkout = self.checkout;
            }
            Loaded::Refused(error) => {
                if let Some(form) = self.compose.as_mut() {
                    form.busy = false;
                    form.error = Some(error);
                }
            }
        }
    }
}

/// The strip after a repository could not be opened: whose sign-in is rejected, the limit that is
/// reached, a host that does not answer. Anything else leaves the strip as it was.
fn source_after_failure(
    host: &str,
    error: &ForgeError,
    account: Option<&AccountId>,
    before: &Source,
) -> Source {
    match error {
        ForgeError::Unauthorized | ForgeError::SsoRequired { .. } => Source::NeedsAttention {
            host: host.to_string(),
            login: account
                .and_then(|id| id.as_str().split_once(':'))
                .map_or_else(String::new, |(_, login)| login.to_string()),
        },
        ForgeError::RateLimited {
            retry_after_secs, ..
        } => Source::Limited {
            host: host.to_string(),
            resets_in_secs: *retry_after_secs,
        },
        ForgeError::Transport(_) => Source::Unreachable {
            host: host.to_string(),
            loaded_ms: None,
        },
        _ => before.clone(),
    }
}

#[cfg(test)]
#[path = "place_test.rs"]
mod place_test;
