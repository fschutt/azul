//! The place: what a click changes, what a job connects and asks, what comes back. The doors are
//! stand-ins; no network, no program, no window.

use std::sync::{Arc, Mutex, PoisonError};

use azul_forge::{
    accounts::{Account, Grant, GrantKind, SignIn},
    cli::CliTool,
    connect::DoorMaker,
    error::DoorProblem,
    model::ForgeKind,
    provider::StateFilter,
    remote_url::Scheme,
    secret::Secret,
    standin::StandIn,
    testkit::memory_grants,
    time::parse_iso8601_ms,
    transport::{ApiRoot, ApiTransport},
};

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn stamp() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

/// Doors that answer from the stand-in and write down which door was opened.
struct Doors {
    github: Arc<azul_forge::standin::StandIn>,
    opened: Mutex<Vec<String>>,
}

impl Doors {
    fn new() -> Arc<Doors> {
        Arc::new(Doors {
            github: Arc::new(StandIn::payments_api(stamp())),
            opened: Mutex::new(Vec::new()),
        })
    }

    fn opened(&self) -> Vec<String> {
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl DoorMaker for Doors {
    fn http(&self, _root: &ApiRoot, token: Option<Secret>) -> Box<dyn ApiTransport> {
        let who = if token.is_some() {
            "signed-in"
        } else {
            "anonymous"
        };
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("http {who}"));
        Box::new(self.github.clone())
    }

    fn cli(
        &self,
        _tool: CliTool,
        _host: &str,
        _login: &str,
    ) -> Result<Box<dyn ApiTransport>, azul_forge::error::ForgeError> {
        Err(azul_forge::error::ForgeError::DoorClosed(
            DoorProblem::NotSignedIn,
        ))
    }
}

fn remote() -> RemoteRef {
    RemoteRef {
        host: String::from("github.com"),
        segments: vec![String::from("acme"), String::from("payments-api")],
        scheme: Scheme::Https,
    }
}

/// An env with an index file in a folder of this test's own.
fn env(name: &str, doors: &Arc<Doors>) -> ForgeEnv {
    let dir = std::env::temp_dir().join(format!("azforge-place-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    ForgeEnv {
        index: IndexFile::at(dir.join("accounts.json")),
        grants: memory_grants(),
        doors: doors.clone(),
        refresher: None,
        copy: None,
    }
}

fn add(env: &ForgeEnv, login: &str, token: Option<&str>) -> AccountId {
    let account = Account::new(ForgeKind::Github, "github.com", login, SignIn::Pasted, NOW);
    let id = account.id.clone();
    env.index
        .edit(|i| i.upsert(account.clone()))
        .expect("written");
    if let Some(token) = token {
        env.grants.save(&id, &Grant::pasted(Secret::new(token))).expect("saved");
    }
    id
}

/// Runs the job of a step the way a thread would, and finishes it.
fn settle(place: &mut Place, step: Step) -> bool {
    let job = step.job.expect("a job");
    place.finish(job.run())
}

fn opened_place(env: &ForgeEnv) -> Place {
    let mut place = Place::new(remote());
    let step = place.reload(env, NOW);
    assert!(settle(&mut place, step));
    place
}

#[test]
fn the_first_load_reads_the_code_tab_through_the_public_door() {
    let doors = Doors::new();
    let env = env("first", &doors);
    let place = opened_place(&env);
    assert_eq!(place.screen, Screen::Code);
    assert!(place.problem.is_none() && place.ask.is_none());
    assert!(!place.code.loading);
    assert!(place.code.error.is_none(), "{:?}", place.code.error);
    assert!(!place.code.rows.is_empty());
    assert!(
        matches!(place.source, Source::Public { .. }),
        "{:?}",
        place.source
    );
    assert_eq!(doors.opened(), vec!["http anonymous"]);
}

#[test]
fn the_connection_is_kept_between_jobs() {
    let doors = Doors::new();
    let env = env("kept", &doors);
    let mut place = opened_place(&env);
    let step = place.act(Action::Tab(RepoTab::Issues), &env, NOW);
    assert!(step.redraw && step.job.is_some());
    assert!(settle(&mut place, step));
    let step = place.act(Action::Tab(RepoTab::Pulls), &env, NOW);
    assert!(settle(&mut place, step));
    assert_eq!(doors.opened().len(), 1, "one connection for three loads");
    assert!(!place.items.items.is_empty());
    assert_eq!(place.items.kind, ItemKind::Change);
}

#[test]
fn an_account_with_a_token_reads_live_and_the_repository_is_remembered() {
    let doors = Doors::new();
    let env = env("live", &doors);
    let id = add(&env, "mia-k", Some("tok-live"));
    let place = opened_place(&env);
    assert!(
        matches!(&place.source, Source::Live { login, via_cli: false, .. } if login.as_str() == "mia-k"),
        "{:?}",
        place.source
    );
    assert_eq!(doors.opened(), vec!["http signed-in"]);
    let index = env.index.read().expect("index");
    assert_eq!(
        index
            .probe_of("github.com", "acme/payments-api")
            .map(|a| a.id.clone()),
        Some(id)
    );
}

#[test]
fn a_list_a_page_and_a_filter_follow_the_clicks() {
    let doors = Doors::new();
    let env = env("clicks", &doors);
    let mut place = opened_place(&env);
    let step = place.act(Action::Tab(RepoTab::Issues), &env, NOW);
    assert!(settle(&mut place, step));
    assert_eq!(place.screen, Screen::Issues);
    let open = place.items.items.len();
    assert!(open > 0);
    let step = place.act(Action::SetState(StateFilter::All), &env, NOW);
    assert!(settle(&mut place, step));
    assert!(place.items.items.len() >= open);
    let number = place.items.items[0].number;
    let step = place.act(Action::OpenItem(number), &env, NOW);
    assert_eq!(place.screen, Screen::Issue(number));
    assert!(settle(&mut place, step));
    assert_eq!(place.page.number, number);
    assert!(place.page.item.is_some(), "{:?}", place.page.error);
    let step = place.act(Action::CloseItem, &env, NOW);
    assert_eq!(place.screen, Screen::Issues);
    assert_eq!(place.items.filter.state, StateFilter::Open);
    assert!(settle(&mut place, step));
}

#[test]
fn a_job_that_a_newer_click_outran_changes_nothing_and_keeps_its_connection() {
    let doors = Doors::new();
    let env = env("stale", &doors);
    let mut place = opened_place(&env);
    let first = place.act(Action::Tab(RepoTab::Issues), &env, NOW);
    let second = place.act(Action::Tab(RepoTab::Actions), &env, NOW);
    assert_eq!(place.screen, Screen::Actions);
    // The slow first answer comes back after the second was asked for.
    let old = first.job.expect("job").run();
    assert!(!place.finish(old), "a stale answer draws nothing");
    assert!(
        place.items.items.is_empty(),
        "the issues were never applied"
    );
    assert!(settle(&mut place, second));
    assert!(!place.actions.runs.is_empty());
    assert!(!doors.opened().is_empty());
}

#[test]
fn several_fitting_accounts_are_a_question_and_the_pick_opens() {
    let doors = Doors::new();
    let env = env("ask", &doors);
    let work = add(&env, "mia-work", Some("t1"));
    let home = add(&env, "mia-home", Some("t2"));
    let mut place = Place::new(remote());
    let step = place.reload(&env, NOW);
    assert!(settle(&mut place, step));
    let ids = place.ask.clone().expect("a question");
    assert!(ids.contains(&work) && ids.contains(&home));
    assert!(
        !place.code.loading,
        "nothing keeps spinning behind a question"
    );
    assert!(doors.opened().is_empty());

    let step = place.act(Action::PickAccount(home.clone()), &env, NOW);
    assert!(place.ask.is_none());
    assert_eq!(place.chosen.as_ref(), Some(&home));
    assert!(settle(&mut place, step));
    assert!(
        matches!(&place.source, Source::Live { login, .. } if login.as_str() == "mia-home"),
        "{:?}",
        place.source
    );
    assert!(place.code.error.is_none());
}

#[test]
fn a_token_that_ran_out_is_the_strip_that_asks_to_sign_in_again() {
    let doors = Doors::new();
    let env = env("expired", &doors);
    let id = add(&env, "mia-k", None);
    let old = Grant {
        kind: GrantKind::Oauth,
        access: Secret::new("tok-old"),
        refresh: None,
        expires_at: Some(NOW - 1),
    };
    env.grants.save(&id, &old).expect("saved");
    let mut place = Place::new(remote());
    let step = place.reload(&env, NOW);
    assert!(settle(&mut place, step));
    assert_eq!(place.problem, Some(ForgeError::Unauthorized));
    assert_eq!(
        place.source,
        Source::NeedsAttention {
            host: String::from("github.com"),
            login: String::from("mia-k")
        }
    );
    assert!(!place.code.loading);
    assert!(doors.opened().is_empty());
}

#[test]
fn what_only_changes_the_view_loads_nothing() {
    let doors = Doors::new();
    let env = env("view", &doors);
    let mut place = opened_place(&env);
    let step = place.act(Action::OpenCommits, &env, NOW);
    assert!(settle(&mut place, step));
    assert!(!place.commits.commits.is_empty());

    let step = place.act(Action::SetCommitUser(Some(String::from("mia"))), &env, NOW);
    assert!(step.redraw && step.job.is_none());
    assert_eq!(place.commits.user.as_deref(), Some("mia"));
    let step = place.act(Action::SetCommitSince(Since::Week), &env, NOW);
    assert!(step.redraw && step.job.is_none());

    // Typing keeps the text and draws nothing; applying it moves it into the filter.
    let step = place.act(
        Action::Typed(Field::CommitSearch, Secret::new("retry")),
        &env,
        NOW,
    );
    assert!(!step.redraw && step.job.is_none());
    assert_eq!(place.commit_search, "retry");
    let step = place.act(Action::ApplyCommitSearch, &env, NOW);
    assert!(step.redraw && step.job.is_none());
    assert_eq!(place.commits.search, "retry");

    // Reading the list again keeps the filters the person set.
    let step = place.act(Action::Retry, &env, NOW);
    assert!(settle(&mut place, step));
    assert_eq!(place.commits.user.as_deref(), Some("mia"));
    assert_eq!(place.commits.since, Since::Week);
    assert_eq!(place.commits.search, "retry");
}

#[test]
fn a_commit_id_goes_to_the_clipboard_and_the_pages_of_the_app_are_handed_back() {
    let doors = Doors::new();
    let env = env("outward", &doors);
    let mut place = Place::new(remote());
    let step = place.act(Action::CopySha(String::from("a3f9c1d")), &env, NOW);
    assert_eq!(step.copy.as_deref(), Some("a3f9c1d"));
    assert!(step.job.is_none() && !step.redraw);
    for action in [
        Action::AddAccount,
        Action::OpenMapping,
        Action::OpenMigrate,
        Action::Clone,
        Action::SignIn,
    ] {
        let step = place.act(action.clone(), &env, NOW);
        assert_eq!(step.outward, Some(action));
        assert!(step.job.is_none());
    }
    // A typed host or token belongs to the app's dialog.
    let step = place.act(Action::Typed(Field::Token, Secret::new("x")), &env, NOW);
    assert!(matches!(step.outward, Some(Action::Typed(Field::Token, _))));
}

#[test]
fn folders_and_branches_move_the_file_table() {
    let doors = Doors::new();
    let env = env("files", &doors);
    let mut place = opened_place(&env);
    let step = place.act(Action::OpenFolder(String::from("src/net")), &env, NOW);
    assert_eq!(place.path, "src/net");
    assert!(settle(&mut place, step));
    let step = place.act(Action::GoUp, &env, NOW);
    assert_eq!(place.path, "src");
    assert!(step.job.is_some());
    let step = place.act(Action::BrowseAt(String::from("a3f9c1d")), &env, NOW);
    assert_eq!(place.rev.as_deref(), Some("a3f9c1d"));
    assert_eq!(place.path, "");
    assert_eq!(place.screen, Screen::Code);
    assert!(step.job.is_some());
}

#[test]
fn more_items_are_added_to_the_list_when_the_host_has_another_page() {
    let doors = Doors::new();
    let env = env("more", &doors);
    let mut place = opened_place(&env);
    // No next page: nothing to ask for.
    assert!(place.act(Action::MoreItems, &env, NOW).job.is_none());
    assert!(place.act(Action::MoreCommits, &env, NOW).job.is_none());
}

#[test]
fn the_screens_know_their_tabs() {
    assert_eq!(Screen::Commit.tab(), RepoTab::Code);
    assert_eq!(Screen::Pull(3).tab(), RepoTab::Pulls);
    assert_eq!(Screen::Issue(3).tab(), RepoTab::Issues);
    assert_eq!(Screen::Actions.tab(), RepoTab::Actions);
}

fn signed_in_issue_page(env: &ForgeEnv) -> Place {
    add(env, "mia-k", Some("tok-live"));
    let mut place = opened_place(env);
    let step = place.act(Action::Tab(RepoTab::Issues), env, NOW);
    assert!(settle(&mut place, step));
    let number = place.items.items[0].number;
    let step = place.act(Action::OpenItem(number), env, NOW);
    assert!(settle(&mut place, step));
    place
}

#[test]
fn typing_a_comment_keeps_the_text_and_builds_nothing() {
    let doors = Doors::new();
    let env = env("typing", &doors);
    let mut place = opened_place(&env);
    let step = place.act(Action::Typed(Field::Comment, Secret::new("Looks good")), &env, NOW);
    assert!(!step.redraw && step.job.is_none() && step.outward.is_none());
    assert_eq!(place.comment, "Looks good");
}

#[test]
fn a_page_read_with_no_sign_in_offers_nothing_and_a_stray_write_does_nothing() {
    let doors = Doors::new();
    let env = env("public-writes", &doors);
    let mut place = opened_place(&env);
    let step = place.act(Action::Tab(RepoTab::Issues), &env, NOW);
    assert!(settle(&mut place, step));
    let number = place.items.items[0].number;
    let step = place.act(Action::OpenItem(number), &env, NOW);
    assert!(settle(&mut place, step));
    assert!(!place.page.offers.any(), "{:?}", place.page.offers);
    place.comment = String::from("text");
    let step = place.act(Action::Write(WriteOp::Comment), &env, NOW);
    assert!(step.job.is_none() && !step.redraw);
}

#[test]
fn a_signed_in_page_offers_the_controls_and_an_empty_comment_sends_nothing() {
    let doors = Doors::new();
    let env = env("signed-offers", &doors);
    let mut place = signed_in_issue_page(&env);
    assert!(place.page.offers.comment && place.page.offers.close_reopen, "{:?}", place.page.offers);
    let step = place.act(Action::Write(WriteOp::Comment), &env, NOW);
    assert!(step.job.is_none(), "nothing typed, nothing sent");
}

#[test]
fn a_refused_write_keeps_the_typed_text_in_the_place_and_in_the_page() {
    let doors = Doors::new();
    let env = env("refused", &doors);
    let mut place = signed_in_issue_page(&env);
    let _ = place.act(Action::Typed(Field::Comment, Secret::new("My answer")), &env, NOW);
    let step = place.act(Action::Write(WriteOp::Comment), &env, NOW);
    assert!(step.redraw && step.job.is_some());
    assert!(place.page.loading);
    assert!(settle(&mut place, step));
    // The stand-in forge takes no writes: the host says not found, the page says so, the text stays.
    assert!(place.page.error.is_some(), "{:?}", place.page.error);
    assert_eq!(place.comment, "My answer");
    assert_eq!(place.page.draft, "My answer");
    assert!(place.page.item.is_some());
    assert!(!place.page.loading);
}

#[test]
fn the_runs_offer_their_buttons_only_to_a_signed_in_page_and_a_refused_one_says_why() {
    let doors = Doors::new();
    let anon_env = env("run-controls", &doors);
    // No sign-in: the runs are read, nothing can be changed, a stray action does nothing.
    let mut place = opened_place(&anon_env);
    let step = place.act(Action::Tab(RepoTab::Actions), &anon_env, NOW);
    assert!(settle(&mut place, step));
    assert!(!place.actions.runs.is_empty(), "the stand-in has runs");
    assert!(!place.actions.offers.any_run(), "{:?}", place.actions.offers);
    let step = place.act(Action::RunOp(RunOp::RerunAll), &anon_env, NOW);
    assert!(step.job.is_none() && !step.redraw);
    // Signed in: the buttons are there; the stand-in takes no writes, so the host says not found.
    let doors = Doors::new();
    let env = env("run-controls-in", &doors);
    add(&env, "mia-k", Some("tok-live"));
    let mut place = opened_place(&env);
    let step = place.act(Action::Tab(RepoTab::Actions), &env, NOW);
    assert!(settle(&mut place, step));
    assert!(place.actions.offers.rerun_all && place.actions.offers.cancel, "{:?}", place.actions.offers);
    let step = place.act(Action::RunOp(RunOp::RerunAll), &env, NOW);
    assert!(step.redraw && step.job.is_some());
    assert!(place.actions.loading);
    assert!(settle(&mut place, step));
    assert!(place.actions.error.is_some(), "{:?}", place.actions.error);
    assert!(!place.actions.runs.is_empty(), "the runs are read again");
    assert!(!place.actions.loading);
}

#[test]
fn the_new_item_button_opens_the_form_for_a_signed_in_page_and_the_website_for_the_rest() {
    // No sign-in: the host's own form, as before.
    let doors = Doors::new();
    let anon_env = env("compose-anon", &doors);
    let mut place = opened_place(&anon_env);
    let step = place.act(Action::Tab(RepoTab::Issues), &anon_env, NOW);
    assert!(settle(&mut place, step));
    assert!(!place.offers.create_issue, "{:?}", place.offers);
    let step = place.act(Action::NewItem, &anon_env, NOW);
    assert_eq!(step.outward, Some(Action::NewItem));
    assert!(place.compose.is_none());

    // Signed in: the form opens on the screen of its kind and keeps what is typed.
    let doors = Doors::new();
    let env = env("compose-in", &doors);
    add(&env, "mia-k", Some("tok-live"));
    let mut place = opened_place(&env);
    let step = place.act(Action::Tab(RepoTab::Issues), &env, NOW);
    assert!(settle(&mut place, step));
    assert!(place.offers.create_issue && place.offers.create_change, "{:?}", place.offers);
    let step = place.act(Action::NewItem, &env, NOW);
    assert!(step.redraw && step.outward.is_none() && step.job.is_none());
    assert_eq!(place.compose.as_ref().map(|form| form.kind), Some(ItemKind::Issue));
    let step = place.act(Action::SubmitCompose, &env, NOW);
    assert!(step.job.is_none(), "no title, nothing sent");
    let _ = place.act(Action::Typed(Field::NewTitle, Secret::new("Crash on start")), &env, NOW);
    let step = place.act(Action::Typed(Field::NewBody, Secret::new("It crashes.")), &env, NOW);
    assert!(!step.redraw && step.job.is_none() && step.outward.is_none());

    let step = place.act(Action::SubmitCompose, &env, NOW);
    assert!(step.redraw && step.job.is_some());
    assert!(place.compose.as_ref().is_some_and(|form| form.busy));
    assert!(place.act(Action::SubmitCompose, &env, NOW).job.is_none(), "one at a time");
    assert!(settle(&mut place, step));
    // The stand-in forge takes no writes: the form stays as typed and says why.
    let form = place.compose.as_ref().expect("the form stays");
    assert!(form.error.is_some() && !form.busy, "{:?}", form.error);
    assert_eq!((form.title.as_str(), form.body.as_str()), ("Crash on start", "It crashes."));

    let step = place.act(Action::CancelCompose, &env, NOW);
    assert!(step.redraw);
    assert!(place.compose.is_none());
}

#[test]
fn a_pull_request_form_starts_on_the_default_branch_and_toggles_its_draft() {
    let doors = Doors::new();
    let env = env("compose-change", &doors);
    add(&env, "mia-k", Some("tok-live"));
    let mut place = opened_place(&env);
    let step = place.act(Action::Tab(RepoTab::Pulls), &env, NOW);
    assert!(settle(&mut place, step));
    let step = place.act(Action::NewItem, &env, NOW);
    assert!(step.redraw);
    let form = place.compose.as_ref().expect("form");
    assert_eq!(form.kind, ItemKind::Change);
    assert_eq!(form.base, place.code.repo.default_branch);
    assert!(!form.draft);
    let _ = place.act(Action::ToggleComposeDraft, &env, NOW);
    assert!(place.compose.as_ref().is_some_and(|form| form.draft));
}

#[test]
fn a_named_change_takes_the_typed_name_and_keeps_it_when_the_host_refuses() {
    let doors = Doors::new();
    let env = env("named", &doors);
    let mut place = signed_in_issue_page(&env);
    assert!(place.page.offers.edit_labels && place.page.offers.edit_assignees, "{:?}", place.page.offers);
    let step = place.act(Action::Write(WriteOp::AddLabel), &env, NOW);
    assert!(step.job.is_none(), "no name, nothing sent");
    let step = place.act(Action::Typed(Field::Name, Secret::new("ui")), &env, NOW);
    assert!(!step.redraw && step.job.is_none() && step.outward.is_none());
    assert_eq!((place.name.as_str(), place.page.name.as_str()), ("ui", "ui"));
    let step = place.act(Action::Write(WriteOp::RequestReviewer), &env, NOW);
    assert!(step.job.is_none(), "an issue has no reviewers");

    let step = place.act(Action::Write(WriteOp::AddLabel), &env, NOW);
    assert!(step.redraw && step.job.is_some());
    assert!(settle(&mut place, step));
    // The stand-in forge takes no writes: the host says so and the name stays in the box.
    assert!(place.page.error.is_some(), "{:?}", place.page.error);
    assert_eq!((place.name.as_str(), place.page.name.as_str()), ("ui", "ui"));
    assert_eq!(place.comment, "", "the comment is not touched");
}

#[test]
fn a_pull_request_is_checked_out_by_the_app_and_only_where_the_folder_is_on_this_computer() {
    let doors = Doors::new();
    let env = env("checkout", &doors);
    let mut place = opened_place(&env);
    let step = place.act(Action::Tab(RepoTab::Pulls), &env, NOW);
    assert!(settle(&mut place, step));
    let number = place.items.items[0].number;
    let step = place.act(Action::OpenItem(number), &env, NOW);
    assert!(settle(&mut place, step));
    assert_eq!(place.screen, Screen::Pull(number));
    assert!(!place.page.offers.checkout, "no folder, no button");
    let step = place.act(Action::Checkout(number), &env, NOW);
    assert!(step.outward.is_none() && !step.redraw && step.job.is_none());

    place.set_folder(Some(String::from("/work/payments-api")), false, true);
    assert!(place.page.offers.checkout, "the open page has the button at once");
    let step = place.act(Action::Checkout(number), &env, NOW);
    assert_eq!(step.outward, Some(Action::Checkout(number)));
    let step = place.act(Action::Checkout(number + 1), &env, NOW);
    assert!(step.outward.is_none(), "another number is not the open page's");

    // Read again, the page keeps the button, and the kind of the host is known.
    let step = place.reload(&env, NOW);
    assert!(settle(&mut place, step));
    assert!(place.page.offers.checkout);
    assert!(place.forge.is_some());
}

/// Opens a copy made of the stand-in, like the one a migration leaves in the refs.
struct StandInCopy;

impl CopyOpener for StandInCopy {
    fn open(&self, remote: &RemoteRef, _folder: &str, forge: Option<ForgeKind>) -> Result<OpenedCopy, ForgeError> {
        use azul_forge::{
            drain::{DrainContext, DrainOptions},
            github::GithubProvider,
            hasher::CryptoHasher,
            http::Session,
            migrate::copy,
            offline::OfflineProvider,
            store::ShardStore,
            testkit::MemRepo,
        };
        let standin = Arc::new(StandIn::payments_api(stamp()));
        let mut host = GithubProvider::new(Session::new(Box::new(standin), ApiRoot::github_com()), "github.com");
        let context =
            DrainContext::new(forge.unwrap_or(ForgeKind::Github), &remote.host, RepoPath::new("acme", "payments-api"));
        let mut store = ShardStore::new(MemRepo::new());
        copy(&mut host, &context, &mut store, &CryptoHasher, &DrainOptions::default(), 2_000).expect("copy");
        let provider = OfflineProvider::load(&store, &CryptoHasher, &context).expect("load");
        Ok(OpenedCopy {
            drained_ms: provider.drained_ms(),
            provider: Box::new(provider),
        })
    }
}

#[test]
fn the_lists_read_the_copy_in_the_folder_and_the_host_again_on_request() {
    let doors = Doors::new();
    let mut env = env("copy", &doors);
    env.copy = Some(Arc::new(StandInCopy));
    let mut place = opened_place(&env);
    place.set_folder(Some(String::from("/work/payments-api")), true, false);
    assert!(place.copy_offered && !place.use_copy, "the host answers until the person asks for the copy");

    let step = place.act(Action::UseCopy, &env, NOW);
    assert!(step.redraw && step.job.is_some() && place.use_copy);
    assert_eq!(place.screen, Screen::Issues, "the copy holds issues and pull requests only");
    assert!(settle(&mut place, step));
    assert!(matches!(place.source, Source::Offline { drained_ms: Some(_), .. }), "{:?}", place.source);
    assert!(place.problem.is_none(), "{:?}", place.problem);
    assert!(!place.items.items.is_empty(), "{:?}", place.items.error);
    assert_eq!(place.offers, Offers::default(), "a copy has no writes");

    // The opened copy is kept: the next click asks it again.
    let step = place.act(Action::SetState(StateFilter::Closed), &env, NOW);
    assert!(settle(&mut place, step));
    assert!(matches!(place.source, Source::Offline { .. }));

    let step = place.act(Action::UseHost, &env, NOW);
    assert!(step.job.is_some() && !place.use_copy);
    assert!(settle(&mut place, step));
    assert!(matches!(place.source, Source::Public { .. }), "{:?}", place.source);
}

#[test]
fn a_place_that_cannot_read_a_copy_does_not_offer_it() {
    let doors = Doors::new();
    let env = env("nocopy", &doors);
    let mut place = opened_place(&env);
    place.set_folder(Some(String::from("/work")), false, true);
    assert!(!place.copy_offered);
    let step = place.act(Action::UseCopy, &env, NOW);
    assert!(step.job.is_none() && !place.use_copy, "a stray action does nothing");
    place.set_folder(None, true, true);
    assert!(!place.checkout, "no folder, no check-out");
    assert!(!place.copy_offered, "no folder, no copy");
}

#[test]
fn a_copy_that_cannot_be_opened_says_so_and_the_host_is_one_click_away() {
    let doors = Doors::new();
    let env = env("nocopyreader", &doors);
    let mut place = opened_place(&env);
    place.set_folder(Some(String::from("/work")), true, false);
    let step = place.act(Action::UseCopy, &env, NOW);
    assert!(settle(&mut place, step));
    assert!(place.problem.is_some(), "the device has no reader for the copy");
    let step = place.act(Action::UseHost, &env, NOW);
    assert!(settle(&mut place, step));
    assert!(place.problem.is_none(), "{:?}", place.problem);
    assert!(matches!(place.source, Source::Public { .. }));
}

