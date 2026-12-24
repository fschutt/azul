use azul::{dom::Dom, prelude::RefAny, str::String as AzString};
use azul_storage::testing::TempDir;
use azworkspace_core::{
    account::{self, Account, SignedInFile},
    admin_model::{self, Role, Workspace},
    key_store::MemoryKeyStore,
    limits::Limits,
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce, Effect},
    ws_groups::{GroupSheet, PeopleAct},
    ws_login::{Answer, Came, Doing, Folder, LoginAct, SignedIn, Step},
    ws_people::Whose,
};

/// The mail address of whoever acts.
fn acts(ws: &Ws) -> String {
    ws.workspace.person(&ws.actor()).and_then(|person| person.address()).unwrap_or_default()
}

/// A workspace with an owner and a member, each with the account that is given.
fn team(owner: Option<&str>, member: Option<&str>) -> Workspace {
    let limits = Limits::default();
    let mut workspace = Workspace::default();
    workspace.add_domain("example.org", &limits).unwrap();
    for (name, role, account) in [("anna", Role::Owner, owner), ("ben", Role::Member, member)] {
        workspace.add_person_with_mail(name, name, "example.org", role, &limits).unwrap();
        workspace.people.last_mut().unwrap().account = account.map(str::to_string);
    }
    workspace
}

/// The start of the program on the folder of a computer: the file of the workspace is read, and the sign-in of an earlier start is remembered, as
/// in `ws::Ws::open`. No key store is asked, no network is there.
fn start(dir: &TempDir) -> Ws {
    Ws::open(dir.path().to_path_buf(), Services::real())
}

/// An account that was made now, and its sign-in.
fn made_now() -> (Account, SignedInFile) {
    account::create_with_session_now(&MemoryKeyStore::default(), azul_appkit::update::unix_now(), account::SESSION_MAX_SECONDS).unwrap()
}

/// The answer of the work that made the account.
fn came_in(account: Account, expires_at: u64, accounts: azworkspace_core::accounts_here::AccountsHere) -> Came {
    Came::SignedIn(Box::new(SignedIn { account, expires_at, accounts, proof: None }))
}

/// An account of the computer with the folder `dir`, signed in there; the id of its key.
fn account_on(dir: &TempDir) -> String {
    let (made, session) = made_now();
    account::save_file(dir.path(), &made.file, &Limits::default()).unwrap();
    account::save_session(dir.path(), &session, &Limits::default()).unwrap();
    made.key_id
}

fn save(dir: &TempDir, workspace: &Workspace) {
    admin_model::save(dir.path(), workspace, &Limits::default()).unwrap();
}

fn key_of(words: Option<Words>) -> Option<String> {
    words.map(|words| words.key)
}

/// The actions that somebody without the right tries, and the words of each refusal.
fn tries() -> Vec<(Act, &'static str)> {
    vec![
        (Act::AddPerson, GROUPS),
        (Act::MakeMailbox("ben@example.org".to_string()), GROUPS),
        (Act::Password(crate::ws_password::PasswordAct::Ask("anna@example.org".to_string())), GROUPS),
        (Act::Access(AccessAct::Remove("anna@example.org".to_string())), GROUPS),
        (Act::AddDomain, ANY),
        (Act::AddServerSheet, ANY),
        (Act::RemoveServer("server-1".to_string()), ANY),
        (Act::Sure(Box::new(Act::RemoveServer("server-1".to_string()))), ANY),
        (Act::Vm(VmAct::AskEnd(1)), "azworkspace-vmp-end-not-allowed"),
        (Act::Pages(PagesAct::RemovePage("page-1".to_string())), PAGES),
        (Act::Deploy(DeployAct::Deploy), PAGES),
        (Act::Databases(DatabasesAct::RotateSecret), DATABASES),
        (Act::Runners(RunnersAct::SaveSecret), RUNNERS),
        (Act::Secrets(SecretsAct::Save), KEPT),
        (Act::Networks(NetworksAct::Create(azworkspace_core::networks::NetworkKind::Pages)), NETWORKS),
        (Act::Vm(VmAct::Open("hetzner")), "azworkspace-vmp-not-allowed"),
        (Act::Vm(VmAct::Own), "azworkspace-vmp-not-allowed"),
        (Act::Vm(VmAct::Add), "azworkspace-vmp-not-allowed"),
        (Act::Mesh(MeshAct::Notify(true)), RUNNERS),
        (Act::Deploy(DeployAct::Memory), PAGES),
        (Act::Next, ANY),
    ]
}

