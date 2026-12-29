//! The accounts pages as one controller, beside the [`crate::place::Place`] and in the same shape:
//! the list of accounts, the Add account dialog, the Git page (which account serves which
//! repository) and the page that moves a repository's issues and pull requests into its own refs.
//!
//! - [`AccountsPage::act`] takes an [`Action`], changes the state and answers with the same
//!   [`Step`] the place does: draw again, a job for a thread, a text to copy, or an action that is
//!   none of these pages'.
//! - [`Job::run`] blocks. The app runs it on a thread of its own and hands the [`Done`] it returns
//!   to [`AccountsPage::finish`] on the UI thread.
//!
//! Everything that touches the disk, the keyring, a program or the network is a job: reading the
//! index and the git configuration, scanning the user's `gh` and `glab`, checking a pasted token,
//! signing out, writing a rule or the credential helper, the dry run and the copy.
//!
//! The pasted token lives in [`AccountsPage`] only until the check starts. It is a
//! [`Secret`]: it prints as nothing, and the page forgets it when the job is made.

use std::sync::Arc;

use azul::{dom::AccessibilityRole, prelude::*};
use azul_appkit::{l10n::t, pieces};
use azul_forge::{
    accounts::{Account, AccountId, Index},
    cli::{probe, CliTool, Spawner},
    connect::{forge_of_known_host, Outcome},
    error::{DoorProblem, ForgeError},
    gitconfig::{apply, detect, proposal, ConfigStore},
    gitrepo::GitRepo,
    hasher::CryptoHasher,
    mapping::{choose, Choice as AccountChoice},
    model::ForgeKind,
    provider::RepoPath,
    remote_url::RemoteRef,
    secret::Secret,
    signin::{add_pasted_through, import_cli},
    store::ShardStore,
};

use crate::{
    accounts::{accounts_dom, helper_for, view_of, AccountsView, HelperCard},
    action::{Action, Bound, Field},
    add::{add_dom, AddView, Choice, Found, Step as AddStep},
    code::notice,
    errors::error_text,
    mapping::{mapping_dom, MappingView, RepoRow},
    migrate::{migrate_dom, MigrateStep, MigrateView},
    place::{source_of, Blocked, Done, ForgeEnv, Job, Step},
    strip::Source,
};

/// How many hosts the scan of the person's own CLIs asks. A host list this long is no person's.
pub const MAX_SCAN_HOSTS: usize = 8;

/// What the app owns so that a job can do the account steps. Cheap to clone.
#[derive(Clone)]
pub struct AccountsEnv {
    /// The index, the grants and the doors: the same the places use.
    pub forge: ForgeEnv,
    /// Starts the user's own programs (`gh`, `glab`, `git`); `None` on a device that cannot. There
    /// is then no CLI sign-in and no copy into the refs.
    pub spawner: Option<Arc<dyn Spawner>>,
    /// The user's git configuration; `None` where there is no git to help.
    pub git_config: Option<Arc<dyn ConfigStore>>,
}

impl std::fmt::Debug for AccountsEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountsEnv").finish_non_exhaustive()
    }
}

/// Which page is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountsScreen {
    List,
    Add,
    /// The Git page: which account serves which repository.
    Mapping,
    Migrate,
}

/// The repository a migration is about, and where its refs are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateTarget {
    pub remote: RemoteRef,
    /// The folder of the repository (its `.git` is under it; a bare folder works too).
    pub folder: String,
}

/// What a job does.
#[derive(Debug)]
enum Work {
    /// Reads the index and the git configuration.
    Overview,
    /// Asks the user's own `gh` and `glab` which logins they have.
    Scan,
    ImportCli(Found),
    AddPasted {
        forge: ForgeKind,
        host: String,
        token: Secret,
    },
    SignOut(AccountId),
    SetUpHelper,
    Pin(String, AccountId),
    Unpin(String),
    Check {
        view: Box<MigrateView>,
        remote: RemoteRef,
    },
    Copy {
        view: Box<MigrateView>,
        remote: RemoteRef,
        folder: String,
    },
}

/// Work for a thread. Made by [`AccountsPage::act`].
pub struct AccountsJob {
    work: Work,
    env: AccountsEnv,
    now_ms: i64,
}

