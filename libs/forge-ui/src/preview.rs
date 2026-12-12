//! A window that shows the forge views on the stand-in GitHub (feature `preview`): the
//! repository `acme/payments-api` of the pictures in `design/forge`, with no network and no
//! account. It is what the screenshots and the end-to-end runs look at, and what a person can
//! click through: folders open, branches switch, "Up" goes up.
//!
//! The time is fixed (2026-12-09 12:00 UTC) so a picture taken today equals one taken later.
//! Switches: `--screen <name>` (see [`SCREENS`]), `--size WxH`, `--theme`, `--mode`, `--language`,
//! `--shot <png>`.
//!
//! The Accounts and Add account screens run on made-up accounts in memory: nothing is written,
//! no host is asked, and a typed token is dropped with the window.

use std::sync::Arc;

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref},
    l10n::t,
    ui as kit,
};
use azul_forge::{
    accounts::{Account, AccountState, Index, SignIn},
    error::ForgeError,
    github::GithubProvider,
    hasher::CryptoHasher,
    http::Session,
    model::{ForgeKind, ItemKind},
    provider::{ItemFilter, RepoPath, StateFilter},
    secret::Secret,
    standin::{StandIn, SIGNED_IN_AS},
    store::ShardStore,
    testkit::MemRepo,
    time::parse_iso8601_ms,
    transport::ApiRoot,
};

use crate::{
    accounts::{accounts_dom, helper_for, view_of, AccountsView},
    actions::{actions_dom, load_actions, ActionsRequest, ActionsView, LogState},
    action::{Action, Bound, Field},
    add::{add_dom, AddView, Choice, Found, Step},
    change::{ChangeParts, PrTab},
    code::{code_dom, parent_of, CodeView},
    commit::{commit_dom, load_commit, CommitRequest, CommitView},
    commits::{commits_dom, load_commits, CommitsRequest, CommitsView, Since},
    items::{items_dom, load_items, ItemsRequest, ItemsView},
    loader::{load_code, CodeRequest},
    mapping::{mapping_dom, MappingView, RepoRow},
    migrate::{migrate_dom, MigrateStep, MigrateView},
    page::{load_page, page_dom, PageRequest, PageView},
    strip::Source,
    write_ui::Offers,
    tabs::{self, RepoTab},
};

/// The screens `--screen` takes; the first is the default.
pub static SCREENS: [&str; 21] = [
    "code",
    "commits",
    "commit",
    "issues",
    "pulls",
    "issue",
    "pull",
    "pull-files",
    "pull-commits",
    "pull-checks",
    "actions",
    "accounts",
    "add",
    "add-paste",
    "add-done",
    "migrate",
    "migrate-check",
    "migrate-copy",
    "migrate-cutover",
    "mapping",
    "mapping-all",
];

/// What azlin-appkit's switches know about the preview.
pub static SPEC: AppSpec = AppSpec {
    name: "AzForgePreview",
    binary: "forge-preview",
    summary: "shows the forge views on a made-up GitHub (no network, no account)",
    screens: &SCREENS,
    files_help: "",
};

/// The About facts.
pub static ABOUT: AboutInfo = AboutInfo {
    name: "AzForgePreview",
    version: env!("CARGO_PKG_VERSION"),
    summary: "The forge views of AzDrive and AzCode on made-up data.",
    license: "MIT",
    app_folder: "forgepreview",
};

/// The window is narrower than this: the phone's single column.
const WIDE_FROM: f32 = 700.0;

/// The made-up time everything is relative to (the load), and how long after it the window
/// is looked at ("Updated 12 s ago").
const LOADED_AT: &str = "2026-12-09T12:00:00Z";
const LOOKED_AT_AFTER_MS: i64 = 12_000;

/// The made-up organisations the sample sign-in "finds".
static SAMPLE_ORGS: [&str; 3] = ["acme", "platform-team", "acme-labs"];

