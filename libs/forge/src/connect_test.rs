//! From a repository to a provider: the account, the door, the order of the doors, and that no
//! token shows. The doors are stand-ins; nothing touches the network or starts a program.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::accounts::{Account, Grant, GrantKind, SignIn};
use crate::error::DoorProblem;
use crate::provider::RepoPath;
use crate::remote_url::Scheme;
use crate::standin::{GitlabStandIn, StandIn, GITLAB_HOST};
use crate::time::parse_iso8601_ms;

const NOW: i64 = 1_800_000_000_000;
const TOKEN: &str = "ghp_secretsecretsecret";

fn stamp() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

/// Doors that answer from the stand-ins and write down which door was opened (never a token).
struct Doors {
    github: Arc<StandIn>,
    gitlab: Arc<GitlabStandIn>,
    cli_open: bool,
    opened: Mutex<Vec<String>>,
}

impl Doors {
    fn new(cli_open: bool) -> Self {
        Doors {
            github: Arc::new(StandIn::payments_api(stamp())),
            gitlab: Arc::new(GitlabStandIn::payments_api(stamp())),
            cli_open,
            opened: Mutex::new(Vec::new()),
        }
    }

    fn note(&self, text: &str) {
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text.to_string());
    }

    fn opened(&self) -> Vec<String> {
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl DoorMaker for Doors {
    fn http(&self, root: &ApiRoot, token: Option<Secret>) -> Box<dyn ApiTransport> {
        let who = if token.is_some() {
            "signed-in"
        } else {
            "anonymous"
        };
        let gitlab = root.url_for("x").contains(GITLAB_HOST);
        self.note(&format!(
            "http {} {who}",
            if gitlab { "gitlab" } else { "github" }
        ));
        if gitlab {
            Box::new(self.gitlab.clone())
        } else {
            Box::new(self.github.clone())
        }
    }

    fn cli(
        &self,
        tool: CliTool,
        _host: &str,
        _login: &str,
    ) -> Result<Box<dyn ApiTransport>, ForgeError> {
        self.note(&format!("cli {}", tool.program()));
        if !self.cli_open {
            return Err(ForgeError::DoorClosed(DoorProblem::NotSignedIn));
        }
        match tool {
            CliTool::Gh => Ok(Box::new(self.github.clone())),
            CliTool::Glab => Ok(Box::new(self.gitlab.clone())),
        }
    }
}

fn remote(host: &str) -> RemoteRef {
    RemoteRef {
        host: host.to_string(),
        segments: vec![String::from("acme"), String::from("payments-api")],
        scheme: Scheme::Https,
    }
}

fn account(forge: ForgeKind, host: &str, login: &str, method: SignIn) -> Account {
    Account::new(forge, host, login, method, NOW)
}

fn index_of(accounts: Vec<Account>) -> Index {
    let mut index = Index::default();
    for account in accounts {
        index.upsert(account).expect("added");
    }
    index
}

fn grants() -> GrantStore {
    GrantStore::new(Arc::new(MemoryKeyring::new()))
}

fn connector<'a>(index: &'a Index, grants: &'a GrantStore, doors: &'a Doors) -> Connector<'a> {
    Connector {
        index,
        grants,
        doors,
        refresher: None,
    }
}

fn reached(outcome: Outcome) -> Reach {
    match outcome {
        Outcome::Reached(reach) => reach,
        Outcome::Ambiguous(ids) => panic!("ambiguous: {ids:?}"),
    }
}

#[test]
fn a_repository_with_no_account_is_read_through_the_public_door() {
    let doors = Doors::new(false);
    let (index, grants) = (Index::default(), grants());
    let mut reach = reached(
        connector(&index, &grants, &doors)
            .reach(&remote("github.com"), NOW)
            .expect("reach"),
    );
    assert_eq!(reach.account, None);
    assert_eq!(reach.door, TransportKind::Http);
    assert_eq!(reach.forge, ForgeKind::Github);
    assert_eq!(doors.opened(), vec!["http github anonymous"]);
    let repo = reach
        .provider
        .repo(&RepoPath::new("acme", "payments-api"))
        .expect("the repository");
    assert_eq!(repo.name, "payments-api");
}

#[test]
fn gitlab_com_is_gitlab_without_an_account_and_an_unknown_host_is_not_guessed() {
    let doors = Doors::new(false);
    let (index, grants) = (Index::default(), grants());
    let connect = connector(&index, &grants, &doors);
    let reach = reached(connect.reach(&remote("gitlab.com"), NOW).expect("reach"));
    assert_eq!(reach.forge, ForgeKind::Gitlab);
    let refused = connect.reach(&remote("git.corp.example"), NOW);
    assert!(matches!(refused, Err(ForgeError::Limit(_))), "{refused:?}");
}