impl std::fmt::Debug for AccountsJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountsJob")
            .field("work", &self.work)
            .finish_non_exhaustive()
    }
}

/// The index and the credential helper as they are on disk.
#[derive(Debug)]
struct Overview {
    index: Index,
    helper: HelperCard,
}

/// What a job found.
#[derive(Debug)]
enum Finding {
    Nothing,
    /// The logins the person's CLIs have.
    Logins(Vec<Found>),
    /// The accounts a sign-in added, in the order the CLI listed them.
    Added(Vec<Account>),
    /// A sign-in that did not work.
    NotAdded(ForgeError),
    /// A step that did not work (signing out, a rule, the helper).
    Failed(ForgeError),
    Migrated(Box<MigrateView>),
}

/// What a job brings back. Hand it to [`AccountsPage::finish`].
#[derive(Debug)]
pub struct AccountsDone {
    found: Finding,
    /// The time of the job: the cards count from it.
    now_ms: i64,
    /// The disk after the job, when it could be read.
    overview: Result<Overview, ForgeError>,
}

fn read_overview(env: &AccountsEnv) -> Result<Overview, ForgeError> {
    let index = env.forge.index.read()?;
    let helper = match &env.git_config {
        None => HelperCard::NoGit,
        Some(config) => {
            let seen = detect(&config.read()?);
            let hosts: Vec<String> = index.accounts.iter().map(|a| a.host.clone()).collect();
            helper_for(&hosts, &|host| seen.azlin_for(&format!("https://{host}")))
        }
    };
    Ok(Overview { index, helper })
}

/// The logins of the person's `gh` and `glab` that are not accounts yet.
fn scan(env: &AccountsEnv, index: &Index) -> Vec<Found> {
    let Some(spawner) = &env.spawner else {
        return Vec::new();
    };
    let mut asks: Vec<(CliTool, String)> = vec![
        (CliTool::Gh, String::from("github.com")),
        (CliTool::Glab, String::from("gitlab.com")),
    ];
    for account in &index.accounts {
        let tool = match account.forge {
            ForgeKind::Github => CliTool::Gh,
            ForgeKind::Gitlab => CliTool::Glab,
            ForgeKind::Forgejo | ForgeKind::Bitbucket => continue,
        };
        let ask = (tool, account.host.clone());
        if !asks.contains(&ask) {
            asks.push(ask);
        }
    }
    asks.truncate(MAX_SCAN_HOSTS);
    let mut found = Vec::new();
    for (tool, host) in asks {
        let Ok(login) = probe(spawner.as_ref(), tool, tool.program(), &host, None) else {
            continue;
        };
        let forge = match tool {
            CliTool::Gh => ForgeKind::Github,
            CliTool::Glab => ForgeKind::Gitlab,
        };
        for account in login
            .accounts
            .iter()
            .filter(|a| a.ok && !a.login.is_empty())
        {
            if index.get(&AccountId::of(&host, &account.login)).is_none() {
                found.push(Found {
                    forge,
                    host: host.clone(),
                    login: account.login.clone(),
                });
            }
        }
    }
    found
}

fn tool_of(forge: ForgeKind) -> CliTool {
    match forge {
        ForgeKind::Gitlab => CliTool::Glab,
        _ => CliTool::Gh,
    }
}

/// Reads for the migration page: the provider of the repository's account.
fn migrate_provider(
    env: &AccountsEnv,
    remote: &RemoteRef,
    view: &mut MigrateView,
    now_ms: i64,
) -> Option<azul_forge::connect::Reach> {
    match env.forge.connect(remote, None, now_ms) {
        Ok(Outcome::Reached(reach)) => {
            view.source = source_of(&reach, now_ms);
            view.login = reach.login.clone().unwrap_or_default();
            Some(reach)
        }
        Ok(Outcome::Ambiguous(_)) => {
            view.error = Some(ForgeError::Limit(String::from(
                "several accounts fit this repository; choose one on the Git page",
            )));
            None
        }
        Err(Blocked::Failed { error, .. }) => {
            view.error = Some(error);
            None
        }
        Err(Blocked::Ask(_)) => None,
    }
}