#[test]
fn the_program_of_a_member_refuses_what_a_member_may_not() {
    let dir = TempDir::new("rights-member");
    let ben = account_on(&dir);
    save(&dir, &team(Some("anna-key"), Some(&ben)));
    let mut ws = start(&dir);
    assert_eq!((acts(&ws), ws.actor_role()), ("ben@example.org".to_string(), Some(Role::Member)));
    assert!(!ws.is_stranger());
    let before = ws.workspace.clone();
    for (act, words) in tries() {
        assert_eq!(key_of(refused(&ws, &act)).as_deref(), Some(words), "{act:?}");
        let effects = reduce(&mut ws, act.clone());
        assert!(effects.is_empty(), "{act:?} does nothing");
        assert_eq!(key_of(ws.notice.take()).as_deref(), Some(words), "{act:?}");
    }
    assert_eq!(ws.workspace, before);
    // he may look, and what his group allows is asked further on
    for act in [Act::Open(crate::ws_nav::Section::People), Act::CheckNow, Act::People(PeopleAct::Refresh)] {
        assert_eq!(refused(&ws, &act), None, "{act:?}");
    }
    reduce(&mut ws, Act::People(PeopleAct::DeleteGroup("group-1".to_string())));
    assert_eq!(ws.workspace, before);
}

#[test]
fn an_account_that_the_workspace_does_not_know_sees_its_code_and_nothing_else() {
    let dir = TempDir::new("rights-stranger");
    let carla = account_on(&dir);
    save(&dir, &team(Some("anna-key"), Some("ben-key")));
    let mut ws = start(&dir);
    assert!(ws.is_stranger() && ws.actor_role().is_none());
    assert!(crate::ws_actions::nobody_acts(&ws), "no timer works for a stranger");
    assert_eq!(ws.stranger_words().args, [("code".to_string(), account::short_id(&carla))]);
    for act in [Act::Open(crate::ws_nav::Section::People), Act::CheckNow, Act::AddPerson, Act::People(PeopleAct::Sheet(GroupSheet::Person { person: "anna@example.org".to_string() }))] {
        assert!(reduce(&mut ws, act.clone()).is_empty(), "{act:?}");
        assert_eq!(key_of(ws.notice.take()).as_deref(), Some("azworkspace-who-unknown"), "{act:?}");
    }
    assert_eq!(refused(&ws, &Act::CopyText(carla)), None);
}

/// Somebody without a role here tries a recovery code and gives up: the page asks for a login, and so does the next start.
#[test]
fn a_stranger_who_gives_up_the_recovery_code_is_signed_out() {
    let dir = TempDir::new("rights-stranger-code");
    account_on(&dir);
    save(&dir, &team(Some("anna-key"), Some("ben-key")));
    let mut ws = start(&dir);
    assert!(ws.is_stranger());
    reduce(&mut ws, Act::Login(LoginAct::Recover));
    reduce(&mut ws, Act::Login(LoginAct::Cancel));
    assert!(ws.login.shown() && start(&dir).login.shown());
}

/// A copy of the owner's folder without his key: an account that is made there stays a stranger, also after a restart.
#[test]
fn a_new_account_in_a_copy_of_the_folder_stays_a_stranger() {
    let copy = TempDir::new("rights-copy");
    save(&copy, &team(Some("anna-key"), None));
    let mut ws = start(&copy);
    assert!(ws.login.shown() && ws.actor().is_empty() && ws.actor_role().is_none(), "nobody is signed in");
    reduce(&mut ws, Act::Login(LoginAct::Create));
    let (made, session) = made_now();
    account::save_file(copy.path(), &made.file, &Limits::default()).unwrap();
    account::save_session(copy.path(), &session, &Limits::default()).unwrap();
    let (dir, stop, accounts) = (ws.dir.clone(), ws.login.wait.stop.clone(), ws.login.accounts.clone());
    crate::ws_host_login::apply(&mut ws, Answer { doing: Doing::Create, came: came_in(made, session.expires_at, accounts), said: None, folder: Folder::Same, dir, stop });
    assert!(ws.is_stranger());
    let ws = start(&copy);
    assert!(ws.is_stranger(), "after a restart too");
    assert_eq!(ws.workspace.people[0].account.as_deref(), Some("anna-key"));
}

/// The file was saved by a newer version, or cannot be read: whoever is signed in looks, and a change is refused with what is wrong with the file.
#[test]
fn a_file_that_cannot_be_read_is_said_and_nothing_is_changed() {
    let dir = TempDir::new("rights-unread");
    account_on(&dir);
    save(&dir, &team(None, None));
    let path = admin_model::path_in(dir.path());
    let mut file: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    file["format"] = serde_json::json!(60_000);
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    let mut ws = start(&dir);
    assert!(!ws.is_stranger() && ws.actor_role().is_none() && ws.unreadable.is_some());
    assert_eq!(refused(&ws, &Act::Open(crate::ws_nav::Section::Servers)), None);
    assert!(reduce(&mut ws, Act::AddServerSheet).is_empty());
    assert_eq!(ws.notice, ws.unreadable);
}