/// Which screen the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Code,
    /// The commits of the branch shown.
    Commits,
    /// One commit (`Preview::commit_sha`).
    Commit,
    Issues,
    Pulls,
    /// One issue (its number).
    Issue(u64),
    /// One pull request (its number).
    Pull(u64),
    Actions,
    Accounts,
    Add,
    /// Moving the issues and pull requests into the repository.
    Migrate,
    /// The Git page of the options: which account serves which repository.
    Mapping,
}

/// Everything the window shows.
struct Preview {
    kit: RefAny,
    standin: Arc<StandIn>,
    loaded_ms: i64,
    screen: Screen,
    rev: Option<String>,
    path: String,
    code: CodeView,
    commits: CommitsView,
    commit: CommitView,
    /// The commit the Commit screen shows, and what was typed in the commits search field.
    commit_sha: String,
    commit_search: String,
    items: ItemsView,
    page: PageView,
    actions: ActionsView,
    /// The pull request tab, the file and the viewed marks the person picked.
    pr_tab: PrTab,
    file: Option<String>,
    viewed: Vec<String>,
    /// The run and job the person picked in the Actions tab.
    run: Option<String>,
    job: Option<String>,
    accounts: AccountsView,
    add: AddView,
    migrate: MigrateView,
    mapping: MappingView,
    /// The repository the copy goes to: in memory, dropped with the window.
    store: ShardStore<MemRepo>,
    /// What was typed in the Add account dialog. Dropped with the window.
    host: String,
    token: Secret,
}

fn live_source(loaded_ms: i64) -> Source {
    Source::Live {
        host: String::from("github.com"),
        login: String::from(SIGNED_IN_AS),
        via_cli: false,
        loaded_ms,
        quota: None,
    }
}

fn sample_accounts(now_ms: i64) -> AccountsView {
    let day = 86_400_000;
    let mut index = Index::default();
    let mut acme = Account::new(ForgeKind::Github, "github.com", "acme-dev", SignIn::GhCli, now_ms);
    acme.orgs = vec![String::from("acme"), String::from("platform-team")];
    let mut mine = Account::new(ForgeKind::Github, "github.com", "fschutt", SignIn::Pasted, now_ms);
    mine.expires_at = Some(now_ms + 23 * day);
    let mut gitlab = Account::new(ForgeKind::Gitlab, "gitlab.com", "felix", SignIn::Pkce, now_ms);
    gitlab.orgs = vec![String::from("payments"), String::from("sre")];
    gitlab.scopes = vec![String::from("read_api"), String::from("read_repository")];
    let mut corp = Account::new(ForgeKind::Gitlab, "git.corp.example", "felix.s", SignIn::Pasted, now_ms);
    corp.state = AccountState::NeedsAttention;
    corp.scopes = vec![String::from("read_api"), String::from("read_repository")];
    for account in [acme, mine, gitlab, corp] {
        // Four accounts are far below the index's cap.
        let _ = index.upsert(account);
    }
    let hosts: Vec<String> = index.accounts.iter().map(|a| a.host.clone()).collect();
    let helper = helper_for(&hosts, &|host| host == "github.com" || host == "gitlab.com");
    view_of(&index, helper, now_ms, true)
}

fn sample_found() -> Vec<Found> {
    vec![Found {
        forge: ForgeKind::Github,
        host: String::from("github.com"),
        login: String::from(SIGNED_IN_AS),
    }]
}