impl AccountsJob {
    /// Does the work. Blocks.
    #[must_use]
    pub fn run(self) -> AccountsDone {
        let AccountsJob { work, env, now_ms } = self;
        let found = match work {
            Work::Overview => Finding::Nothing,
            Work::Scan => match env.forge.index.read() {
                Ok(index) => Finding::Logins(scan(&env, &index)),
                Err(error) => Finding::Failed(error),
            },
            Work::ImportCli(found) => match &env.spawner {
                None => Finding::NotAdded(ForgeError::DoorClosed(DoorProblem::Unavailable)),
                Some(spawner) => {
                    match import_cli(
                        spawner,
                        tool_of(found.forge),
                        None,
                        &found.host,
                        &env.forge.index,
                        now_ms,
                    ) {
                        Ok(accounts) => Finding::Added(accounts),
                        Err(error) => Finding::NotAdded(error),
                    }
                }
            },
            Work::AddPasted { forge, host, token } => {
                match add_pasted_through(
                    env.forge.doors.as_ref(),
                    &env.forge.index,
                    &env.forge.grants,
                    forge,
                    &host,
                    token.expose(),
                    now_ms,
                ) {
                    Ok(account) => Finding::Added(vec![account]),
                    Err(error) => Finding::NotAdded(error),
                }
            }
            Work::SignOut(id) => {
                let gone = env.forge.grants.delete(&id).and_then(|()| {
                    env.forge.index.edit(|i| {
                        i.remove(&id);
                        Ok(())
                    })?;
                    Ok(())
                });
                gone.map_or_else(Finding::Failed, |()| Finding::Nothing)
            }
            Work::SetUpHelper => set_up_helper(&env),
            Work::Pin(pattern, id) => env
                .forge
                .index
                .edit(|i| i.add_pin(&pattern, &id))
                .map_or_else(Finding::Failed, |_| Finding::Nothing),
            Work::Unpin(pattern) => env
                .forge
                .index
                .edit(|i| {
                    i.remove_pin(&pattern);
                    Ok(())
                })
                .map_or_else(Finding::Failed, |_| Finding::Nothing),
            Work::Check { mut view, remote } => {
                if let Some(mut reach) = migrate_provider(&env, &remote, &mut view, now_ms) {
                    view.check(reach.provider.as_mut(), now_ms);
                } else {
                    view.step = MigrateStep::Check;
                }
                Finding::Migrated(view)
            }
            Work::Copy {
                mut view,
                remote,
                folder,
            } => {
                if let Some(mut reach) = migrate_provider(&env, &remote, &mut view, now_ms) {
                    match &env.spawner {
                        None => {
                            view.step = MigrateStep::Copy;
                            view.error = Some(ForgeError::DoorClosed(DoorProblem::Unavailable));
                        }
                        Some(spawner) => {
                            if view.dry.is_none() {
                                view.check(reach.provider.as_mut(), now_ms);
                            }
                            match GitRepo::open(&folder, Arc::clone(spawner)) {
                                Ok(copy) => view.run_copy(
                                    reach.provider.as_mut(),
                                    &mut ShardStore::new(copy),
                                    &CryptoHasher,
                                    now_ms,
                                ),
                                Err(error) => {
                                    view.step = MigrateStep::Copy;
                                    view.error = Some(ForgeError::Store(error.to_string()));
                                }
                            }
                        }
                    }
                } else {
                    view.step = MigrateStep::Copy;
                }
                Finding::Migrated(view)
            }
        };
        AccountsDone {
            found,
            now_ms,
            overview: read_overview(&env),
        }
    }
}

/// Writes the credential helper block for every host of an account, after the person saw it.
fn set_up_helper(env: &AccountsEnv) -> Finding {
    let Some(config) = &env.git_config else {
        return Finding::Failed(ForgeError::DoorClosed(DoorProblem::Unavailable));
    };
    let done = env.forge.index.read().and_then(|index| {
        let existing = config.read()?;
        let mut urls: Vec<String> = Vec::new();
        for account in &index.accounts {
            let url = format!("https://{}", account.host);
            if !urls.contains(&url) {
                urls.push(url);
            }
        }
        let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
        config.write(&apply(&existing, &proposal(&refs, false)))
    });
    done.map_or_else(Finding::Failed, |()| Finding::Nothing)
}