/// The Overview opens the page of a line for everybody; a line that repairs a server needs the right.
#[test]
fn a_member_opens_the_lines_of_the_overview_and_repairs_nothing() {
    let dir = TempDir::new("rights-lines");
    let ben = account_on(&dir);
    save(&dir, &team(Some("anna-key"), Some(&ben)));
    let ws = start(&dir);
    assert_eq!(refused(&ws, &Act::Fix("people".to_string())), None);
    let mut sample = Ws::with(dir.path().to_path_buf(), admin_model::sample(), Limits::default(), Services::sample(), None);
    let repairs: Vec<String> = sample.lines().into_iter().map(|line| line.id).filter(|id| crate::ws_actions::repairs(&sample, id)).collect();
    sample.groups_ui.actor = sample.workspace.people.iter().find(|person| person.role == Role::Member).map(|person| person.id.clone());
    assert!(sample.groups_ui.actor.is_some());
    for line in sample.lines() {
        assert_eq!(refused(&sample, &Act::Fix(line.id.clone())).is_some(), repairs.contains(&line.id), "{}", line.id);
    }
}

/// The example workspace as the program of 0.2.0 saved it (9 December), and as the one of 19 December did.
static EARLIER: [(&str, &str); 2] = [("0.2.0", include_str!("fixtures/workspace-0.2.0.json")), ("19 December", include_str!("fixtures/workspace-2026-12-19.json"))];