/// The made-up Git page of the options: forty repositories, four accounts, one rule.
fn sample_mapping(now_ms: i64) -> MappingView {
    let mut acme = Account::new(ForgeKind::Github, "github.com", "acme-dev", SignIn::GhCli, now_ms);
    acme.orgs = vec![String::from("acme"), String::from("platform-team"), String::from("acme-labs")];
    let mut mine = Account::new(ForgeKind::Github, "github.com", "fschutt", SignIn::Pasted, now_ms);
    mine.orgs = vec![String::from("acme-labs")];
    let mut gitlab = Account::new(ForgeKind::Gitlab, "gitlab.com", "felix", SignIn::Pkce, now_ms);
    gitlab.orgs = vec![String::from("payments"), String::from("sre")];
    let corp = Account::new(ForgeKind::Gitlab, "git.corp.example", "felix.s", SignIn::Pasted, now_ms);
    let work = acme.id.clone();
    let mut index = Index::default();
    for account in [acme, mine, gitlab, corp] {
        // Four accounts and one rule are far below the index's caps.
        let _ = index.upsert(account);
    }
    let _ = index.add_pin("github.com/platform-team/*", &work);
    let mut repos: Vec<RepoRow> = [
        ("github.com", "acme/payments-api"),
        ("github.com", "acme/ledger"),
        ("github.com", "platform-team/charts"),
        ("github.com", "fschutt/dotfiles"),
        ("github.com", "acme-labs/experiments"),
        ("git.corp.example", "sre/runbooks"),
        ("gitlab.com", "payments/gateway"),
    ]
    .iter()
    .map(|(host, path)| RepoRow { host: (*host).to_string(), path: (*path).to_string() })
    .collect();
    repos.extend((1..=33).map(|n| RepoRow { host: String::from("github.com"), path: format!("acme/service-{n:02}") }));
    MappingView { index, repos, show_all: false }
}

fn screen_of(name: &str) -> Screen {
    match name {
        "commits" => Screen::Commits,
        "commit" => Screen::Commit,
        "issues" => Screen::Issues,
        "pulls" => Screen::Pulls,
        "issue" => Screen::Issue(412),
        "pull" => Screen::Pull(431),
        "pull-files" | "pull-commits" | "pull-checks" => Screen::Pull(431),
        "actions" => Screen::Actions,
        "accounts" => Screen::Accounts,
        "add" | "add-paste" | "add-done" => Screen::Add,
        "migrate" | "migrate-check" | "migrate-copy" | "migrate-cutover" => Screen::Migrate,
        "mapping" | "mapping-all" => Screen::Mapping,
        _ => Screen::Code,
    }
}