#[test]
fn an_account_with_a_token_opens_the_https_door_and_the_token_never_shows() {
    let doors = Doors::new(true);
    let mia = account(ForgeKind::Github, "github.com", "mia-k", SignIn::Pasted);
    let id = mia.id.clone();
    let index = index_of(vec![mia]);
    let grants = grants();
    grants.save(&id, &Grant::pasted(Secret::new(TOKEN))).expect("saved");
    let mut reach = reached(
        connector(&index, &grants, &doors)
            .reach(&remote("github.com"), NOW)
            .expect("reach"),
    );
    assert_eq!(reach.account.as_ref(), Some(&id));
    assert_eq!(reach.login.as_deref(), Some("mia-k"));
    assert_eq!(reach.why, Some(Why::OnlyAccount));
    assert_eq!(reach.door, TransportKind::Http);
    assert_eq!(doors.opened(), vec!["http github signed-in"]);
    assert!(!format!("{reach:?}").contains(TOKEN));
    assert!(reach
        .provider
        .repo(&RepoPath::new("acme", "payments-api"))
        .is_ok());
}

#[test]
fn an_account_from_the_cli_opens_the_cli_door() {
    let doors = Doors::new(true);
    let mia = account(ForgeKind::Github, "github.com", "mia-k", SignIn::GhCli);
    let (index, grants) = (index_of(vec![mia]), grants());
    let reach = reached(
        connector(&index, &grants, &doors)
            .reach(&remote("github.com"), NOW)
            .expect("reach"),
    );
    assert_eq!(reach.door, TransportKind::Cli);
    assert_eq!(doors.opened(), vec!["cli gh"]);
}

#[test]
fn the_token_is_the_first_door_and_the_cli_the_second() {
    let doors = Doors::new(true);
    let mut mia = account(ForgeKind::Github, "github.com", "mia-k", SignIn::Pasted);
    mia.methods.push(SignIn::GhCli);
    let id = mia.id.clone();
    let index = index_of(vec![mia]);
    let grants = grants();

    // The keyring has no token: the CLI door opens.
    let reach = reached(
        connector(&index, &grants, &doors)
            .reach(&remote("github.com"), NOW)
            .expect("reach"),
    );
    assert_eq!(reach.door, TransportKind::Cli);

    // With the token stored the first door wins and the CLI is not asked.
    grants.save(&id, &Grant::pasted(Secret::new(TOKEN))).expect("saved");
    let reach = reached(
        connector(&index, &grants, &doors)
            .reach(&remote("github.com"), NOW)
            .expect("reach"),
    );
    assert_eq!(reach.door, TransportKind::Http);
    assert_eq!(doors.opened(), vec!["cli gh", "http github signed-in"]);
}

#[test]
fn a_closed_cli_door_is_told_when_nothing_else_opens() {
    let doors = Doors::new(false);
    let mia = account(ForgeKind::Github, "github.com", "mia-k", SignIn::GhCli);
    let (index, grants) = (index_of(vec![mia]), grants());
    let result = connector(&index, &grants, &doors).reach(&remote("github.com"), NOW);
    assert!(
        matches!(
            result,
            Err(ForgeError::DoorClosed(DoorProblem::NotSignedIn))
        ),
        "{result:?}"
    );
}

#[test]
fn a_token_that_ran_out_is_unauthorized_and_does_not_try_the_next_door() {
    let doors = Doors::new(true);
    let mut mia = account(ForgeKind::Github, "github.com", "mia-k", SignIn::DeviceFlow);
    mia.methods.push(SignIn::GhCli);
    let id = mia.id.clone();
    let index = index_of(vec![mia]);
    let grants = grants();
    let old = Grant {
        kind: GrantKind::Oauth,
        access: Secret::new(TOKEN),
        refresh: None,
        expires_at: Some(NOW - 1),
    };
    grants.save(&id, &old).expect("saved");
    let result = connector(&index, &grants, &doors).reach(&remote("github.com"), NOW);
    assert!(
        matches!(result, Err(ForgeError::Unauthorized)),
        "{result:?}"
    );
    assert!(doors.opened().is_empty(), "no door was opened");
}

#[test]
fn two_accounts_that_fit_are_asked_about_once_and_the_pick_opens() {
    let doors = Doors::new(false);
    let work = account(ForgeKind::Github, "github.com", "mia-work", SignIn::Pasted);
    let home = account(ForgeKind::Github, "github.com", "mia-home", SignIn::Pasted);
    let (work_id, home_id) = (work.id.clone(), home.id.clone());
    let index = index_of(vec![work, home]);
    let grants = grants();
    grants
        .save(&work_id, &Grant::pasted(Secret::new("work-token")))
        .expect("saved");
    grants
        .save(&home_id, &Grant::pasted(Secret::new("home-token")))
        .expect("saved");
    let connect = connector(&index, &grants, &doors);
    match connect.reach(&remote("github.com"), NOW).expect("answer") {
        Outcome::Ambiguous(ids) => {
            assert_eq!(ids.len(), 2);
            assert!(ids.contains(&work_id) && ids.contains(&home_id));
        }
        other => panic!("{other:?}"),
    }
    assert!(
        doors.opened().is_empty(),
        "nothing is opened before the pick"
    );
    let reach = connect.reach_account(&home_id, NOW).expect("the pick");
    assert_eq!(reach.account.as_ref(), Some(&home_id));
    assert_eq!(reach.why, None);
}