/// The state of the accounts pages.
#[derive(Debug)]
pub struct AccountsPage {
    pub screen: AccountsScreen,
    pub accounts: AccountsView,
    pub add: AddView,
    pub mapping: MappingView,
    /// The page that moves a repository into its refs; `None` until the app names the repository
    /// ([`AccountsPage::set_target`]).
    pub migrate: Option<MigrateView>,
    pub target: Option<MigrateTarget>,
    /// What the last read of the disk or the last step could not do. The page says it and offers
    /// to look again.
    pub problem: Option<ForgeError>,
    /// The host typed in the dialog (for a host the person names).
    pub host: String,
    token: Secret,
    choice: Choice,
    can_run_cli: bool,
}

impl AccountsPage {
    /// A page with nothing read. `can_run_cli` is whether this device starts programs.
    #[must_use]
    pub fn new(can_run_cli: bool) -> AccountsPage {
        AccountsPage {
            screen: AccountsScreen::List,
            accounts: AccountsView {
                rows: Vec::new(),
                helper: HelperCard::NoGit,
            },
            add: AddView::new(Vec::new()),
            mapping: MappingView {
                index: Index::default(),
                repos: Vec::new(),
                show_all: false,
            },
            migrate: None,
            target: None,
            problem: None,
            host: String::new(),
            token: Secret::new(""),
            choice: Choice::Github,
            can_run_cli,
        }
    }

    /// The repositories in the person's workspace folders, for the Git page and for "how many
    /// clones this account serves".
    pub fn set_repos(&mut self, repos: Vec<RepoRow>) {
        self.mapping.repos = repos;
    }

    /// The repository the migration page is about, or none.
    pub fn set_target(&mut self, target: Option<MigrateTarget>) {
        self.migrate = None;
        self.target = target;
    }

    fn job(&self, work: Work, env: &AccountsEnv, now_ms: i64) -> Job {
        Job::Accounts(Box::new(AccountsJob {
            work,
            env: env.clone(),
            now_ms,
        }))
    }

    fn with_job(&self, work: Work, env: &AccountsEnv, now_ms: i64) -> Step {
        Step {
            redraw: true,
            job: Some(self.job(work, env, now_ms)),
            ..Step::default()
        }
    }

    /// Reads the accounts and the credential helper again.
    pub fn reload(&mut self, env: &AccountsEnv, now_ms: i64) -> Step {
        self.with_job(Work::Overview, env, now_ms)
    }

    fn choice_of(account: &Account) -> Choice {
        match (account.forge, account.host.as_str()) {
            (ForgeKind::Gitlab, "gitlab.com") => Choice::Gitlab,
            (ForgeKind::Gitlab, _) => Choice::GitlabSelfHosted,
            (ForgeKind::Forgejo, "codeberg.org") => Choice::Codeberg,
            (ForgeKind::Forgejo, _) => Choice::Forgejo,
            (_, "github.com") => Choice::Github,
            _ => Choice::GithubEnterprise,
        }
    }

    fn forge_of(&self, host: &str) -> ForgeKind {
        forge_of_known_host(host)
            .or_else(|| self.mapping.index.on_host(host).first().map(|a| a.forge))
            .unwrap_or(ForgeKind::Github)
    }