impl Preview {
    fn new(kit: RefAny, screen_name: &str) -> Preview {
        let loaded_ms = parse_iso8601_ms(LOADED_AT).unwrap_or(0);
        let mut preview = Preview {
            kit,
            standin: Arc::new(StandIn::payments_api(loaded_ms)),
            loaded_ms,
            screen: screen_of(screen_name),
            rev: None,
            path: String::new(),
            code: empty_view(),
            commits: CommitsView {
                source: live_source(loaded_ms),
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
                source: live_source(loaded_ms),
                sha: String::new(),
                detail: None,
                checks: Vec::new(),
                loading: true,
                error: None,
            },
            commit_sha: String::from("a3f9c1d"),
            commit_search: String::new(),
            items: ItemsView {
                source: live_source(loaded_ms),
                kind: ItemKind::Issue,
                filter: ItemFilter::default(),
                items: Vec::new(),
                next_page: None,
                loading: true,
                error: None,
            },
            page: PageView {
                source: live_source(loaded_ms),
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
                source: live_source(loaded_ms),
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
            pr_tab: PrTab::Conversation,
            file: None,
            viewed: Vec::new(),
            run: None,
            job: None,
            accounts: sample_accounts(loaded_ms),
            add: AddView::new(sample_found()),
            migrate: MigrateView::new(
                live_source(loaded_ms),
                ForgeKind::Github,
                "github.com",
                SIGNED_IN_AS,
                RepoPath::new("acme", "payments-api"),
            ),
            mapping: sample_mapping(loaded_ms),
            store: ShardStore::new(MemRepo::new()),
            host: String::new(),
            token: Secret::new(""),
        };
        match screen_name {
            "pull-files" => preview.pr_tab = PrTab::Files,
            "pull-commits" => preview.pr_tab = PrTab::Commits,
            "pull-checks" => preview.pr_tab = PrTab::Checks,
            "add-paste" => preview.add.step = Step::Paste { choice: Choice::Github, error: None },
            "add-done" => preview.finish_add(),
            "mapping-all" => preview.mapping.show_all = true,
            "migrate-check" => preview.migrate_check(),
            "migrate-copy" => preview.migrate_copy(),
            "migrate-cutover" => {
                preview.migrate_copy();
                preview.migrate.step = MigrateStep::CutOver;
            }
            _ => {}
        }
        preview.reload();
        preview
    }

    fn provider(&self) -> GithubProvider {
        let session = Session::new(Box::new(self.standin.clone()), ApiRoot::github_com());
        GithubProvider::new(session, "github.com")
    }

    /// Asks the stand-in again for what the screen shows.
    fn reload(&mut self) {
        let mut provider = self.provider();
        let repo = RepoPath::new("acme", "payments-api");
        match self.screen {
            Screen::Code => {
                let request = CodeRequest {
                    repo,
                    rev: self.rev.clone(),
                    path: self.path.clone(),
                    source: live_source(self.loaded_ms),
                    now_ms: self.loaded_ms,
                };
                self.code = load_code(&mut provider, &request);
            }
            Screen::Commits => {
                // The filters the person set stay while the list is read again.
                let (user, since, search) = (self.commits.user.take(), self.commits.since, std::mem::take(&mut self.commits.search));
                let request = CommitsRequest {
                    repo,
                    rev: self.rev.clone(),
                    page: 1,
                    source: live_source(self.loaded_ms),
                    now_ms: self.loaded_ms,
                };
                self.commits = load_commits(&mut provider, &request);
                self.commits.user = user;
                self.commits.since = since;
                self.commits.search = search;
            }
            Screen::Commit => {
                let request = CommitRequest {
                    repo,
                    sha: self.commit_sha.clone(),
                    source: live_source(self.loaded_ms),
                    now_ms: self.loaded_ms,
                };
                self.commit = load_commit(&mut provider, &request);
            }
            Screen::Issues | Screen::Pulls => {
                let kind = if self.screen == Screen::Issues { ItemKind::Issue } else { ItemKind::Change };
                let filter = ItemFilter { state: self.items.filter.state, ..ItemFilter::default() };
                self.items = load_items(
                    &mut provider,
                    &ItemsRequest { repo, kind, filter, page: 1, source: live_source(self.loaded_ms), now_ms: self.loaded_ms },
                );
            }
            Screen::Issue(number) | Screen::Pull(number) => {
                let kind = if matches!(self.screen, Screen::Issue(_)) { ItemKind::Issue } else { ItemKind::Change };
                self.page = load_page(
                    &mut provider,
                    &PageRequest {
                        repo,
                        kind,
                        number,
                        tab: self.pr_tab,
                        file: self.file.clone(),
                        viewed: self.viewed.clone(),
                        source: live_source(self.loaded_ms),
                        now_ms: self.loaded_ms,
                    },
                );
            }
            Screen::Actions => {
                let toggled = std::mem::take(&mut self.actions.toggled);
                self.actions = load_actions(
                    &mut provider,
                    &ActionsRequest {
                        repo,
                        branch: None,
                        run: self.run.clone(),
                        job: self.job.clone(),
                        source: live_source(self.loaded_ms),
                        now_ms: self.loaded_ms,
                    },
                );
                // The folds the person flipped stay while the same job is shown.
                self.actions.toggled = toggled;
            }
            Screen::Accounts | Screen::Add | Screen::Migrate | Screen::Mapping => {}
        }
    }

    fn migrate_check(&mut self) {
        let mut provider = self.provider();
        self.migrate.check(&mut provider, self.loaded_ms);
    }

    fn migrate_copy(&mut self) {
        if self.migrate.dry.is_none() {
            self.migrate_check();
        }
        let mut provider = self.provider();
        self.migrate.run_copy(&mut provider, &mut self.store, &CryptoHasher, self.loaded_ms);
    }

    /// The made-up result of a sign-in: no host is asked.
    fn finish_add(&mut self) {
        self.add.step = Step::Done {
            login: String::from(SIGNED_IN_AS),
            host: String::from("github.com"),
            forge: ForgeKind::Github,
            orgs: SAMPLE_ORGS.iter().map(|o| (*o).to_string()).collect(),
            clones: Some((38, 40)),
        };
    }

    fn now_ms(&self) -> i64 {
        self.loaded_ms + LOOKED_AT_AFTER_MS
    }
}

fn empty_view() -> CodeView {
    CodeView {
        source: Source::Offline { host: String::from("github.com"), drained_ms: None },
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

/// What a click does in the preview.
fn handle(app: &mut RefAny, action: Action, info: &mut CallbackInfo) -> Update {
    let Some(mut preview) = app.downcast_mut::<Preview>() else {
        return Update::DoNothing;
    };
    // Typing keeps the text and builds nothing: a new window would empty the field.
    if let Action::Typed(field, text) = action {
        match field {
            Field::Host => preview.host = text.expose().to_string(),
            Field::Token => preview.token = text,
            Field::CommitSearch => preview.commit_search = text.expose().to_string(),
            // The preview's data is a stand-in that takes no writes.
            Field::Comment | Field::Name | Field::NewTitle | Field::NewBody | Field::NewHead | Field::NewBase => {}
        }
        return Update::DoNothing;
    }
    match action {
        Action::Tab(RepoTab::Code) => preview.screen = Screen::Code,
        Action::OpenMigrate => preview.screen = Screen::Migrate,
        Action::SetMigrateStep(step) => {
            if step == MigrateStep::Check && preview.migrate.dry.is_none() {
                preview.migrate_check();
            }
            preview.migrate.step = step;
        }
        Action::StartCopy => preview.migrate_copy(),
        Action::OpenMapping => preview.screen = Screen::Mapping,
        Action::PinRule(pattern, account) => {
            // A rule the index refuses (too many) leaves the page as it was.
            let _ = preview.mapping.pin(&pattern, &account);
            return Update::RefreshDom;
        }
        Action::RemovePin(pattern) => {
            preview.mapping.unpin(&pattern);
            return Update::RefreshDom;
        }
        Action::ToggleAllRepos => {
            preview.mapping.show_all = !preview.mapping.show_all;
            return Update::RefreshDom;
        }
        Action::OpenCommits => preview.screen = Screen::Commits,
        Action::OpenCommit(sha) => {
            preview.commit_sha = sha;
            preview.screen = Screen::Commit;
        }
        Action::SetCommitUser(user) => {
            preview.commits.user = user;
            return Update::RefreshDom;
        }
        Action::SetCommitSince(since) => {
            preview.commits.since = since;
            return Update::RefreshDom;
        }
        Action::ApplyCommitSearch => {
            preview.commits.search = preview.commit_search.clone();
            return Update::RefreshDom;
        }
        Action::MoreCommits => {
            let Some(page) = preview.commits.next_page else {
                return Update::DoNothing;
            };
            let mut provider = preview.provider();
            let request = CommitsRequest {
                repo: RepoPath::new("acme", "payments-api"),
                rev: Some(preview.commits.rev.clone()),
                page,
                source: preview.commits.source.clone(),
                now_ms: preview.loaded_ms,
            };
            let more = load_commits(&mut provider, &request);
            preview.commits.append(more);
            return Update::RefreshDom;
        }
        Action::CopySha(sha) => {
            info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(&sha, false));
            return Update::DoNothing;
        }
        Action::BrowseAt(sha) => {
            preview.rev = Some(sha);
            preview.path = String::new();
            preview.screen = Screen::Code;
        }
        Action::Tab(RepoTab::Issues) => preview.screen = Screen::Issues,
        Action::Tab(RepoTab::Pulls) => preview.screen = Screen::Pulls,
        Action::Tab(RepoTab::Actions) => preview.screen = Screen::Actions,
        Action::Tab(_) => return Update::DoNothing,
        Action::SetPrTab(tab) => preview.pr_tab = tab,
        Action::SelectFile(path) => preview.file = Some(path),
        Action::ToggleViewed(path) => {
            if let Some(at) = preview.viewed.iter().position(|p| *p == path) {
                preview.viewed.remove(at);
            } else {
                preview.viewed.push(path);
            }
        }
        Action::SelectRun(id) => {
            preview.run = Some(id);
            preview.job = None;
            preview.actions.toggled.clear();
        }
        Action::SelectJob(id) => {
            preview.job = Some(id);
            preview.actions.toggled.clear();
        }
        Action::ToggleGroup(group) => {
            preview.actions.toggle(group);
            return Update::RefreshDom;
        }
        Action::MoreRuns => {
            // The stand-in's five runs fit one page, so there is no next page to fetch.
            return Update::DoNothing;
        }
        Action::OpenFolder(path) => preview.path = path,
        Action::GoUp => {
            let up = parent_of(&preview.path).to_string();
            preview.path = up;
        }
        Action::Switch(rev) => preview.rev = Some(rev),
        Action::SetState(state) => preview.items.filter.state = state,
        Action::OpenItem(number) => {
            preview.screen = if preview.screen == Screen::Pulls { Screen::Pull(number) } else { Screen::Issue(number) };
            preview.pr_tab = PrTab::Conversation;
            preview.file = None;
        }
        Action::CloseItem => {
            preview.screen = if matches!(preview.screen, Screen::Pull(_)) { Screen::Pulls } else { Screen::Issues };
            preview.items.filter.state = StateFilter::Open;
        }
        Action::MoreItems => {
            let Some(page) = preview.items.next_page else {
                return Update::DoNothing;
            };
            let mut provider = preview.provider();
            let request = ItemsRequest {
                repo: RepoPath::new("acme", "payments-api"),
                kind: preview.items.kind,
                filter: preview.items.filter.clone(),
                page,
                source: preview.items.source.clone(),
                now_ms: preview.loaded_ms,
            };
            let more = load_items(&mut provider, &request);
            preview.items.append(more);
            return Update::RefreshDom;
        }
        Action::AddAccount => {
            preview.add = AddView::new(sample_found());
            preview.screen = Screen::Add;
            return Update::RefreshDom;
        }
        Action::PickDoor(choice) => preview.add.step = Step::Paste { choice, error: None },
        Action::UseCli(_) => preview.finish_add(),
        Action::SubmitAdd => {
            if preview.token.is_empty() {
                let error = ForgeError::Limit(String::from("the token is empty"));
                if let Step::Paste { choice, .. } = preview.add.step {
                    preview.add.step = Step::Paste { choice, error: Some(error) };
                }
            } else {
                preview.finish_add();
            }
            preview.token = Secret::new("");
            return Update::RefreshDom;
        }
        Action::CancelAdd | Action::DoneAdd => preview.screen = Screen::Accounts,
        Action::Retry => {}
        _ => return Update::DoNothing,
    }
    preview.reload();
    Update::RefreshDom
}

/// The row of tabs under the title (the products draw them as pills on the leather strip).
fn tab_row(selected: RepoTab, bound: &Bound) -> Dom {
    let pills: Vec<Dom> = tabs::ALL
        .iter()
        .map(|tab| {
            let on = *tab == selected;
            let css = if on {
                "padding: 6px 14px; margin-right: 6px; border-radius: 8px; font-weight: bold; background: system:accent; color: system:selection-text;"
            } else {
                "padding: 6px 14px; margin-right: 6px; border-radius: 8px;"
            };
            let pill = azul_appkit::pieces::text(tab.label(None, false)).with_css(css);
            bound.clickable(pill, &tab.label(None, false), azul::dom::AccessibilityRole::PageTab, Action::Tab(*tab))
        })
        .collect();
    azul_appkit::pieces::flex_row("padding: 8px 16px; flex-shrink: 0;", pills)
}

/// The tab a screen belongs to; `None` for the screens of the options.
fn tab_of(screen: Screen) -> Option<RepoTab> {
    match screen {
        Screen::Code | Screen::Commits | Screen::Commit | Screen::Migrate => Some(RepoTab::Code),
        Screen::Issues | Screen::Issue(_) => Some(RepoTab::Issues),
        Screen::Pulls | Screen::Pull(_) => Some(RepoTab::Pulls),
        Screen::Actions => Some(RepoTab::Actions),
        Screen::Accounts | Screen::Add | Screen::Mapping => None,
    }
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    let wide = !info.window_width_less_than(WIDE_FROM);
    let app = data.clone();
    let Some(guard) = data.downcast_ref::<Preview>() else {
        return Dom::create_body();
    };
    let bound = Bound::new(&app, handle);
    let now = guard.now_ms();
    let (title, page) = match guard.screen {
        Screen::Code => (
            format!("{} / {}", guard.code.repo.owner, guard.code.repo.name),
            code_dom(&guard.code, now, wide, &bound),
        ),
        Screen::Commits => (String::from("acme / payments-api"), commits_dom(&guard.commits, now, wide, &bound)),
        Screen::Commit => (String::from("acme / payments-api"), commit_dom(&guard.commit, now, wide, &bound)),
        Screen::Issues | Screen::Pulls => (String::from("acme / payments-api"), items_dom(&guard.items, now, wide, &bound)),
        Screen::Issue(_) | Screen::Pull(_) => (String::from("acme / payments-api"), page_dom(&guard.page, now, wide, &bound)),
        Screen::Actions => (String::from("acme / payments-api"), actions_dom(&guard.actions, now, wide, &bound)),
        Screen::Migrate => (String::from("acme / payments-api"), migrate_dom(&guard.migrate, now, wide, &bound)),
        Screen::Mapping => (t("azforge-preview-options"), mapping_dom(&guard.mapping, wide, &bound)),
        Screen::Accounts => (t("azforge-preview-options"), accounts_dom(&guard.accounts, wide, &bound)),
        Screen::Add => (
            t("azforge-preview-options"),
            Dom::create_div()
                .with_css("max-width: 560px; margin: 16px;")
                .with_child(add_dom(&guard.add, &bound)),
        ),
    };
    let mut body = Dom::create_body()
        .with_css("display: flex; flex-direction: column;")
        .with_child(kit::title_row(&title));
    if let Some(tab) = tab_of(guard.screen) {
        body.add_child(tab_row(tab, &bound));
    }
    body.with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto;")
            .with_child(page),
    )
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(preview) = data.downcast_ref::<Preview>() else {
        return Update::DoNothing;
    };
    let kit_ref = preview.kit.clone();
    drop(preview);
    kit::on_window_created(&kit_ref, &mut info);
    println!("AZFORGE_SCREEN ready");
    Update::DoNothing
}

/// Opens the window.
pub fn start() {
    let args = match AppArgs::parse(&SPEC, std::env::args().skip(1)) {
        Ok(args) => args,
        Err(why) => {
            println!("{why}");
            std::process::exit(if why.contains("USAGE") { 0 } else { 2 });
        }
    };
    let screen_name = args.screen.clone().unwrap_or_else(|| String::from("code"));
    let kit_ref = kit::create_kit(SPEC, ABOUT, &[], &[], args);
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let state = Preview::new(kit_ref.clone(), &screen_name);
    let mut window = kit::window_options(&kit_ref, layout, (1100.0, 780.0), (360.0, 480.0), on_window_created);
    window.window_state.title = AzString::from(t("azforge-preview-title"));
    App::create(RefAny::new(state), config).run(window);
}
