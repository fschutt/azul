//! The accounts pages: what a click does, what a job reads and writes, what comes back. The doors
//! are stand-ins and the git configuration is a text in memory; git itself is the one real program
//! (for the copy), and that test is skipped where it is not installed.

use std::{
    process::Command,
    sync::{Mutex, PoisonError},
};

use azul_forge::{
    accounts::{Grant, IndexFile, SignIn},
    cli::ProcessSpawner,
    connect::DoorMaker,
    remote_url::Scheme,
    standin::{StandIn, SIGNED_IN_AS},
    testkit::{memory_grants, ScriptedSpawner},
    time::parse_iso8601_ms,
    transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind},
};

use super::*;
use crate::{
    l10n::in_english,
    place::{Place, Screen},
};

const NOW: i64 = 1_800_000_000_000;

fn stamp() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

/// A host that refuses every sign-in.
struct Refuse;

impl ApiTransport for Refuse {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }

    fn send(&self, _request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        Ok(ApiReply {
            status: 401,
            headers: Vec::new(),
            body: br#"{"message":"Bad credentials"}"#.to_vec(),
        })
    }
}

struct Doors {
    github: Arc<StandIn>,
    refuse: bool,
}

impl DoorMaker for Doors {
    fn http(&self, _root: &ApiRoot, _token: Option<Secret>) -> Box<dyn ApiTransport> {
        if self.refuse {
            Box::new(Refuse)
        } else {
            Box::new(self.github.clone())
        }
    }

    fn cli(
        &self,
        _tool: CliTool,
        _host: &str,
        _login: &str,
    ) -> Result<Box<dyn ApiTransport>, ForgeError> {
        Err(ForgeError::DoorClosed(DoorProblem::NotSignedIn))
    }
}

/// A git configuration in memory.
#[derive(Default)]
struct MemConfig(Mutex<String>);

impl ConfigStore for MemConfig {
    fn read(&self) -> Result<String, ForgeError> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn write(&self, text: &str) -> Result<(), ForgeError> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = text.to_string();
        Ok(())
    }
}

struct Rig {
    env: AccountsEnv,
    config: Arc<MemConfig>,
    spawner: Arc<ScriptedSpawner>,
}