    /// What a click does. The app calls this on the UI thread and acts on the [`Step`].
    pub fn act(&mut self, action: Action, env: &AccountsEnv, now_ms: i64) -> Step {
        match action {
            Action::Typed(Field::Host, text) => {
                self.host = text.expose().to_string();
                Step::default()
            }
            Action::Typed(Field::Token, text) => {
                self.token = text;
                Step::default()
            }
            Action::OpenAccounts | Action::CancelAdd | Action::DoneAdd => {
                self.screen = AccountsScreen::List;
                self.add.step = AddStep::Choose;
                self.token = Secret::new("");
                self.problem = None;
                self.reload(env, now_ms)
            }
            Action::AddAccount | Action::SignIn => {
                self.screen = AccountsScreen::Add;
                self.add.step = AddStep::Choose;
                self.token = Secret::new("");
                self.host = String::new();
                self.with_job(Work::Scan, env, now_ms)
            }
            Action::SignInAgain(id) => {
                let account = self.mapping.index.get(&AccountId(id)).cloned();
                self.screen = AccountsScreen::Add;
                self.token = Secret::new("");
                if let Some(account) = account {
                    self.choice = Self::choice_of(&account);
                    self.host = account.host;
                    self.add.step = AddStep::Paste {
                        choice: self.choice,
                        error: None,
                    };
                } else {
                    self.add.step = AddStep::Choose;
                }
                Step::draw()
            }
            Action::PickDoor(choice) => {
                self.choice = choice;
                if choice.fixed_host().is_some() {
                    self.host = String::new();
                }
                self.add.step = AddStep::Paste {
                    choice,
                    error: None,
                };
                Step::draw()
            }
            Action::UseCli(at) => {
                let Some(found) = self.add.found.get(at).cloned() else {
                    return Step::default();
                };
                self.choice = match found.forge {
                    ForgeKind::Gitlab => Choice::Gitlab,
                    _ => Choice::Github,
                };
                self.add.step = AddStep::Checking {
                    host: found.host.clone(),
                };
                self.with_job(Work::ImportCli(found), env, now_ms)
            }
            Action::SubmitAdd => {
                let choice = self.choice;
                if self.token.is_empty() {
                    self.add.step = AddStep::Paste {
                        choice,
                        error: Some(ForgeError::Limit(String::from("the token is empty"))),
                    };
                    return Step::draw();
                }
                let host = choice.host_for(&self.host);
                // The token goes to the job and no longer stays here.
                let token = std::mem::replace(&mut self.token, Secret::new(""));
                self.add.step = AddStep::Checking { host: host.clone() };
                self.with_job(
                    Work::AddPasted {
                        forge: choice.forge(),
                        host,
                        token,
                    },
                    env,
                    now_ms,
                )
            }
            Action::SignOut(id) => self.with_job(Work::SignOut(AccountId(id)), env, now_ms),
            Action::SetUpHelper => self.with_job(Work::SetUpHelper, env, now_ms),
            Action::OpenMapping => {
                self.screen = AccountsScreen::Mapping;
                self.reload(env, now_ms)
            }
            Action::PinRule(pattern, id) => self.with_job(Work::Pin(pattern, id), env, now_ms),
            Action::RemovePin(pattern) => self.with_job(Work::Unpin(pattern), env, now_ms),
            Action::ToggleAllRepos => {
                self.mapping.show_all = !self.mapping.show_all;
                Step::draw()
            }
            Action::OpenMigrate => {
                let Some(target) = self.target.clone() else {
                    return Step {
                        outward: Some(Action::OpenMigrate),
                        ..Step::default()
                    };
                };
                self.screen = AccountsScreen::Migrate;
                if self.migrate.is_none() {
                    let host = target.remote.host.clone();
                    self.migrate = Some(MigrateView::new(
                        Source::Public {
                            host: host.clone(),
                            quota: None,
                        },
                        self.forge_of(&host),
                        &host,
                        "",
                        RepoPath::new(&target.remote.owner(), target.remote.name()),
                    ));
                }
                Step::draw()
            }
            Action::SetMigrateStep(step) => {
                let (Some(view), Some(target)) = (self.migrate.as_mut(), self.target.clone())
                else {
                    return Step::default();
                };
                let check = step == MigrateStep::Check && view.dry.is_none();
                view.step = step;
                if check {
                    let view = Box::new(view.clone());
                    return self.with_job(
                        Work::Check {
                            view,
                            remote: target.remote,
                        },
                        env,
                        now_ms,
                    );
                }
                Step::draw()
            }
            Action::StartCopy => {
                let (Some(view), Some(target)) = (self.migrate.as_ref(), self.target.clone())
                else {
                    return Step::default();
                };
                let view = Box::new(view.clone());
                self.with_job(
                    Work::Copy {
                        view,
                        remote: target.remote,
                        folder: target.folder,
                    },
                    env,
                    now_ms,
                )
            }
            Action::Retry => {
                self.problem = None;
                self.reload(env, now_ms)
            }
            other => Step {
                outward: Some(other),
                ..Step::default()
            },
        }
    }