/// The program as it starts for users on `dir`.
fn program(dir: &TempDir) -> crate::Manager {
    let mut manager = crate::Manager::for_test(dir.path().join("config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    manager.ws = start(dir);
    crate::begin(&mut manager, Some("workspace"), false);
    manager
}

/// Signs in with a new account, as after a press of "Create Account"; the id of its key.
fn sign_in(ws: &mut Ws) -> String {
    reduce(ws, Act::Login(LoginAct::Create));
    let (made, session) = made_now();
    let id = made.key_id.clone();
    account::save_file(&ws.dir, &made.file, &Limits::default()).unwrap();
    account::save_session(&ws.dir, &session, &Limits::default()).unwrap();
    let (dir, stop, accounts) = (ws.dir.clone(), ws.login.wait.stop.clone(), ws.login.accounts.clone());
    crate::ws_host_login::apply(ws, Answer { doing: Doing::Create, came: came_in(made, session.expires_at, accounts), said: None, folder: Folder::Same, dir, stop });
    id
}

/// A file from before a workspace named an account: whoever signs in is asked once, is the owner then, and it is in the log.
#[test]
fn the_owner_of_an_earlier_version_is_asked_once_and_is_the_owner() {
    let _english = crate::l10n::in_english();
    for (version, file) in EARLIER {
        let dir = TempDir::new("rights-earlier");
        std::fs::write(admin_model::path_in(dir.path()), file).unwrap();
        let mut manager = program(&dir);
        assert!(manager.ws.unreadable.is_none(), "{version}: {:?}", manager.ws.unreadable);
        assert_eq!(crate::shows(&manager), crate::Shows::Login);
        let anna = sign_in(&mut manager.ws);
        assert!(manager.ws.is_unowned() && manager.ws.actor_role().is_none(), "{version}: nobody is the owner by himself");
        assert!(reduce(&mut manager.ws, Act::AddServerSheet).is_empty() && manager.ws.sheet == crate::ws::Sheet::None);
        assert_eq!(crate::shows(&manager), crate::Shows::Login);
        let owner = manager.ws.workspace.owners()[0].clone();
        {
            let mut app = RefAny::new(manager);
            let shared = app.clone();
            let window = app.downcast_ref::<crate::Manager>().unwrap();
            let screen = crate::ws_login_ui::screen(&window.ws, &shared);
            assert!(find(&screen, "workspace-own-ask").is_some() && !is_off(&screen, "workspace-own-yes-0"), "{version}");
        }
        // the answer, on the program that starts again: the sign-in is remembered, and the key is asked for first
        let mut manager = program(&dir);
        assert!(manager.ws.is_unowned());
        let effects = reduce(&mut manager.ws, Act::Own(Some(owner.clone())));
        assert!(matches!(effects.as_slice(), [Effect::Job(_)]) && manager.ws.is_unowned(), "{version}");
        manager.ws.proving = None;
        manager.ws.login.step = Step::SignedIn(Account { key_id: anna.clone(), suite: 3, file: manager.ws.login.file.clone().unwrap(), made: false });
        let effects = reduce(&mut manager.ws, Act::Own(Some(owner.clone())));
        assert_eq!(effects, [Effect::Save]);
        assert_eq!((manager.ws.actor(), manager.ws.actor_role()), (owner.clone(), Some(Role::Owner)), "{version}");
        assert_eq!(crate::shows(&manager), crate::Shows::Frame);
        let written = manager.ws.workspace.access.log.last().unwrap();
        assert_eq!((written.act, written.by.as_str()), (azworkspace_core::access::audit::Act::BecameOwner, owner.as_str()));
        // once: nobody else is asked
        save(&dir, &manager.ws.workspace);
        std::fs::remove_file(account::path_in(dir.path())).unwrap();
        let mut other = program(&dir);
        sign_in(&mut other.ws);
        assert!(other.ws.is_stranger() && !other.ws.is_unowned());
        reduce(&mut other.ws, Act::Own(Some(owner)));
        assert!(other.ws.is_stranger(), "{version}");
        assert_eq!(program(&dir).ws.workspace.people.iter().filter(|person| person.account.is_some()).count(), 1);
    }
}

/// Two owners: he says which one he is. None at all: the workspace is his.
#[test]
fn an_owner_says_which_one_he_is() {
    let dir = TempDir::new("rights-old");
    let anna = account_on(&dir);
    let mut two = team(None, None);
    two.set_role("ben@example.org", Role::Owner).unwrap();
    save(&dir, &two);
    let mut ws = start(&dir);
    assert_eq!(ws.workspace.owners(), ["anna@example.org", "ben@example.org"].map(|address| ws.workspace.key_of(address)));
    let (made, _) = made_now();
    ws.login.step = Step::SignedIn(Account { key_id: anna.clone(), ..made });
    assert!(reduce(&mut ws, Act::Own(None)).is_empty() && ws.is_unowned());
    reduce(&mut ws, Act::Own(Some("ben@example.org".to_string())));
    assert_eq!((acts(&ws), ws.actor_role()), ("ben@example.org".to_string(), Some(Role::Owner)));
}

/// Whoever has just made a workspace is its owner, also before there is anybody in it, and whoever they add is a member: also the first one. Their own
/// entry is the one that they say is theirs.
#[test]
fn whoever_makes_a_workspace_is_its_owner() {
    let dir = TempDir::new("rights-new");
    let mut ws = start(&dir);
    reduce(&mut ws, Act::Login(LoginAct::Create));
    let (made, session) = made_now();
    let anna = made.key_id.clone();
    let (dir, stop, accounts) = (ws.dir.clone(), ws.login.wait.stop.clone(), ws.login.accounts.clone());
    crate::ws_host_login::apply(&mut ws, Answer { doing: Doing::Create, came: came_in(made, session.expires_at, accounts), said: None, folder: Folder::Same, dir, stop });
    assert_eq!((ws.actor_role(), ws.workspace.maker.as_deref()), (Some(Role::Owner), Some(anna.as_str())));
    ws.workspace.add_domain("example.org", &Limits::default()).unwrap();
    let entries = |ws: &Ws| ws.workspace.people.iter().map(|person| (person.mail.as_ref().expect("mail").local_part.clone(), person.role, person.account.clone())).collect::<Vec<_>>();
    let add = |ws: &mut Ws, name: &str| {
        ws.drafts.person_local = name.to_string();
        let effects = reduce(ws, Act::AddPerson);
        assert!(effects.iter().any(|effect| matches!(effect, Effect::Save)), "{name}");
    };
    add(&mut ws, "lena");
    assert_eq!((ws.workspace.maker.as_deref(), ws.actor_role()), (Some(anna.as_str()), Some(Role::Owner)), "she stays who she is");
    assert_eq!(entries(&ws), [("lena".to_string(), Role::Member, None)]);
    reduce(&mut ws, Act::PickWhose(Whose::Mine));
    reduce(&mut ws, Act::Open(crate::ws_nav::Section::Mail));
    add(&mut ws, "ben");
    assert_eq!(ws.workspace.people[1].role, Role::Member, "what was picked goes with the page");
    reduce(&mut ws, Act::AddMyself);
    add(&mut ws, "anna");
    assert_eq!(ws.workspace.maker, None);
    assert_eq!(entries(&ws)[2], ("anna".to_string(), Role::Owner, Some(anna.clone())));
    assert_eq!(acts(&ws), "anna@example.org");
    // she has her entry: from now on everybody is somebody else, whatever was picked
    reduce(&mut ws, Act::PickWhose(Whose::Mine));
    add(&mut ws, "carla");
    assert_eq!(entries(&ws)[3], ("carla".to_string(), Role::Member, None));
}

/// Lena works for the one who made the workspace, and was added first. She opens it with her own account: she changes no server and no person.
#[test]
fn the_first_person_who_is_added_changes_no_servers_and_no_people() {
    let dir = TempDir::new("rights-lena");
    let lena = account_on(&dir);
    let limits = Limits::default();
    let mut workspace = Workspace { maker: Some("maria-key".to_string()), ..Workspace::default() };
    workspace.add_domain("example.org", &limits).unwrap();
    save(&dir, &workspace);
    let mut maria = start(&dir);
    maria.login.step = Step::SignedIn(Account { key_id: "maria-key".to_string(), ..made_now().0 });
    maria.drafts.person_local = "lena".to_string();
    reduce(&mut maria, Act::AddPerson);
    let mut workspace = maria.workspace.clone();
    assert_eq!((maria.actor_role(), workspace.people[0].role, workspace.people[0].account.clone()), (Some(Role::Owner), Role::Member, None));
    workspace.people[0].account = Some(lena);
    save(&dir, &workspace);
    let mut ws = start(&dir);
    assert_eq!((ws.actor().as_str(), ws.actor_role()), ("lena@example.org", Some(Role::Member)));
    let before = ws.workspace.clone();
    let herself = || "lena@example.org".to_string();
    for (act, why) in [(Act::AddServerSheet, ANY), (Act::SubmitServer, ANY), (Act::RemoveDomain("example.org".to_string()), ANY), (Act::AddPerson, GROUPS)] {
        assert_eq!(key_of(refused(&ws, &act)).as_deref(), Some(why), "{act:?}");
    }
    let changes = [
        PeopleAct::AskRole { person: herself(), role: Role::Owner },
        PeopleAct::ConfirmRole,
        PeopleAct::IsMe(herself()),
        PeopleAct::NotMe,
        PeopleAct::Offboard(herself()),
    ];
    for act in changes {
        ws.login.step = Step::SignedIn(Account { key_id: ws.login.signed_in_id().unwrap().to_string(), ..made_now().0 });
        reduce(&mut ws, Act::People(act.clone()));
        assert_eq!((&ws.workspace.people, &ws.workspace.maker, ws.groups_ui.role_ask.clone()), (&before.people, &before.maker, None), "{act:?}");
        assert!(ws.notice.is_some() || act == PeopleAct::ConfirmRole, "{act:?}: it says why");
    }
}

/// A workspace whose first person got the account of the one who made it: she says that it is not her, and is the owner without an entry.
#[test]
fn an_owner_takes_her_account_back_from_the_wrong_entry() {
    let dir = TempDir::new("rights-not-me");
    let maria = account_on(&dir);
    save(&dir, &team(Some(&maria), None));
    let mut ws = start(&dir);
    ws.login.step = Step::SignedIn(Account { key_id: maria.clone(), ..made_now().0 });
    assert_eq!(acts(&ws), "anna@example.org");
    assert!(reduce(&mut ws, Act::Ask(Box::new(Act::People(PeopleAct::NotMe)))).is_empty(), "a question first");
    assert_eq!(ws.workspace.maker, None);
    assert_eq!(reduce(&mut ws, Act::Sure(Box::new(Act::People(PeopleAct::NotMe)))), [Effect::Save]);
    assert_eq!((ws.workspace.maker.as_deref(), ws.actor_role(), ws.workspace.people[0].role), (Some(maria.as_str()), Some(Role::Owner), Role::Member));
    assert_eq!(refused(&ws, &Act::AddServerSheet), None);
    // and the entry that is hers
    let ben = ws.workspace.key_of("ben@example.org");
    assert_eq!(reduce(&mut ws, Act::People(PeopleAct::IsMe(ben))), [Effect::Save]);
    assert_eq!((acts(&ws).as_str(), ws.actor_role(), ws.workspace.people[0].role), ("ben@example.org", Some(Role::Owner), Role::Member));
}

/// A workspace that `maker` made, with Lena in it, who has the account `lena` or none.
fn made_by(maker: &str, lena: Option<&str>) -> Workspace {
    let limits = Limits::default();
    let mut workspace = Workspace { maker: Some(maker.to_string()), ..Workspace::default() };
    workspace.add_domain("example.org", &limits).unwrap();
    workspace.add_person_with_mail("Lena", "lena", "example.org", Role::Member, &limits).unwrap();
    workspace.people[0].account = lena.map(str::to_string);
    workspace
}

fn is_me() -> Act {
    Act::People(PeopleAct::IsMe("lena@example.org".to_string()))
}

fn has_is_me(ws: Ws) -> bool {
    let mut manager = crate::Manager::for_test(ws.dir.join("config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    manager.ws = ws;
    let mut app = RefAny::new(manager);
    let shared = app.clone();
    let window = app.downcast_ref::<crate::Manager>().unwrap();
    let card = crate::ws_people::person_card(&window.ws, &shared, "lena@example.org");
    assert!(find(&card, "workspace-person-remove").is_some());
    find(&card, "workspace-person-is-me").is_some()
}

/// "This is me" gives the workspace away: only the account that made it may press it, and only after its key was proven at this sign-in.
#[test]
fn this_is_me_is_for_the_account_that_made_the_workspace() {
    let _english = crate::l10n::in_english();
    let dir = TempDir::new("rights-is-me");
    let maria = account_on(&dir);
    save(&dir, &made_by(&maria, None));
    // the files of a sign-in, as in a copy of the folder: the key is asked for before the question and before the answer
    for act in [Act::Ask(Box::new(is_me())), is_me()] {
        let mut ws = start(&dir);
        assert!(ws.login.step == Step::Remembered);
        assert!(matches!(reduce(&mut ws, act).as_slice(), [Effect::Job(_)]) && ws.sheet == crate::ws::Sheet::None);
        assert_eq!((ws.workspace.maker.as_deref(), ws.workspace.people[0].role, ws.workspace.people[0].account.as_deref()), (Some(maria.as_str()), Role::Member, None));
    }
    let proven = |dir: &TempDir| {
        let mut ws = start(dir);
        ws.login.step = Step::SignedIn(Account { key_id: ws.login.signed_in_id().unwrap().to_string(), ..made_now().0 });
        ws
    };
    assert!(has_is_me(proven(&dir)));
    let mut ws = proven(&dir);
    assert_eq!(reduce(&mut ws, is_me()), [Effect::Save]);
    assert_eq!((acts(&ws).as_str(), ws.actor_role(), ws.workspace.maker.as_deref()), ("lena@example.org", Some(Role::Owner), None));
}

/// Nobody else: not the member with an account of her own, not in a workspace that does not say who made it, and not in a shared one.
#[test]
fn this_is_me_is_for_nobody_else() {
    let _english = crate::l10n::in_english();
    let dir = TempDir::new("rights-is-not-me");
    let here = account_on(&dir);
    // she shared it, so the list has her as the owner: only the rule about shared workspaces refuses her
    let shared = |ws: &mut Ws| {
        let file = azworkspace_core::team_file::TeamFile::new(azworkspace_core::team_file::Place::Folder("/shared".to_string()), "m1", ws.login.signed_in_id().unwrap());
        ws.team.file = Some(azworkspace_core::team_file::TeamFile { state: azworkspace_core::team::Team::new("m1"), ..file });
        assert_eq!(ws.actor_role(), Some(Role::Owner));
    };
    let nobody_made = |workspace: Workspace| Workspace { maker: None, ..workspace };
    let cases = [
        ("a member with her own account", made_by("maria-key", Some(&here)), false),
        ("no word of who made it", nobody_made(made_by("maria-key", Some(&here))), false),
        ("shared, and she made it", made_by(&here, None), true),
        ("shared, with an account", made_by("maria-key", Some(&here)), true),
    ];
    for (name, workspace, is_shared) in cases {
        save(&dir, &workspace);
        let open = || {
            let mut ws = start(&dir);
            ws.login.step = Step::SignedIn(Account { key_id: here.clone(), ..made_now().0 });
            if is_shared {
                shared(&mut ws);
            }
            ws
        };
        assert!(!has_is_me(open()), "{name}");
        let mut ws = open();
        assert!(reduce(&mut ws, is_me()).is_empty(), "{name}");
        assert!(ws.notice.is_some(), "{name}: it says why");
        assert_eq!((&ws.workspace.maker, &ws.workspace.people), (&workspace.maker, &workspace.people), "{name}");
        // nor by the form of a new person
        ws.drafts.whose = Some(Whose::Mine);
        assert_eq!(crate::ws_people::whose(&ws, Whose::Mine), Whose::SomebodyElse, "{name}");
    }
    // a file that names no account at all: the window asks whose the workspace is, and shows no page of it
    save(&dir, &nobody_made(made_by("maria-key", None)));
    let ws = start(&dir);
    assert!(ws.is_unowned() && refused(&ws, &is_me()).is_some());
}

/// The entry that had the account of the owner has a key on a server. After "This is not me" it has not: the sheet names it first, and the work that
/// takes it away is written down. The owner still changes the servers.
#[test]
fn an_entry_that_is_not_the_owner_loses_what_an_owner_has() {
    let dir = TempDir::new("rights-not-me-keys");
    let maria = account_on(&dir);
    let mut workspace = team(Some(&maria), None);
    let new = admin_model::NewServer { name: "web".to_string(), host: "192.0.2.1".to_string(), port: 22, user: "root".to_string(), roles: vec![admin_model::ServerRole::Pages] };
    let server = workspace.add_server(new, &Limits::default()).unwrap().id;
    let place = azworkspace_core::access::Place::Shell { server };
    let key = azworkspace_core::access::Ref::new(azworkspace_core::access::RefKind::SshKey, "SHA256:laptop", "laptop");
    let anna = workspace.people[0].id.clone();
    workspace.access.assign(&place, key, &anna, "laptop", &anna, 1).unwrap();
    save(&dir, &workspace);
    let mut ws = start(&dir);
    ws.login.step = Step::SignedIn(Account { key_id: maria.clone(), ..made_now().0 });
    assert!(reduce(&mut ws, Act::People(PeopleAct::NotMe)).is_empty());
    assert_eq!(ws.sheet, crate::ws::Sheet::Groups(GroupSheet::Change), "what goes is said first");
    assert_eq!((ws.workspace.people[0].role, ws.workspace.access.jobs.len()), (Role::Owner, 0), "nothing happened yet");
    let effects = reduce(&mut ws, Act::Access(AccessAct::GoOn));
    assert!(effects.contains(&Effect::Save));
    assert_eq!((ws.workspace.people[0].role, ws.workspace.people[0].account.as_deref()), (Role::Member, None));
    let job = &ws.workspace.access.jobs[0];
    assert!(job.person == anna && job.steps.iter().any(|step| step.work.place() == Some(&place)), "{job:?}");
    assert_eq!((ws.workspace.maker.as_deref(), ws.actor_role()), (Some(maria.as_str()), Some(Role::Owner)));
    assert_eq!((refused(&ws, &Act::AddServerSheet), ws.groups_ui.person.as_deref()), (None, Some(anna.as_str())));
}

/// While the workspace is being shared the list that comes back names the entries of before: nobody says "This is me" or "This is not me" in between.
#[test]
fn nobody_changes_who_is_the_owner_while_the_workspace_is_shared() {
    let dir = TempDir::new("rights-busy");
    let maria = account_on(&dir);
    for (workspace, act) in [(team(Some(&maria), None), Act::People(PeopleAct::NotMe)), (made_by(&maria, None), is_me())] {
        save(&dir, &workspace);
        let mut ws = start(&dir);
        ws.login.step = Step::SignedIn(Account { key_id: maria.clone(), ..made_now().0 });
        ws.team.busy = true;
        assert!(!reduce(&mut ws, act.clone()).contains(&Effect::Save), "{act:?}");
        assert!(ws.notice.is_some(), "{act:?}: it says why");
        assert_eq!((&ws.workspace.maker, &ws.workspace.people), (&workspace.maker, &workspace.people), "{act:?}");
    }
}

/// The only person who was added has a mailbox and goes: the one who made the workspace takes over, and adds their own address for that.
#[test]
fn the_only_person_who_was_added_can_go() {
    let _english = crate::l10n::in_english();
    let dir = TempDir::new("rights-only-one");
    let maria = account_on(&dir);
    let mut workspace = made_by(&maria, None);
    let lena = workspace.people[0].id.clone();
    workspace.people[0].mail.as_mut().unwrap().mailbox = admin_model::Mailbox::Yes;
    save(&dir, &workspace);
    let mut ws = start(&dir);
    ws.login.step = Step::SignedIn(Account { key_id: maria, ..made_now().0 });
    let sheet = |ws: &Ws| azul_appkit::pieces::column("", crate::ws_access_ui::offboard(ws, &RefAny::new(()), &lena));
    let dom = sheet(&ws);
    assert!(find(&dom, "workspace-access-your-address").is_some() && find(&dom, "workspace-access-successors").is_none());
    ws.workspace.add_maker_with_mail("Maria", "maria", "example.org", &Limits::default()).unwrap();
    let dom = sheet(&ws);
    assert!(find(&dom, "workspace-access-your-address").is_none() && find(&dom, "workspace-access-successor-0").is_some());
}

/// The node with the id `id` in `dom`.
fn find<'a>(dom: &'a Dom, id: &str) -> Option<&'a Dom> {
    if dom.root.has_id(AzString::from(id)) {
        return Some(dom);
    }
    dom.children.as_slice().iter().find_map(|child| find(child, id))
}

/// Whether the button with this id is there and cannot be pressed (`BUTTON_DISABLED_CLASS` of the engine).
fn is_off(dom: &Dom, id: &str) -> bool {
    find(dom, id).unwrap_or_else(|| panic!("no button {id}")).root.has_class(AzString::from("__azul-native-button-disabled"))
}

/// The whole program on the folder of a member: its pages have the buttons, and they are off. On the folder of the owner they are on.
#[test]
fn the_pages_of_a_member_have_their_buttons_off() {
    let _english = crate::l10n::in_english();
    for member in [true, false] {
        let dir = TempDir::new("rights-pages");
        let account = account_on(&dir);
        save(&dir, &if member { team(Some("anna-key"), Some(&account)) } else { team(Some(&account), Some("ben-key")) });
        let mut manager = crate::Manager::for_test(dir.path().join("config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
        manager.ws = start(&dir);
        crate::begin(&mut manager, Some("workspace"), false);
        assert_eq!(crate::shows(&manager), crate::Shows::Frame);
        let mut app = RefAny::new(manager);
        let shared = app.clone();
        let window = app.downcast_ref::<crate::Manager>().unwrap();
        let pages = [
            (crate::ws_mail::page(&window, &shared, &[]), "workspace-person-add"),
            (crate::ws_servers::page(&window, &shared, &[]), "workspace-server-add"),
            (crate::ws_domains::page(&window, &shared, &[]), "workspace-domain-add"),
        ];
        for (page, id) in &pages {
            assert_eq!(is_off(page, id), member, "{id}");
        }
        assert!(find(&pages[0].0, "workspace-person-and-then").is_some());
    }
}

/// Somebody whom the workspace does not know: the window is the page with his code, whatever section was open.
#[test]
fn the_window_of_a_stranger_is_the_page_with_his_code() {
    let _english = crate::l10n::in_english();
    let dir = TempDir::new("rights-window");
    account_on(&dir);
    save(&dir, &team(Some("anna-key"), Some("ben-key")));
    let mut manager = crate::Manager::for_test(dir.path().join("config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    manager.ws = start(&dir);
    crate::begin(&mut manager, Some("workspace"), false);
    assert_eq!(crate::shows(&manager), crate::Shows::Login);
    let mut app = RefAny::new(manager);
    let shared = app.clone();
    let window = app.downcast_ref::<crate::Manager>().unwrap();
    let screen = crate::ws_login_ui::screen(&window.ws, &shared);
    assert!(find(&screen, "workspace-login-unknown").is_some() && find(&screen, "workspace-login-log-in").is_none());
    assert!(!is_off(&screen, "workspace-login-copy-code") && !is_off(&screen, "workspace-login-sign-out"));
    assert!(find(&screen, "workspace-login-code").is_none(), "no recovery file here: the code is not offered");
}

/// AzDrive starts AzWorkspace with a folder, and a start asks the keyring nothing: the key is asked for with the press that changes something.
#[test]
fn a_form_is_opened_and_filled_in_without_the_key_of_the_person() {
    let dir = TempDir::new("rights-forms");
    let anna = account_on(&dir);
    save(&dir, &team(Some(&anna), None));
    let ws = start(&dir);
    assert!(ws.login.step == Step::Remembered && ws.has_sign_in());
    let folder = || "/home/anna/blog".to_string();
    let from = crate::ws_newsite::FromFolder { folder: folder(), address: None, setup: Default::default() };
    for act in [
        Act::Deploy(DeployAct::Folder(folder())),
        Act::Deploy(DeployAct::NewPage(folder())),
        Act::Deploy(DeployAct::Form { page: "page-1".to_string(), folder: folder() }),
        Act::NewSite(NewAct::Open),
        Act::NewSite(NewAct::OpenFor(Box::new(from))),
        Act::NewSite(NewAct::Language("en_US".to_string())),
    ] {
        assert!(!asks_key(&ws, &act), "{act:?}");
    }
    for act in [Act::Deploy(DeployAct::Deploy), Act::Deploy(DeployAct::Enter), Act::Deploy(DeployAct::RollBack), Act::Deploy(DeployAct::Remove("page-1".to_string())), Act::NewSite(NewAct::Make)] {
        assert!(asks_key(&ws, &act) && asks_key(&ws, &Act::Sure(Box::new(act.clone()))), "{act:?}");
    }
}