#[test]
fn a_gitlab_account_on_its_own_host_reads_gitlab() {
    let doors = Doors::new(true);
    let me = account(ForgeKind::Gitlab, GITLAB_HOST, "fschutt", SignIn::GlabCli);
    let (index, grants) = (index_of(vec![me]), grants());
    let mut reach = reached(
        connector(&index, &grants, &doors)
            .reach(&remote(GITLAB_HOST), NOW)
            .expect("reach"),
    );
    assert_eq!(reach.forge, ForgeKind::Gitlab);
    assert_eq!(reach.door, TransportKind::Cli);
    assert_eq!(doors.opened(), vec!["cli glab"]);
    let repo = reach
        .provider
        .repo(&RepoPath::new("acme", "payments-api"))
        .expect("the project");
    assert_eq!(repo.name, "payments-api");
}

#[test]
fn a_signed_out_account_and_an_unknown_one_are_refused() {
    let doors = Doors::new(true);
    let mut mia = account(ForgeKind::Github, "github.com", "mia-k", SignIn::GhCli);
    mia.state = AccountState::SignedOut;
    let id = mia.id.clone();
    let (index, grants) = (index_of(vec![mia]), grants());
    let connect = connector(&index, &grants, &doors);
    assert!(matches!(
        connect.reach_account(&id, NOW),
        Err(ForgeError::Unauthorized)
    ));
    let nobody = AccountId::of("github.com", "nobody");
    assert!(matches!(
        connect.reach_account(&nobody, NOW),
        Err(ForgeError::Limit(_))
    ));
    // The mapping does not choose a signed-out account, so a reach falls to the public door.
    let reach = reached(connect.reach(&remote("github.com"), NOW).expect("reach"));
    assert_eq!(reach.account, None);
}

#[test]
fn a_repository_that_worked_is_remembered_with_its_account() {
    let doors = Doors::new(true);
    let mia = account(ForgeKind::Github, "github.com", "mia-k", SignIn::GhCli);
    let id = mia.id.clone();
    let index = index_of(vec![mia.clone()]);
    let grants = grants();
    let reach = reached(
        connector(&index, &grants, &doors)
            .reach(&remote("github.com"), NOW)
            .expect("reach"),
    );

    let dir: PathBuf = std::env::temp_dir().join(format!("azforge-connect-{}", std::process::id()));
    let file = IndexFile::at(dir.join("accounts.json"));
    file.edit(|i| i.upsert(mia.clone())).expect("written");
    reach
        .remember(&file, &remote("github.com"), NOW)
        .expect("remembered");
    let read = file.read().expect("read");
    assert_eq!(
        read.probe_of("github.com", "acme/payments-api")
            .map(|a| a.id.clone()),
        Some(id)
    );

    // The anonymous door has no account and records nothing.
    let public = reached(
        connector(&Index::default(), &grants, &doors)
            .reach(&remote("github.com"), NOW)
            .expect("reach"),
    );
    public
        .remember(&file, &remote("github.com"), NOW)
        .expect("nothing to do");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_door_to_the_files_gets_the_token_for_the_accounts_own_host_and_no_other() {
    use crate::migrate_run::Source;
    let doors = Doors::new(false);
    let mine = account(ForgeKind::Forgejo, "git.example", "mia", SignIn::Pasted);
    let (id, index, grants) = (mine.id.clone(), index_of(vec![mine]), grants());
    grants.save(&id, &Grant::pasted(Secret::new(TOKEN))).expect("save");
    let mut source = AccountSource {
        connector: connector(&index, &grants, &doors),
        account: Some(id),
        forge: ForgeKind::Forgejo,
        host: String::from("git.example"),
        now_ms: &|| NOW,
    };
    for (host, signed) in [
        ("git.example", true),
        ("GIT.example", true),
        ("git.example", false),
        ("git.example.evil", true),
        ("evil.example", true),
        ("git.example:8443", true),
    ] {
        assert!(source.file_door(host, signed).is_ok(), "{host}");
    }
    let signed_in: Vec<bool> = doors.opened().iter().map(|d| d.ends_with("signed-in")).collect();
    assert_eq!(signed_in, [true, true, false, false, false, false]);
    assert!(source.file_door("evil.example/x", true).is_err());
    source.account = None;
    assert!(source.file_door("git.example", true).is_ok());
    assert!(doors.opened().last().is_some_and(|d| d.ends_with("anonymous")));
}