fn rig(name: &str, refuse: bool) -> Rig {
    let dir = std::env::temp_dir().join(format!("azforge-accpage-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let config = Arc::new(MemConfig::default());
    let spawner = Arc::new(ScriptedSpawner::new());
    let doors = Doors {
        github: Arc::new(StandIn::payments_api(stamp())),
        refuse,
    };
    Rig {
        env: AccountsEnv {
            forge: ForgeEnv {
                index: IndexFile::at(dir.join("accounts.json")),
                grants: memory_grants(),
                doors: Arc::new(doors),
                refresher: None,
                copy: None,
            },
            spawner: Some(spawner.clone()),
            git_config: Some(config.clone()),
        },
        config,
        spawner,
    }
}

fn add(env: &AccountsEnv, host: &str, login: &str, forge: ForgeKind, token: bool) -> AccountId {
    let account = Account::new(forge, host, login, SignIn::Pasted, NOW);
    let id = account.id.clone();
    env.forge
        .index
        .edit(|i| i.upsert(account.clone()))
        .expect("written");
    if token {
        env.forge
            .grants
            .save(&id, &Grant::pasted(Secret::new("tok-1")))
            .expect("saved");
    }
    id
}

/// Runs the job of a step the way a thread would and finishes it.
fn settle(page: &mut AccountsPage, step: Step) -> bool {
    let job = step.job.expect("a job");
    page.finish(job.run())
}

fn page(rig: &Rig) -> AccountsPage {
    let mut page = AccountsPage::new(true);
    let step = page.reload(&rig.env, NOW);
    assert!(settle(&mut page, step));
    page
}

fn remote() -> RemoteRef {
    RemoteRef {
        host: String::from("github.com"),
        segments: vec![String::from("acme"), String::from("payments-api")],
        scheme: Scheme::Https,
    }
}

#[test]
fn the_page_reads_the_accounts_and_the_credential_helper() {
    let rig = rig("read", false);
    add(&rig.env, "github.com", "mia-k", ForgeKind::Github, true);
    add(&rig.env, "gitlab.example", "mia", ForgeKind::Gitlab, true);
    let page = page(&rig);
    assert_eq!(page.accounts.rows.len(), 2);
    assert_eq!(page.mapping.index.accounts.len(), 2);
    assert_eq!(
        page.accounts.helper,
        HelperCard::Hosts {
            set: Vec::new(),
            missing: vec![String::from("github.com"), String::from("gitlab.example")],
        }
    );
    assert!(page.problem.is_none());
}

#[test]
fn the_helper_is_written_for_the_hosts_of_the_accounts_and_the_card_follows() {
    let rig = rig("helper", false);
    add(&rig.env, "github.com", "mia-k", ForgeKind::Github, true);
    rig.config.write("[user]\n\tname = Mia\n").expect("seeded");
    let mut page = page(&rig);
    let step = page.act(Action::SetUpHelper, &rig.env, NOW);
    assert!(settle(&mut page, step));
    let text = rig.config.read().expect("config");
    assert!(text.starts_with("[user]\n\tname = Mia\n"), "{text}");
    assert!(text.contains("[credential \"https://github.com\"]"));
    assert_eq!(
        page.accounts.helper,
        HelperCard::Hosts {
            set: vec![String::from("github.com")],
            missing: Vec::new()
        }
    );
}

#[test]
fn a_device_with_no_git_has_the_card_that_says_so() {
    let mut rig = rig("nogit", false);
    rig.env.git_config = None;
    add(&rig.env, "github.com", "mia-k", ForgeKind::Github, true);
    let page = page(&rig);
    assert_eq!(page.accounts.helper, HelperCard::NoGit);
    let mut page = page;
    let step = page.act(Action::SetUpHelper, &rig.env, NOW);
    assert!(settle(&mut page, step));
    assert!(matches!(
        page.problem,
        Some(ForgeError::DoorClosed(DoorProblem::Unavailable))
    ));
}

#[test]
fn the_dialog_lists_the_logins_of_the_own_cli_that_are_not_accounts_yet() {
    let rig = rig("scan", false);
    rig.spawner
        .push_output(0, "gh version 2.103.3 (2026-10-26)\n", "");
    rig.spawner.push_output(
        0,
        "github.com\n  \u{2713} Logged in to github.com account octo-work (keyring)\n  - Active account: true\n  \u{2713} Logged in to github.com account octo-home (keyring)\n  - Active account: false\n",
        "",
    );
    add(&rig.env, "github.com", "octo-home", ForgeKind::Github, true);
    let mut page = page(&rig);
    let step = page.act(Action::AddAccount, &rig.env, NOW);
    assert_eq!(page.screen, AccountsScreen::Add);
    assert!(settle(&mut page, step));
    assert_eq!(
        page.add.found,
        vec![Found {
            forge: ForgeKind::Github,
            host: String::from("github.com"),
            login: String::from("octo-work")
        }]
    );
}

#[test]
fn a_pasted_token_is_checked_stored_and_forgotten_by_the_page() {
    let _words = in_english();
    let rig = rig("paste", false);
    let mut page = page(&rig);
    page.act(Action::AddAccount, &rig.env, NOW);
    page.act(Action::PickDoor(Choice::Github), &rig.env, NOW);
    assert!(matches!(
        page.add.step,
        AddStep::Paste {
            choice: Choice::Github,
            error: None
        }
    ));
    let typed = page.act(
        Action::Typed(Field::Token, Secret::new("ghp_never_show_this")),
        &rig.env,
        NOW,
    );
    assert!(!typed.redraw && typed.job.is_none());
    let step = page.act(Action::SubmitAdd, &rig.env, NOW);
    assert!(matches!(page.add.step, AddStep::Checking { .. }));
    assert!(
        page.token.is_empty(),
        "the job has the token, the page does not"
    );
    assert!(!format!("{page:?}").contains("ghp_never_show_this"));
    assert!(settle(&mut page, step));
    match &page.add.step {
        AddStep::Done {
            login, host, forge, ..
        } => {
            assert_eq!(login, SIGNED_IN_AS);
            assert_eq!(host, "github.com");
            assert_eq!(*forge, ForgeKind::Github);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(page.accounts.rows.len(), 1);
    let id = AccountId::of("github.com", SIGNED_IN_AS);
    assert!(rig.env.forge.grants.exists(&id).expect("keyring"));
}

#[test]
fn an_empty_token_and_a_refused_one_bring_the_field_back_with_the_reason() {
    let rig = rig("refused", true);
    let mut page = page(&rig);
    page.act(Action::PickDoor(Choice::Github), &rig.env, NOW);
    let empty = page.act(Action::SubmitAdd, &rig.env, NOW);
    assert!(empty.job.is_none() && empty.redraw);
    assert!(matches!(
        &page.add.step,
        AddStep::Paste {
            error: Some(ForgeError::Limit(_)),
            ..
        }
    ));
    page.act(
        Action::Typed(Field::Token, Secret::new("ghp_wrong")),
        &rig.env,
        NOW,
    );
    let step = page.act(Action::SubmitAdd, &rig.env, NOW);
    assert!(settle(&mut page, step));
    assert!(
        matches!(
            &page.add.step,
            AddStep::Paste {
                choice: Choice::Github,
                error: Some(ForgeError::Unauthorized)
            }
        ),
        "{:?}",
        page.add.step
    );
    assert!(
        page.accounts.rows.is_empty(),
        "nothing is added for a token that does not work"
    );
}

#[test]
fn a_cli_login_that_cannot_be_used_says_why_and_offers_the_token() {
    let rig = rig("cli", false);
    let mut page = page(&rig);
    page.add.found = vec![Found {
        forge: ForgeKind::Github,
        host: String::from("github.com"),
        login: String::from("octo-work"),
    }];
    // The script is empty: the program cannot be run.
    let step = page.act(Action::UseCli(0), &rig.env, NOW);
    assert!(matches!(page.add.step, AddStep::Checking { .. }));
    assert!(settle(&mut page, step));
    assert!(
        matches!(&page.add.step, AddStep::Paste { error: Some(_), .. }),
        "{:?}",
        page.add.step
    );
    assert!(
        page.act(Action::UseCli(5), &rig.env, NOW).job.is_none(),
        "no such entry"
    );
}

#[test]
fn signing_out_removes_the_account_and_its_token() {
    let rig = rig("signout", false);
    let id = add(&rig.env, "github.com", "mia-k", ForgeKind::Github, true);
    add(&rig.env, "gitlab.example", "mia", ForgeKind::Gitlab, true);
    let mut page = page(&rig);
    let step = page.act(Action::SignOut(id.0.clone()), &rig.env, NOW);
    assert!(settle(&mut page, step));
    assert_eq!(page.accounts.rows.len(), 1);
    assert!(!rig.env.forge.grants.exists(&id).expect("keyring"));
    assert!(rig
        .env
        .forge
        .index
        .read()
        .expect("index")
        .get(&id)
        .is_none());
}

#[test]
fn signing_in_again_opens_the_door_of_that_account() {
    let rig = rig("again", false);
    let enterprise = add(&rig.env, "ghe.corp.example", "mia", ForgeKind::Github, true);
    let hosted = add(&rig.env, "gitlab.com", "mia", ForgeKind::Gitlab, true);
    let mut page = page(&rig);
    let step = page.act(Action::SignInAgain(enterprise.0.clone()), &rig.env, NOW);
    assert!(step.redraw && step.job.is_none());
    assert_eq!(page.screen, AccountsScreen::Add);
    assert!(matches!(
        page.add.step,
        AddStep::Paste {
            choice: Choice::GithubEnterprise,
            ..
        }
    ));
    assert_eq!(page.host, "ghe.corp.example");
    page.act(Action::SignInAgain(hosted.0.clone()), &rig.env, NOW);
    assert!(matches!(
        page.add.step,
        AddStep::Paste {
            choice: Choice::Gitlab,
            ..
        }
    ));
}

#[test]
fn a_rule_is_written_to_the_index_and_taken_back() {
    let rig = rig("pins", false);
    let work = add(&rig.env, "github.com", "mia-work", ForgeKind::Github, true);
    add(&rig.env, "github.com", "mia-home", ForgeKind::Github, true);
    let mut page = page(&rig);
    page.act(Action::OpenMapping, &rig.env, NOW);
    assert_eq!(page.screen, AccountsScreen::Mapping);
    let step = page.act(
        Action::PinRule(String::from("github.com/acme/*"), work.clone()),
        &rig.env,
        NOW,
    );
    assert!(settle(&mut page, step));
    let index = rig.env.forge.index.read().expect("index");
    assert_eq!(index.pins.len(), 1);
    assert_eq!(page.mapping.index.pins.len(), 1);
    let step = page.act(
        Action::RemovePin(String::from("github.com/acme/*")),
        &rig.env,
        NOW,
    );
    assert!(settle(&mut page, step));
    assert!(rig.env.forge.index.read().expect("index").pins.is_empty());
    let more = page.act(Action::ToggleAllRepos, &rig.env, NOW);
    assert!(more.redraw && more.job.is_none());
    assert!(page.mapping.show_all);
}

#[test]
fn the_dialog_counts_the_clones_the_new_account_serves() {
    let rig = rig("clones", false);
    let mut page = page(&rig);
    page.set_repos(vec![
        RepoRow {
            host: String::from("github.com"),
            path: String::from("acme/payments-api"),
        },
        RepoRow {
            host: String::from("github.com"),
            path: String::from("acme/web"),
        },
        RepoRow {
            host: String::from("gitlab.com"),
            path: String::from("g/p"),
        },
    ]);
    page.act(Action::PickDoor(Choice::Github), &rig.env, NOW);
    page.act(
        Action::Typed(Field::Token, Secret::new("ghp_x")),
        &rig.env,
        NOW,
    );
    let step = page.act(Action::SubmitAdd, &rig.env, NOW);
    assert!(settle(&mut page, step));
    match &page.add.step {
        AddStep::Done { clones, .. } => assert_eq!(*clones, Some((2, 3))),
        other => panic!("{other:?}"),
    }
}

#[test]
fn closing_the_dialog_goes_back_to_the_list_and_drops_a_typed_token() {
    let rig = rig("cancel", false);
    let mut page = page(&rig);
    page.act(Action::PickDoor(Choice::Github), &rig.env, NOW);
    page.act(
        Action::Typed(Field::Token, Secret::new("ghp_typed")),
        &rig.env,
        NOW,
    );
    let step = page.act(Action::CancelAdd, &rig.env, NOW);
    assert_eq!(page.screen, AccountsScreen::List);
    assert!(page.token.is_empty());
    assert!(matches!(page.add.step, AddStep::Choose));
    assert!(settle(&mut page, step));
}

#[test]
fn the_pages_of_the_places_are_handed_back_and_the_two_kinds_of_answer_do_not_mix() {
    let rig = rig("outward", false);
    let mut page = page(&rig);
    for action in [
        Action::Tab(crate::tabs::RepoTab::Issues),
        Action::OpenFile(String::from("a.rs")),
        Action::Clone,
    ] {
        let step = page.act(action.clone(), &rig.env, NOW);
        assert_eq!(step.outward, Some(action));
    }
    // No repository named: the migration is the app's to place.
    assert_eq!(
        page.act(Action::OpenMigrate, &rig.env, NOW).outward,
        Some(Action::OpenMigrate)
    );
    // A job of a place is no answer for the accounts page, and the other way round.
    let forge = rig.env.forge.clone();
    let mut place = Place::new(remote());
    let repo_job = place.reload(&forge, NOW).job.expect("a job");
    assert!(!page.finish(repo_job.run()));
    let accounts_job = page.reload(&rig.env, NOW).job.expect("a job");
    assert!(!place.finish(accounts_job.run()));
    assert_eq!(place.screen, Screen::Code);
}

#[test]
fn the_dry_run_reads_the_repository_through_its_account() {
    let rig = rig("dry", false);
    add(&rig.env, "github.com", "mia-k", ForgeKind::Github, true);
    let mut page = page(&rig);
    page.set_target(Some(MigrateTarget {
        remote: remote(),
        folder: String::from("unused"),
    }));
    let step = page.act(Action::OpenMigrate, &rig.env, NOW);
    assert!(step.redraw && step.job.is_none());
    assert_eq!(page.screen, AccountsScreen::Migrate);
    let step = page.act(Action::SetMigrateStep(MigrateStep::Check), &rig.env, NOW);
    assert!(settle(&mut page, step));
    let view = page.migrate.as_ref().expect("the page");
    assert!(view.error.is_none(), "{:?}", view.error);
    assert!(view.dry.is_some());
    assert_eq!(view.login, "mia-k");
    assert!(matches!(view.source, Source::Live { .. }));
}

#[test]
fn the_copy_goes_into_the_refs_of_a_real_repository() {
    let rig = rig("copy", false);
    let folder = std::env::temp_dir().join(format!("azforge-accpage-{}-repo", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    if std::fs::create_dir_all(&folder).is_err()
        || !Command::new("git")
            .args(["init", "--quiet", "--bare"])
            .arg(&folder)
            .status()
            .is_ok_and(|s| s.success())
    {
        return;
    }
    let mut env = rig.env.clone();
    env.spawner = Some(Arc::new(ProcessSpawner::default()));
    add(&env, "github.com", "mia-k", ForgeKind::Github, true);
    let mut page = AccountsPage::new(true);
    page.set_target(Some(MigrateTarget {
        remote: remote(),
        folder: folder.display().to_string(),
    }));
    page.act(Action::OpenMigrate, &env, NOW);
    let step = page.act(Action::StartCopy, &env, NOW);
    assert!(settle(&mut page, step));
    let view = page.migrate.as_ref().expect("the page");
    assert!(view.store_failed.is_none(), "{:?}", view.store_failed);
    let copied = view.copied.as_ref().expect("a copy");
    assert!(copied.items > 0, "{copied:?}");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_device_that_starts_no_program_cannot_copy_and_says_so() {
    let mut rig = rig("nocli", false);
    rig.env.spawner = None;
    add(&rig.env, "github.com", "mia-k", ForgeKind::Github, true);
    let mut page = AccountsPage::new(false);
    page.set_target(Some(MigrateTarget {
        remote: remote(),
        folder: String::from("x"),
    }));
    page.act(Action::OpenMigrate, &rig.env, NOW);
    let step = page.act(Action::StartCopy, &rig.env, NOW);
    assert!(settle(&mut page, step));
    let view = page.migrate.as_ref().expect("the page");
    assert!(
        matches!(
            view.error,
            Some(ForgeError::DoorClosed(DoorProblem::Unavailable))
        ),
        "{:?}",
        view.error
    );
}

#[test]
fn every_page_builds() {
    let _words = in_english();
    let rig = rig("dom", false);
    let mut page = page(&rig);
    let bound = Bound::new(&RefAny::new(0_u8), |_, _, _| Update::DoNothing);
    let list = accounts_page_dom(&page, NOW, true, &bound).node_count();
    for screen in [
        AccountsScreen::Add,
        AccountsScreen::Mapping,
        AccountsScreen::Migrate,
        AccountsScreen::List,
    ] {
        page.screen = screen;
        for wide in [true, false] {
            assert!(
                accounts_page_dom(&page, NOW, wide, &bound).node_count() > 1,
                "{screen:?}"
            );
        }
    }
    page.screen = AccountsScreen::List;
    page.problem = Some(ForgeError::Unauthorized);
    assert!(accounts_page_dom(&page, NOW, true, &bound).node_count() > list);
}