    /// Takes what a job brought back. Returns whether the window is built again.
    pub fn finish(&mut self, done: Done) -> bool {
        let Done::Accounts(done) = done else {
            return false;
        };
        let AccountsDone {
            found,
            now_ms,
            overview,
        } = *done;
        match overview {
            Ok(overview) => self.apply_overview(overview, now_ms),
            Err(error) => self.problem = Some(error),
        }
        match found {
            Finding::Nothing => {}
            Finding::Logins(logins) => self.add.found = logins,
            Finding::Added(accounts) => self.added(&accounts),
            Finding::NotAdded(error) => {
                self.add.step = AddStep::Paste {
                    choice: self.choice,
                    error: Some(error),
                };
            }
            Finding::Failed(error) => self.problem = Some(error),
            Finding::Migrated(view) => self.migrate = Some(*view),
        }
        true
    }

    fn apply_overview(&mut self, overview: Overview, now_ms: i64) {
        self.problem = None;
        self.accounts = view_of(&overview.index, overview.helper, now_ms, self.can_run_cli);
        self.mapping.index = overview.index;
    }

    /// The dialog's last page: who is in, which organisations, how many clones this account serves.
    fn added(&mut self, accounts: &[Account]) {
        let Some(account) = accounts.first() else {
            return;
        };
        let total = u32::try_from(self.mapping.repos.len()).unwrap_or(u32::MAX);
        let matched = self
            .mapping
            .repos
            .iter()
            .filter(|row| {
                matches!(
                    choose(&self.mapping.index, &row.host, Some(&row.path)),
                    AccountChoice::Account { id, .. } if id == account.id
                )
            })
            .count();
        self.add.step = AddStep::Done {
            login: account.login.clone(),
            host: account.host.clone(),
            forge: account.forge,
            orgs: account.orgs.clone(),
            clones: (total > 0).then(|| (u32::try_from(matched).unwrap_or(u32::MAX), total)),
        };
    }
}

/// The pages: a small row to switch between the list and the Git page, then the page itself.
/// `now_ms` is the time the cards' "renews in 3 days" counts from.
#[must_use]
pub fn accounts_page_dom(page: &AccountsPage, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let body = match page.screen {
        AccountsScreen::List => accounts_dom(&page.accounts, wide, bound),
        AccountsScreen::Add => Dom::create_div()
            .with_css("max-width: 560px; margin: 16px;")
            .with_child(add_dom(&page.add, bound)),
        AccountsScreen::Mapping => mapping_dom(&page.mapping, wide, bound),
        AccountsScreen::Migrate => match &page.migrate {
            Some(view) => migrate_dom(view, now_ms, wide, bound),
            None => pieces::text(t("azforge-ap-migrate-none")).with_css("margin: 16px;"),
        },
    };
    let mut rows: Vec<Dom> = Vec::new();
    if page.screen == AccountsScreen::List || page.screen == AccountsScreen::Mapping {
        rows.push(switch_dom(page.screen, bound));
    }
    if let Some(error) = &page.problem {
        rows.push(notice(&error_text(error), bound));
    }
    rows.push(body);
    pieces::column("flex-grow: 1; min-height: 0px; overflow-y: auto;", rows)
}

/// Accounts or Git.
fn switch_dom(selected: AccountsScreen, bound: &Bound) -> Dom {
    let pill = |label: String, on: bool, action: Action| {
        let css = if on {
            "padding: 6px 14px; margin-right: 6px; border-radius: 8px; font-weight: bold; background: system:accent; color: system:accent-text;"
        } else {
            "padding: 6px 14px; margin-right: 6px; border-radius: 8px;"
        };
        bound.clickable(
            pieces::text(label.clone()).with_css(css),
            &label,
            AccessibilityRole::PageTab,
            action,
        )
    };
    pieces::flex_row(
        "padding: 8px 16px; flex-shrink: 0;",
        vec![
            pill(
                t("azforge-acct-title"),
                selected == AccountsScreen::List,
                Action::OpenAccounts,
            ),
            pill(
                t("azforge-ap-git"),
                selected == AccountsScreen::Mapping,
                Action::OpenMapping,
            ),
        ],
    )
}

#[cfg(test)]
#[path = "accounts_page_test.rs"]
mod accounts_page_test;
