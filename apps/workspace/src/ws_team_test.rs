//! Two and three people with a computer each, and a folder that all of them can write.

use std::sync::Arc;

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::{
    admin_model::{NewServer, ServerRole},
    limits::Limits,
    team::Kind,
    team_file::{self, Standing},
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce as press_one, Act},
    ws_e2e::press,
    ws_groups::{GroupSheet, PeopleAct},
    ws_login::LoginAct,
};

pub(crate) struct Desk {
    keys: Arc<MemoryKeyring>,
    dir: TempDir,
}

impl Desk {
    pub(crate) fn new(name: &str) -> Desk {
        Desk { keys: Arc::new(MemoryKeyring::new()), dir: TempDir::new(name) }
    }

    pub(crate) fn start(&self) -> Ws {
        let mut services = Services::sample();
        services.sample_dns = None;
        services.keyring = self.keys.clone();
        services.secrets.system = Some(crate::ws_mac_test::somebody());
        let mut ws = Ws::open(self.dir.path().to_path_buf(), services);
        if ws.login.file.is_some() {
            press(&mut ws, Act::Login(LoginAct::LogIn));
            assert!(ws.login.signed_in(), "{:?}", ws.login.step);
        }
        ws
    }

    /// Writes both files, as the window does after each answer.
    fn save(&self, ws: &Ws) {
        azworkspace_core::admin_model::save(self.dir.path(), &ws.workspace, &Limits::default()).unwrap();
        if let Some(file) = &ws.team.file {
            team_file::save(self.dir.path(), file).unwrap();
        }
    }
}

pub(crate) fn act(ws: &mut Ws, act: TeamAct) {
    press(ws, Act::Team(act));
}

pub(crate) fn look(ws: &mut Ws) {
    act(ws, TeamAct::Look);
    assert_eq!(ws.team.problem, None);
}

pub(crate) fn is_told(ws: &Ws, key: &str) -> bool {
    ws.team.told.iter().any(|words| words.key == key)
}

/// Anna, who made the workspace, with a server; and she shared it in `folder`.
fn anna(desk: &Desk, folder: &TempDir) -> Ws {
    let limits = Limits::default();
    let mut ws = desk.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.workspace.add_domain("example.org", &limits).unwrap();
    press_one(&mut ws, Act::AddMyself);
    for name in ["anna", "ben"] {
        ws.drafts.person_local = name.to_string();
        press_one(&mut ws, Act::AddPerson);
    }
    ws.running = 0;
    let new = NewServer { name: "web".to_string(), host: "192.0.2.1".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] };
    ws.workspace.add_server(new, &limits).unwrap();
    act(&mut ws, TeamAct::OpenShare);
    ws.drafts.team_folder = folder.path().display().to_string();
    act(&mut ws, TeamAct::Share);
    assert_eq!((ws.team.problem.clone(), &ws.sheet), (None, &Sheet::None));
    assert_eq!((ws.actor(), ws.actor_role()), (id(&ws, "anna"), Some(Role::Owner)));
    ws
}

/// The id of the person whose address begins with `local`.
fn id(ws: &Ws, local: &str) -> String {
    ws.workspace.key_of(&format!("{local}@example.org"))
}

/// Ben joins with an invitation of Anna's.
fn ben(desk: &Desk, folder: &TempDir, anna: &mut Ws) -> Ws {
    let ben = id(anna, "ben");
    joins(desk, folder, anna, &ben)
}

/// What is copied when an invitation is shown: the whole message.
pub(crate) fn message(ws: &Ws) -> String {
    code_text(ws).unwrap().to_string()
}

/// Somebody signs in on an empty computer, pastes the message and says yes.
pub(crate) fn comes_with(desk: &Desk, message: &str) -> Ws {
    let mut ws = desk.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    says_yes(&mut ws, message);
    ws
}

/// The page of the invitation was open for long enough to be read.
pub(crate) fn has_read(ws: &mut Ws) {
    ws.join.shown = None;
}

fn says_yes(ws: &mut Ws, message: &str) {
    act(ws, TeamAct::OpenJoin);
    ws.drafts.team_code = message.to_string();
    act(ws, TeamAct::JoinNext);
    assert!(ws.team.file.is_none(), "it is only looked at");
    has_read(ws);
    act(ws, TeamAct::JoinNext);
}

fn joins(desk: &Desk, folder: &TempDir, anna: &mut Ws, who: &str) -> Ws {
    act(anna, TeamAct::Invite(who.to_string()));
    assert_eq!((&anna.team.code.as_ref().unwrap().for_whom, anna.flows.shown(), &anna.sheet), (&ForWhom::Person(who.to_string()), Some(Flow::Invite), &Sheet::None));
    let mut ws = comes_with(desk, &message(anna));
    assert_eq!((ws.team.problem.clone(), ws.flows.shown()), (None, None));
    assert_eq!(ws.team.file.as_ref().unwrap().place, Place::Folder(folder.path().display().to_string()));
    assert!(ws.team.waits && ws.is_stranger() && ws.actor_role().is_none());
    look(&mut ws);
    assert!(ws.is_stranger() && ws.workspace.servers.is_empty(), "nobody let him in yet");
    // she sees him, and signs with the next look that he is in: nobody has to press
    look(anna);
    assert!(anna.team.arrivals.is_empty() && anna.team.changed);
    look(anna);
    assert!(is_told(anna, "azworkspace-invite-came"), "{:?}", anna.team.told);
    look(&mut ws);
    look(&mut ws);
    assert_eq!((ws.actor(), ws.actor_role(), ws.is_stranger()), (who.to_string(), Some(Role::Member), false));
    ws
}

#[test]
fn a_second_person_comes_in_and_both_see_what_the_other_changes() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben(&at_ben, &folder, &mut anna);
    assert_eq!((ben.workspace.people.len(), ben.workspace.servers.len(), ben.workspace.maker.clone()), (2, 1, None));
    assert!(ben.workspace.servers[0].key.is_none() && ben.workspace.servers[0].host_key.is_none(), "no key and no confirmed server comes over");
    assert_eq!(ben.workspace.people[1].account.as_deref(), ben.login.signed_in_id(), "he said himself which account he has");
    // a member may not add a server: the button is off, and the action refused
    assert!(press_one(&mut ben, Act::AddServerSheet).is_empty());
    assert!(ben.notice.is_some());
    // Anna makes him an administrator, and he renames the server
    anna.workspace.set_role("ben@example.org", Role::Admin).unwrap();
    look(&mut anna);
    look(&mut ben);
    assert_eq!(ben.actor_role(), Some(Role::Admin));
    ben.workspace.servers[0].name = "Website".to_string();
    look(&mut ben);
    look(&mut anna);
    assert_eq!(anna.workspace.servers[0].name, "Website");
    // both keep it over a restart
    at_ben.save(&ben);
    let again = at_ben.start();
    assert_eq!((again.actor(), again.workspace.servers.len()), (id(&anna, "ben"), 1));
    // new things of two computers have other names
    let new = || NewServer { name: "db".to_string(), host: "192.0.2.9".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
    let ids = [&mut anna, &mut ben].map(|ws| ws.workspace.add_server(new(), &Limits::default()).unwrap().id);
    assert_ne!(ids[0], ids[1]);
    look(&mut anna);
    look(&mut ben);
    look(&mut anna);
    assert_eq!((anna.workspace.servers.len(), ben.workspace.servers.len()), (3, 3));
}

/// The workspace was shared as Anna, and belongs to Ben. He becomes an owner and gets his invitation; the wrong entry can be taken out two days later. The
/// list judges that by the time of its lines: a window whose clock is wrong takes nobody out.
#[test]
fn a_workspace_that_was_shared_under_the_wrong_name_gets_the_right_owner() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let (wrong, right) = (id(&anna, "anna"), id(&anna, "ben"));
    let people = |ws: &mut Ws, act: PeopleAct| press(ws, Act::People(act));
    let key = |words: Option<Words>| words.map(|words| words.key);
    people(&mut anna, PeopleAct::Sheet(GroupSheet::HandOver));
    people(&mut anna, PeopleAct::HandOver);
    assert_eq!((key(anna.notice.clone()).as_deref(), anna.workspace.person(&right).map(|ben| ben.role)), (Some("azworkspace-groups-pick-person"), Some(Role::Member)));
    people(&mut anna, PeopleAct::PickPerson(right.clone()));
    people(&mut anna, PeopleAct::HandOver);
    assert_eq!((anna.team.problem.clone(), anna.flows.shown()), (None, Some(Flow::Invite)), "the invitation comes next");
    let mut ben = comes_with(&at_ben, &message(&anna));
    look(&mut anna);
    look(&mut anna);
    let one = anna.team.arrivals[0].clone();
    act(&mut anna, TeamAct::LetIn { person: one.person, member: one.member });
    look(&mut ben);
    look(&mut ben);
    assert_eq!((ben.actor(), ben.actor_role()), (right, Some(Role::Owner)));
    // not at once, also when the window believes that the time is over
    assert_eq!(key(crate::ws_groups::owner_waits(&ben, &wrong)).as_deref(), Some("azworkspace-owner-goes-in"));
    people(&mut ben, PeopleAct::Offboard(wrong.clone()));
    assert!(ben.workspace.person(&wrong).is_some() && key(ben.notice.clone()).as_deref() == Some("azworkspace-owner-goes-in"));
    ben.access_ui.now = Some(azul_appkit::update::unix_now() + azworkspace_core::leaving::OWNER_WAIT_SECS + 60);
    assert_eq!(crate::ws_groups::owner_waits(&ben, &wrong), None);
    ben.workspace.remove_person(&wrong).unwrap();
    look(&mut ben);
    assert!(ben.workspace.person(&wrong).is_some() && is_told(&ben, "azworkspace-team-undone"), "{:?}", ben.team.told);
    look(&mut anna);
    assert_eq!(anna.actor_role(), Some(Role::Owner), "her computer is still in the space");
    // she can say no
    people(&mut anna, PeopleAct::LetStay(wrong.clone()));
    look(&mut anna);
    look(&mut ben);
    assert_eq!(ben.workspace.person(&wrong).and_then(|anna| anna.leaves_at), None);
}

/// Of two owners one wants the other one out: he is told, and nothing happens on this day.
#[test]
fn an_owner_whom_another_one_wants_out_is_told() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben(&at_ben, &folder, &mut anna);
    let him = id(&anna, "ben");
    anna.workspace.set_role(&him, Role::Owner).unwrap();
    look(&mut anna);
    look(&mut ben);
    press(&mut anna, Act::People(PeopleAct::Offboard(him.clone())));
    assert_eq!(anna.notice.clone().map(|words| words.key).as_deref(), Some("azworkspace-owner-waits"));
    press(&mut anna, Act::People(PeopleAct::AskToLeave(him.clone())));
    look(&mut anna);
    assert!(!is_told(&ben, "azworkspace-owner-asked-you"));
    look(&mut ben);
    assert!(is_told(&ben, "azworkspace-owner-asked-you"), "{:?}", ben.team.told);
    assert_eq!(ben.actor_role(), Some(Role::Owner));
    press(&mut ben, Act::People(PeopleAct::LetStay(him.clone())));
    look(&mut ben);
    look(&mut anna);
    assert_eq!(anna.workspace.leaving(&him, &anna.actor(), azul_appkit::update::unix_now()), azworkspace_core::leaving::Leaving::NotAsked);
}

/// Ben closes a key of somebody. Anna's page of the log shows it with his name, as he signed it; and when the file of his computer is written anew
/// without the entry, his own page says that it is missing.
#[test]
fn the_log_of_rights_is_signed_in_the_shared_space() {
    use azworkspace_core::access::{audit, shared::Source};
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    let event = |seq: u64, by: &str, act: audit::Act| audit::Event { seq, at: 1_800_000_000 + seq, by: by.to_string(), person: "person-9".to_string(), act, place: None, items: Vec::new(), why: None };
    let (him, her) = (id(&anna, "ben"), id(&anna, "anna"));
    // the entry says that Anna did it, and Ben's computer signs it
    audit::append(at_ben.dir.path(), &[event(1, &him, audit::Act::Started), event(2, &her, audit::Act::TakenAway)]).unwrap();
    look(&mut ben);
    assert_eq!(ben.team.file.as_ref().unwrap().access_shared, 2);
    assert!(ben.team.log.is_empty(), "nobody looks at the page");
    anna.sheet = Sheet::Groups(GroupSheet::Log);
    look(&mut anna);
    let member = ben.team.file.as_ref().unwrap().member.clone();
    let shown: Vec<_> = anna.team.log.iter().map(|entry| (entry.event.act, entry.source.clone())).collect();
    assert_eq!(shown, [(audit::Act::TakenAway, Source::Of(member.clone())), (audit::Act::Started, Source::Of(member))]);
    // his file is another one now, and every line of it fits
    std::fs::remove_file(at_ben.dir.path().join(audit::FILE)).unwrap();
    audit::append(at_ben.dir.path(), &[event(1, &him, audit::Act::Started)]).unwrap();
    assert_eq!(audit::check(at_ben.dir.path()).unwrap().broken_at, None);
    ben.sheet = Sheet::Groups(GroupSheet::Log);
    look(&mut ben);
    let shown: Vec<_> = ben.team.log.iter().map(|entry| (entry.event.act, entry.source.clone())).collect();
    assert_eq!(shown, [(audit::Act::TakenAway, Source::NotInTheFile)]);
}

/// What was done before the workspace was shared stays on the computer.
#[test]
fn the_log_of_before_the_sharing_is_not_shared() {
    use azworkspace_core::access::audit;
    let (at_anna, folder) = (Desk::new("team-anna"), TempDir::new("team-folder"));
    let old = audit::Event { seq: 1, at: 1_700_000_000, by: "person-1".to_string(), person: "person-9".to_string(), act: audit::Act::Started, place: None, items: Vec::new(), why: None };
    audit::append(at_anna.dir.path(), &[old]).unwrap();
    let mut anna = anna(&at_anna, &folder);
    look(&mut anna);
    assert_eq!(anna.team.file.as_ref().unwrap().access_shared, 1);
    let space = anna.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().space(team::SPACE, false).unwrap();
    let log = space.log(azworkspace_core::access::shared::LOG).unwrap();
    assert_eq!(log.end().unwrap(), 0);
}

/// He writes himself another role, into the file of his computer and past his program into the folder.
#[test]
fn a_member_gives_himself_nothing() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben(&at_ben, &folder, &mut anna);
    ben.workspace.set_role("ben@example.org", Role::Owner).unwrap();
    ben.workspace.servers[0].host = "203.0.113.66".to_string();
    assert_eq!(ben.actor_role(), Some(Role::Member), "the file of this computer says nothing about who he is");
    act(&mut ben, TeamAct::Look);
    assert_eq!((ben.workspace.people[1].role, ben.workspace.servers[0].host.as_str()), (Role::Member, "192.0.2.1"), "it goes back");
    // past every check of the window
    let file = ben.team.file.clone().unwrap();
    let him = id(&anna, "ben");
    let mut value = file.state.entry(Kind::Person, &him).unwrap().value.clone();
    value["role"] = "Owner".into();
    let change = Change { kind: Kind::Person, id: him.clone(), value: Some(value) };
    let space = ben.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().space(team::SPACE, false).unwrap();
    for line in team::lines(&[change]).unwrap() {
        space.log(team::LOG).unwrap().append(&line).unwrap();
    }
    look(&mut anna);
    let file = anna.team.file.as_ref().unwrap();
    assert_eq!(file.state.person_of(&ben.team.file.as_ref().unwrap().member), Some((him, Role::Member)));
    assert_eq!(anna.workspace.people[1].role, Role::Member);
    assert!(!file.state.refused.is_empty());
}

/// How many space keys are in the keyring of this computer.
fn space_keys(desk: &Desk) -> usize {
    desk.keys.names().iter().filter(|name| name.starts_with("azul-storage/spaces/")).count()
}

/// Checks that a removed computer has deleted the shared workspace: in the window, in its two files (which contained addresses like `ben@example.org`) and
/// in the keyring.
fn has_forgotten(desk: &Desk, ws: &Ws) {
    let file = ws.team.file.as_ref().unwrap();
    assert_eq!((file.standing, file.me(), &file.state, file.news.len()), (Standing::Out, None, &Team::default(), 0));
    assert!(team::has_nothing(&ws.workspace) && ws.actor().is_empty(), "{:?}", ws.workspace.people);
    assert!(ws.team.service.is_none() && ws.team.computers.is_empty() && ws.team.arrivals.is_empty() && ws.team.told.is_empty());
    assert_eq!(space_keys(desk), 0, "{:?}", desk.keys);
    desk.save(ws);
    for name in [azworkspace_core::admin_model::path_in(desk.dir.path()), desk.dir.path().join(team_file::FILE)] {
        let kept = std::fs::read_to_string(&name).unwrap();
        assert!(!kept.contains("example.org") && !kept.contains("192.0.2.1"), "{}: {kept}", name.display());
    }
    assert!(!due(ws, u64::MAX), "it has nothing to look with");
}

/// Anna takes him out. His computer says so, his program reads nothing new, and the folder as it was before brings him nothing.
#[test]
fn whoever_is_taken_out_is_out() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben(&at_ben, &folder, &mut anna);
    let before = TempDir::new("team-before");
    copy_tree(folder.path(), before.path());
    anna.workspace.remove_person("ben@example.org").unwrap();
    look(&mut anna);
    assert!(anna.team.computers.iter().all(|computer| computer.own));
    assert_eq!(space_keys(&at_ben), 1, "premise: he has a key");
    act(&mut ben, TeamAct::Look);
    assert!(ben.is_stranger() && ben.actor_role().is_none(), "{:?}", ben.team.problem);
    assert_eq!(ben.stranger_words().key, "azworkspace-team-out");
    has_forgotten(&at_ben, &ben);
    anna.workspace.name = "After him".to_string();
    look(&mut anna);
    // somebody who can write into the folder puts the old state back
    std::fs::remove_dir_all(folder.path().join("AzWorkspace")).unwrap();
    copy_tree(before.path(), folder.path());
    // Her computer has copies of what it has read, and puts it back.
    look(&mut anna);
    assert_eq!((anna.workspace.people.len(), anna.workspace.name.as_str()), (1, "After him"));
    act(&mut ben, TeamAct::Look);
    assert!(ben.is_stranger() && ben.workspace.name != "After him", "{:?}", ben.team.problem);
    assert!(at_ben.start().actor_role().is_none());
}

/// Anna took Ben out by mistake and invites him once more. His window takes the new invitation, and the note of the removal is gone after a restart too.
#[test]
fn whoever_was_taken_out_joins_again_with_a_new_invitation() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben(&at_ben, &folder, &mut anna);
    let before = ben.team.file.clone();
    act(&mut ben, TeamAct::JoinAgain);
    assert_eq!((&ben.team.file, ben.flows.shown()), (&before, None), "a member does not lose the workspace with this");

    anna.workspace.remove_person("ben@example.org").unwrap();
    look(&mut anna);
    act(&mut ben, TeamAct::Look);
    assert!(is_out(&ben) && ben.is_stranger());
    at_ben.save(&ben);
    let page = crate::ws_team_ui::outside(&ben, &azul::prelude::RefAny::new(())).unwrap();
    assert!(page.iter().any(|dom| crate::has_id(dom, "workspace-team-join-again")));
    act(&mut ben, TeamAct::JoinAgain);
    assert_eq!((ben.flows.shown(), ben.is_stranger(), ben.actor_role()), (Some(Flow::Join), false, Some(Role::Owner)), "an empty workspace of his own");
    let save = ben.take_save().unwrap();
    let _saved = crate::ws_jobs::run_with(save, &Limits::default(), &mut |_| ());
    assert_eq!(team_file::load(at_ben.dir.path()).unwrap(), None);

    anna.drafts.person_local = "ben".to_string();
    press_one(&mut anna, Act::AddPerson);
    anna.running = 0;
    look(&mut anna);
    let him = id(&anna, "ben");
    act(&mut anna, TeamAct::Invite(him.clone()));
    let link = message(&anna);
    says_yes(&mut ben, &link);
    assert_eq!(ben.team.problem, None);
    look(&mut anna);
    look(&mut anna);
    look(&mut ben);
    look(&mut ben);
    assert_eq!((ben.actor(), ben.actor_role(), ben.workspace.servers.len()), (him, Some(Role::Member), 1));
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// An administrator gives a server another address. The keys of the others go there only after they confirmed it.
#[test]
fn a_new_address_of_a_server_is_confirmed_on_every_computer() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    anna.workspace.set_role("ben@example.org", Role::Admin).unwrap();
    anna.workspace.servers[0].host_key = Some("SHA256:confirmed".to_string());
    look(&mut anna);
    let mut ben = {
        anna.workspace.set_role("ben@example.org", Role::Member).unwrap();
        ben(&at_ben, &folder, &mut anna)
    };
    anna.workspace.set_role("ben@example.org", Role::Admin).unwrap();
    look(&mut anna);
    look(&mut ben);
    ben.workspace.servers[0].host = "203.0.113.66".to_string();
    look(&mut ben);
    look(&mut anna);
    assert_eq!((anna.workspace.servers[0].host.as_str(), &anna.workspace.servers[0].host_key), ("203.0.113.66", &None));
    assert!(is_told(&anna, "azworkspace-team-moved"), "{:?}", anna.team.told);
}

/// Another computer of Anna's: she is the same person there, and nobody has to let her in.
#[test]
fn a_second_computer_of_the_same_person() {
    let (at_anna, laptop, folder) = (Desk::new("team-anna"), Desk::new("team-laptop"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    act(&mut anna, TeamAct::AddComputer);
    assert_eq!((&anna.team.code.as_ref().unwrap().for_whom, &anna.sheet), (&ForWhom::OwnComputer, &Sheet::Team(TeamSheet::Code)));
    let mut ws = comes_with(&laptop, &message(&anna));
    assert_eq!((ws.actor(), ws.actor_role(), ws.workspace.servers.len()), (id(&anna, "anna"), Some(Role::Owner), 1));
    look(&mut anna);
    let other = anna.team.computers.iter().find(|computer| !computer.own).unwrap().id.clone();
    assert_eq!(anna.team.computers.len(), 2);
    // the page asks first, and a second press takes it out
    act(&mut anna, TeamAct::AskRemoveComputer(other.clone()));
    assert_eq!((&anna.sheet, anna.team.computers.len()), (&Sheet::Team(TeamSheet::Computer), 2));
    look(&mut ws);
    assert!(!ws.is_stranger());
    act(&mut anna, TeamAct::RemoveComputer { device: other, leaves: Leaves::Replaced });
    assert_eq!((&anna.sheet, anna.team.leaving.clone(), anna.team.computers.len()), (&Sheet::None, None, 1));
    act(&mut ws, TeamAct::Look);
    assert!(ws.is_stranger());
    has_forgotten(&laptop, &ws);
}

/// Links go on only when a computer of the same person signs them. For this computer and for one of somebody else nobody here does, so the press that
/// promises it takes nothing out.
#[test]
fn nobody_promises_links_that_nobody_here_can_keep() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let _ben = ben(&at_ben, &folder, &mut anna);
    look(&mut anna);
    let all: Vec<(String, bool)> = anna.team.computers.iter().map(|computer| (computer.id.clone(), computer.own)).collect();
    assert_eq!(all.len(), 2);
    for (device, own) in all {
        assert_eq!(whose(&anna, &device).map(|(_, whose)| whose), Some(if own { Whose::This } else { Whose::SomebodyElses }));
        act(&mut anna, TeamAct::RemoveComputer { device, leaves: Leaves::Replaced });
        assert_eq!((anna.team.computers.len(), anna.team.problem.clone()), (2, None));
    }
    act(&mut anna, TeamAct::AskRemoveComputer("0".repeat(32)));
    assert_eq!(anna.sheet, Sheet::None, "no computer of the workspace");
}

/// A workspace of one person works as before, without any place, and the timer asks nothing.
#[test]
fn a_workspace_of_one_person_stays_as_it_is() {
    let desk = Desk::new("team-alone");
    let mut ws = desk.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    assert!(!due(&ws, u64::MAX));
    act(&mut ws, TeamAct::Look);
    assert!(!ws.team.busy);
    act(&mut ws, TeamAct::OpenShare);
    act(&mut ws, TeamAct::Share);
    assert_eq!(ws.team.problem.as_ref().map(|words| words.key.as_str()), Some("azworkspace-invite-own-name-missing"), "the list has the owner first");
    // the file of a shared one that cannot be read: nobody decides alone then
    std::fs::write(desk.dir.path().join(team_file::FILE), "{").unwrap();
    let ws = desk.start();
    assert_eq!(ws.unreadable.as_ref().map(|words| words.key.as_str()), Some("azworkspace-team-not-read"));
}

/// The file of the workspace could not be read, the window had an empty one, and the next look took every server and every person away from
/// everybody.
#[test]
fn a_workspace_that_cannot_be_read_takes_nothing_from_the_others() {
    let (at_anna, folder) = (Desk::new("team-anna"), TempDir::new("team-folder"));
    let ws = anna(&at_anna, &folder);
    at_anna.save(&ws);
    let before = list_of(&folder).1;
    std::fs::write(at_anna.dir.path().join(azworkspace_core::admin_model::FILE), r#"{"format": 9999}"#).unwrap();
    let mut again = at_anna.start();
    assert!(again.unreadable.is_some() && again.workspace.is_empty() && again.team.file.is_some());
    // she is signed in, and the timer comes
    (again.login, again.team.changed) = (ws.login, true);
    assert!(!due(&again, u64::MAX));
    let mut out = Vec::new();
    reduce(&mut again, TeamAct::Look, &mut out);
    assert!(out.is_empty() && !again.team.busy);
    assert_eq!((&again.team.problem, list_of(&folder).1), (&again.unreadable, before));
}

/// The file of the workspace came back out of a backup, or a version that knows no list had saved it: whatever was missing in it was signed as
/// taken away.
#[test]
fn an_older_workspace_beside_the_list_takes_nothing_from_the_others() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    at_anna.save(&anna);
    let path = at_anna.dir.path().join(azworkspace_core::admin_model::FILE);
    let backup = std::fs::read(&path).unwrap();
    let _ben = ben(&at_ben, &folder, &mut anna);
    anna.workspace.servers[0].name = "Website".to_string();
    look(&mut anna);
    // changed since, and not in the list yet: a start does not lose it
    anna.workspace.add_domain("example.net", &Limits::default()).unwrap();
    at_anna.save(&anna);
    let mut again = at_anna.start();
    assert_eq!((&again.workspace.domains, waits_untold(&again)), (&anna.workspace.domains, false));

    let mut no_list: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    no_list.as_object_mut().unwrap().remove("list_read");
    no_list["people"].as_array_mut().unwrap().iter_mut().for_each(|person| drop(person.as_object_mut().unwrap().remove("member")));
    look(&mut anna);
    at_anna.save(&anna);
    for older in [backup, serde_json::to_vec(&no_list).unwrap()] {
        std::fs::write(&path, older).unwrap();
        again = at_anna.start();
        let list = &again.team.file.as_ref().unwrap().state;
        assert_eq!(list.changes(&again.workspace), Vec::new());
        assert!(again.workspace.people.iter().all(|person| person.member.is_some()) && again.workspace.people.len() == 2);
        assert_eq!((again.workspace.servers[0].name.as_str(), again.workspace.list_read), ("Website", list.read));
        assert!(waits_untold(&again), "she is told");
    }
}

#[test]
fn the_timer_looks_after_a_change_and_once_a_minute() {
    let (at_anna, folder) = (Desk::new("team-anna"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let now = anna.team.asked_at;
    anna.team.changed = false;
    assert!(!due(&anna, now + 59) && due(&anna, now + 60));
    anna.team.changed = true;
    assert!(!due(&anna, now + 1) && due(&anna, now + 2));
    anna.services.gate.close();
    assert!(!due(&anna, now + 90), "the keyring is closed");
}

/// The folder of the signed list, and the number of its last file.
fn list_of(folder: &TempDir) -> (PathBuf, u64) {
    let dirs = |path: &std::path::Path| std::fs::read_dir(path).unwrap().map(|entry| entry.unwrap().path()).collect::<Vec<PathBuf>>();
    let mut logs: Vec<PathBuf> = dirs(&folder.path().join("AzWorkspace/s")).iter().filter(|space| space.join("l").is_dir()).flat_map(|space| dirs(&space.join("l"))).collect();
    assert_eq!(logs.len(), 1, "{logs:?}");
    let log = logs.remove(0);
    let last = dirs(&log).iter().filter_map(|file| file.file_stem()?.to_str()?.parse::<u64>().ok()).max().unwrap();
    (log, last)
}

fn line_in(log: &std::path::Path, number: u64) -> PathBuf {
    std::fs::read_dir(log).unwrap().map(|entry| entry.unwrap().path()).find(|file| file.file_stem().and_then(|name| name.to_str()).and_then(|name| name.parse().ok()) == Some(number)).unwrap()
}

/// Ben, whom Anna made an administrator.
fn ben_the_administrator(desk: &Desk, folder: &TempDir, anna: &mut Ws) -> Ws {
    let mut ws = ben(desk, folder, anna);
    anna.workspace.set_role("ben@example.org", Role::Admin).unwrap();
    look(anna);
    look(&mut ws);
    assert_eq!(ws.actor_role(), Some(Role::Admin));
    ws
}

/// Somebody without any key writes something behind the list, everybody looks, and he takes it away again.
#[test]
fn what_nobody_signed_stops_nobody() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben(&at_ben, &folder, &mut anna);
    let (log, last) = list_of(&folder);
    let name = line_in(&log, last).file_name().unwrap().to_str().unwrap().replace(&last.to_string(), &(last + 1).to_string());
    std::fs::write(log.join(&name), "something").unwrap();
    look(&mut anna);
    look(&mut ben);
    std::fs::remove_file(log.join(&name)).unwrap();
    look(&mut anna);
    look(&mut ben);
    anna.workspace.name = "After it".to_string();
    look(&mut anna);
    look(&mut ben);
    assert_eq!(ben.workspace.name, "After it");
}

/// `who` blocks the list for everybody: the last line in the folder is signed by `who`, but it names a line before it that does not exist.
///
/// Example: the list has 5 lines. `who` writes the lines 6 to 11. Then the folder is reset to the 5 lines, and Anna writes line 6. Now somebody puts an
/// unsigned line 7 and the line 8 of `who` into the folder. Line 8 names the line 7 of `who`, which is missing. An unsigned line is skipped, a signed one
/// that does not fit is reported as damage (`Log::held_up_by`). Two lines of `who` that fit to each other would be skipped as well.
fn holds_up(who: &Service, folder: &TempDir, anna: &mut Ws) {
    let (before, theirs) = (TempDir::new("team-before"), TempDir::new("team-theirs"));
    copy_tree(folder.path(), before.path());
    let (_, last) = list_of(folder);
    let space = who.space(team::SPACE, false).unwrap();
    let log = space.log(team::LOG).unwrap();
    for _ in 0..6 {
        log.append("").unwrap();
    }
    copy_tree(folder.path(), theirs.path());
    // reset the folder, and let Anna write into the list
    std::fs::remove_dir_all(folder.path().join("AzWorkspace")).unwrap();
    copy_tree(before.path(), folder.path());
    anna.workspace.name = "Hers".to_string();
    look(anna);
    let ((log, hers), (their_log, _)) = (list_of(folder), list_of(&theirs));
    assert!(hers > last && hers + 2 <= last + 6, "{last}, {hers}");
    let put = |number: u64, bytes: &[u8]| std::fs::write(log.join(line_in(&their_log, number).file_name().unwrap()), bytes).unwrap();
    put(hers + 1, b"unsigned");
    put(hers + 2, &std::fs::read(line_in(&their_log, hers + 2)).unwrap());
    act(anna, TeamAct::Look);
}

/// Dora is in the account and has a role in the space, and nobody wrote her into the list.
fn dora(desk: &Desk, anna: &Ws, role: azlin_space_kit::Role) -> (Service, Arrival) {
    let service = anna.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap();
    let code = service.invite_member("person-90").unwrap();
    let place = anna.team.file.as_ref().unwrap().place.clone();
    let job = Job { call: Call::Join { code, account: "dora-key".to_string() }, place, file: None, send: Vec::new(), service: None, azlin: None, keyring: desk.keys.clone(), dir: desk.dir.path().to_path_buf(), drives: None, now: 1, shows_log: false };
    let found = crate::ws_team_work::run(job).result.unwrap();
    let her = Arrival { person: "person-90".to_string(), member: found.file.member.clone() };
    if role == azlin_space_kit::Role::Manager {
        service.set_rank(&her.member, azlin_space_kit::Rank::Administrator).unwrap();
    }
    service.space(team::SPACE, false).unwrap().grant(&her.member, role).unwrap();
    (found.service.own_drive().cloned().unwrap(), her)
}

/// She stops the list, and Anna can take her out all the same.
#[test]
fn a_stranger_who_makes_the_list_unreadable_is_taken_out() {
    let (at_anna, at_dora, folder) = (Desk::new("team-anna"), Desk::new("team-dora"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let (dora, her) = dora(&at_dora, &anna, azlin_space_kit::Role::Editor);
    holds_up(&dora, &folder, &mut anna);
    assert!(matches!(&anna.team.door, Door::Damaged { by: Some(one), .. } if *one == her), "{:?}", anna.team.door);
    assert_eq!(anna.team.strangers, [her.clone()], "the button is there");
    act(&mut anna, TeamAct::TakeOut(her.member));
    look(&mut anna);
    assert_eq!((&anna.team.door, anna.team.strangers.len(), anna.workspace.name.as_str()), (&Door::Open, 0, "Hers"));
    assert_eq!(anna.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().members().unwrap().len(), 1);
}

/// Ben does it. Taking him out does not need the list.
#[test]
fn whoever_makes_the_list_unreadable_is_taken_out() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let ben = ben(&at_ben, &folder, &mut anna);
    holds_up(&ben.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap(), &folder, &mut anna);
    assert!(matches!(&anna.team.door, Door::Damaged { by: Some(one), .. } if one.person == id(&anna, "ben")), "{:?}", anna.team.door);
    assert!(anna.team.door.may_stay_shut() && anna.team.strangers.is_empty(), "she can share hers anew, and he is a person of the list");
    anna.workspace.remove_person("ben@example.org").unwrap();
    look(&mut anna);
    look(&mut anna);
    assert_eq!((anna.workspace.people.len(), anna.workspace.name.as_str()), (1, "Hers"));
    assert_eq!(anna.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().members().unwrap().len(), 1);
    // and a computer that has read nothing yet reads all of it
    std::fs::remove_dir_all(at_anna.dir.path().join("space")).unwrap();
    anna.team.service = None;
    look(&mut anna);
    assert_eq!(anna.workspace.name, "Hers");
}

/// A changed program of an administrator puts the owner out of the space. Ben is the only other one, so he is the only one who has the key.
#[test]
fn an_owner_who_was_put_out_does_not_lose_her_workspace() {
    let (at_anna, at_ben, folder, other) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"), TempDir::new("team-other"));
    let mut anna = anna(&at_anna, &folder);
    let ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    let her = anna.team.file.as_ref().unwrap().member.clone();
    ben.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().space(team::SPACE, false).unwrap().revoke(&her).unwrap();
    act(&mut anna, TeamAct::StartAnew);
    assert!(anna.team.file.is_some(), "only a list that cannot be opened is given up");
    act(&mut anna, TeamAct::Look);
    assert_eq!((&anna.team.door, anna.team.problem.clone()), (&Door::ClosedToOwner, None));
    assert_eq!((anna.is_stranger(), anna.actor_role()), (false, Some(Role::Owner)));
    // He would take the only key with him: he stays, and she is told.
    let him = id(&anna, "ben");
    anna.workspace.remove_person(&him).unwrap();
    act(&mut anna, TeamAct::Look);
    assert_eq!(anna.team.door, Door::OnlyKeyOf(him));
    assert_eq!(anna.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().members().unwrap().len(), 2);
    // So she shares what she has in another place, and it is there after a restart, too. A look that ran meanwhile brings the old list not back.
    let mut out = Vec::new();
    super::look(&mut anna, Call::Look, &mut out);
    let late = out.into_iter().find_map(|effect| match effect {
        Effect::Job(job) => match *job {
            WsJob::Team(job) => Some(crate::ws_team_work::run(*job)),
            _ => None,
        },
        _ => None,
    });
    act(&mut anna, TeamAct::StartAnew);
    let _next = apply(&mut anna, late.unwrap());
    assert_eq!((anna.team.file.is_none(), &anna.sheet, anna.actor_role()), (true, &Sheet::Team(TeamSheet::Share), Some(Role::Owner)));
    assert!(anna.workspace.people.iter().all(|person| person.member.is_none()));
    let save = anna.take_save().unwrap();
    let _saved = crate::ws_jobs::run_with(save, &Limits::default(), &mut |_| ());
    assert_eq!(team_file::load(at_anna.dir.path()).unwrap(), None);
    anna.drafts.team_folder = other.path().display().to_string();
    act(&mut anna, TeamAct::Share);
    look(&mut anna);
    assert_eq!((anna.workspace.people.len(), anna.workspace.servers.len(), anna.actor_role()), (1, 1, Some(Role::Owner)));
    assert_eq!((&anna.team.door, anna.team.file.as_ref().unwrap().state.changes(&anna.workspace).len()), (&Door::Open, 0));
}

/// The same with Carla, who has the key as well: he goes at once, and her computer hands Anna the key.
#[test]
fn an_administrator_does_not_put_the_owner_out() {
    let (at_anna, at_ben, at_carla, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), Desk::new("team-carla"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    anna.drafts.person_local = "carla".to_string();
    press_one(&mut anna, Act::AddPerson);
    anna.running = 0;
    look(&mut anna);
    let her = id(&anna, "carla");
    let mut carla = joins(&at_carla, &folder, &mut anna, &her);
    let ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    let her = anna.team.file.as_ref().unwrap().member.clone();
    ben.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().space(team::SPACE, false).unwrap().revoke(&her).unwrap();
    anna.workspace.remove_person("ben@example.org").unwrap();
    act(&mut anna, TeamAct::Look);
    assert_eq!(anna.team.door, Door::NoKeyYet);
    assert_eq!(anna.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().members().unwrap().len(), 2, "he is out");
    act(&mut carla, TeamAct::Look);
    act(&mut anna, TeamAct::Look);
    assert_eq!(anna.team.door, Door::Open);
    anna.workspace.name = "Hers".to_string();
    look(&mut anna);
    look(&mut carla);
    assert_eq!((anna.workspace.people.len(), carla.workspace.people.len(), carla.workspace.name.as_str()), (2, 2, "Hers"));
    let file = anna.team.file.as_ref().unwrap();
    assert!(file.state.changes(&anna.workspace).is_empty() && file.state.refused.is_empty());
}

/// Dora does it, whom the list does not have: Anna finds her among the strangers, takes her out, and Carla's computer hands Anna the key.
#[test]
fn a_stranger_does_not_put_the_owner_out() {
    let (at_anna, at_carla, at_dora, folder) = (Desk::new("team-anna"), Desk::new("team-carla"), Desk::new("team-dora"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    anna.drafts.person_local = "carla".to_string();
    press_one(&mut anna, Act::AddPerson);
    anna.running = 0;
    look(&mut anna);
    let her = id(&anna, "carla");
    let mut carla = joins(&at_carla, &folder, &mut anna, &her);
    let (dora, her) = dora(&at_dora, &anna, azlin_space_kit::Role::Manager);
    let owner = anna.team.file.as_ref().unwrap().member.clone();
    dora.space(team::SPACE, false).unwrap().revoke(&owner).unwrap();
    act(&mut anna, TeamAct::Look);
    assert_eq!((&anna.team.door, &anna.team.strangers), (&Door::ClosedToOwner, &vec![her.clone()]));
    act(&mut anna, TeamAct::TakeOut(her.member));
    assert_eq!((&anna.team.door, anna.team.strangers.len()), (&Door::NoKeyYet, 0), "{:?}", anna.team.problem);
    assert_eq!(anna.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().members().unwrap().len(), 2, "she is out");
    act(&mut carla, TeamAct::Look);
    act(&mut anna, TeamAct::Look);
    assert_eq!(anna.team.door, Door::Open);
}

/// Both change the same server at the same moment, again and again. Each change is there in the end, on both computers, and nobody is told that something
/// does not hold.
#[test]
fn two_who_write_at_once_lose_nothing() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    let job = |ws: &mut Ws| {
        let mut out = Vec::new();
        super::look(ws, Call::Look, &mut out);
        match out.pop() {
            Some(Effect::Job(job)) => match *job {
                WsJob::Team(job) => *job,
                _ => panic!("another job"),
            },
            _ => panic!("no job"),
        }
    };
    for round in 0..12 {
        anna.workspace.servers[0].name = format!("web-{round}");
        ben.workspace.servers[0].user = format!("deploy{round}");
        let (first, second) = (job(&mut anna), job(&mut ben));
        let (hers, his) = std::thread::scope(|scope| {
            let hers = scope.spawn(move || crate::ws_team_work::run(first));
            let his = scope.spawn(move || crate::ws_team_work::run(second));
            (hers.join().unwrap(), his.join().unwrap())
        });
        for (ws, answer) in [(&mut anna, hers), (&mut ben, his)] {
            let _next = apply(ws, answer);
            assert_eq!(ws.team.problem, None);
        }
        look(&mut anna);
        look(&mut ben);
        for ws in [&anna, &ben] {
            let server = &ws.workspace.servers[0];
            assert_eq!((server.name.clone(), server.user.clone()), (format!("web-{round}"), format!("deploy{round}")));
            assert!(!is_told(ws, "azworkspace-team-overtaken") && !is_told(ws, "azworkspace-team-undone"), "{:?}", ws.team.told);
        }
    }
}

/// His program changes his own entry before each look of hers.
#[test]
fn whoever_goes_does_not_stay_by_changing_his_entry() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    let another = |ben: &mut Ws, account: &str| {
        ben.workspace.people[1].account = Some(account.to_string());
        look(ben);
    };
    another(&mut ben, "one");
    anna.workspace.set_role("ben@example.org", Role::Member).unwrap();
    look(&mut anna);
    assert_eq!(anna.workspace.people[1].role, Role::Member);
    another(&mut ben, "two");
    assert_eq!(ben.actor_role(), Some(Role::Member));
    anna.workspace.remove_person("ben@example.org").unwrap();
    look(&mut anna);
    assert_eq!(anna.workspace.people.len(), 1);
    act(&mut ben, TeamAct::Look);
    assert!(ben.is_stranger());
}

/// Nobody changes anything, and nothing is written: with a mailbox that was made, and a person with two computers.
#[test]
fn a_look_without_a_change_writes_nothing() {
    let (at_anna, at_ben, laptop, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), Desk::new("team-laptop"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben(&at_ben, &folder, &mut anna);
    anna.workspace.people[1].mail.as_mut().unwrap().mailbox = azworkspace_core::admin_model::Mailbox::Yes;
    act(&mut anna, TeamAct::AddComputer);
    let mut second = comes_with(&laptop, &message(&anna));
    let mut all = [&mut anna, &mut ben, &mut second];
    for _ in 0..2 {
        all.iter_mut().for_each(|ws| look(ws));
    }
    let (_, last) = list_of(&folder);
    for ws in &mut all {
        look(ws);
        assert!(ws.team.told.iter().all(|words| !words.key.contains("overtaken") && !words.key.contains("undone")), "{:?}", ws.team.told);
    }
    assert_eq!(list_of(&folder).1, last);
}

/// Another account of the same computer signs in: it is nobody in this workspace.
#[test]
fn another_account_of_the_computer_is_a_stranger() {
    let (at_anna, folder) = (Desk::new("team-anna"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    anna.team.file.as_mut().unwrap().account = "another".to_string();
    assert!(anna.is_stranger() && anna.actor_role().is_none() && anna.actor().is_empty());
    // Hers signed in while a look ran that made a code: neither the code nor the connection is for her.
    let mut hers = anna.team.file.clone().unwrap();
    hers.state.read = 0;
    let desk = Desk::new("team-other-account");
    let found = crate::ws_team_work::run(Job { call: Call::AddComputer, place: hers.place.clone(), file: Some(hers), send: Vec::new(), service: anna.team.service.take(), keyring: at_anna.keys.clone(), dir: desk.dir.path().to_path_buf(), drives: None, now: 1, shows_log: false });
    assert!(found.result.as_ref().is_ok_and(|found| found.code.is_some()));
    let _next = apply(&mut anna, found);
    assert!(anna.team.code.is_none() && anna.team.service.is_none() && anna.sheet == Sheet::None);
    assert_eq!(anna.stranger_words().key, "azworkspace-team-other-account");
    let asked_at = anna.team.asked_at;
    anna.team.asked_at = 0;
    act(&mut anna, TeamAct::Look);
    assert!(anna.team.asked_at == 0 && !due(&anna, asked_at + 90), "nothing is read or written for it");
}

/// The file of the workspace is gone, or was put aside, and the signed list is there.
#[test]
fn a_lost_file_takes_nothing_from_the_others() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    at_ben.save(&ben);
    std::fs::write(azworkspace_core::admin_model::path_in(at_ben.dir.path()), "{").unwrap();
    let again = at_ben.start();
    assert_eq!((again.workspace.servers.len(), again.workspace.people.len()), (1, 2));
    let file = again.team.file.as_ref().unwrap();
    assert!(file.state.changes(&again.workspace).is_empty(), "nothing is said to be gone");
    look(&mut ben);
}

/// Both rename the server. The second one hears that his name does not hold.
#[test]
fn whoever_was_second_is_told() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    anna.workspace.servers[0].name = "Website".to_string();
    ben.workspace.servers[0].name = "Pages".to_string();
    look(&mut anna);
    look(&mut ben);
    assert_eq!(ben.workspace.servers[0].name, "Website");
    assert!(ben.team.told.contains(&Words::new("azworkspace-team-overtaken").arg("name", "Website")), "{:?}", ben.team.told);
}

/// One look brings a new address, and takes back what he did: he hears both. When nobody is signed in, he hears it when he is back.
#[test]
fn everything_that_does_not_hold_is_told() {
    let _english = crate::l10n::in_english();
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    let both = |anna: &mut Ws, ben: &mut Ws, round: u8| {
        anna.workspace.servers[0].host = format!("203.0.113.{round}");
        anna.workspace.servers[0].name = format!("Website {round}");
        ben.workspace.servers[0].name = format!("Pages {round}");
        look(anna);
    };
    both(&mut anna, &mut ben, 1);
    look(&mut ben);
    assert!(is_told(&ben, "azworkspace-team-moved") && is_told(&ben, "azworkspace-team-overtaken"), "{:?}", ben.team.told);
    let shown = ben.notice.as_ref().map(say).unwrap();
    assert!(shown.contains("New address") && shown.contains("Website 1") && shown.contains("somebody else changed this"), "{shown}");
    // He closed it, so the next one says only what is new. He signs out while the look runs.
    ben.notice = None;
    both(&mut anna, &mut ben, 2);
    let mut out = Vec::new();
    super::look(&mut ben, Call::Look, &mut out);
    let late = out.into_iter().find_map(|effect| match effect {
        Effect::Job(job) => match *job {
            WsJob::Team(job) => Some(crate::ws_team_work::run(*job)),
            _ => None,
        },
        _ => None,
    });
    let signed_in = std::mem::replace(&mut ben.login.step, Step::Idle);
    let _next = apply(&mut ben, late.unwrap());
    assert_eq!((ben.notice.clone(), ben.team.file.as_ref().unwrap().news.len()), (None, 2));
    at_ben.save(&ben);
    assert_eq!(team_file::load(at_ben.dir.path()).unwrap().unwrap().news.len(), 2, "and over a restart");
    ben.login.step = signed_in;
    look(&mut ben);
    assert!(ben.notice.as_ref().map(say).is_some_and(|shown| shown.contains("New address") && shown.contains("Website 2") && !shown.contains("Website 1")), "{:?}", ben.notice);
    assert!(ben.team.file.as_ref().unwrap().news.is_empty());
    // What is on the screen when he signs out waits for him as well.
    keep_untold(&mut ben);
    assert_eq!((ben.notice.clone(), ben.team.file.as_ref().unwrap().news.len()), (None, 2));
    look(&mut ben);
    assert!(is_told(&ben, "azworkspace-team-moved") && ben.notice.is_some());
}

/// A new computer of Anna's is shown the list without its newest lines. It takes nobody out for that, and asks her.
#[test]
fn a_list_that_is_not_whole_takes_nobody_out() {
    let (at_anna, at_ben, laptop, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), Desk::new("team-laptop"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let ben = ben(&at_ben, &folder, &mut anna);
    let his = ben.team.file.as_ref().unwrap().member.clone();
    act(&mut anna, TeamAct::AddComputer);
    let (log, last) = list_of(&folder);
    (2..=last).for_each(|number| std::fs::remove_file(line_in(&log, number)).unwrap());
    let mut ws = comes_with(&laptop, &message(&anna));
    assert_eq!((ws.actor_role(), ws.workspace.people.len()), (Some(Role::Owner), 1));
    let count = |ws: &Ws| ws.team.service.as_ref().and_then(Connection::own_drive).cloned().unwrap().members().unwrap().len();
    assert_eq!((count(&ws), ws.team.strangers.clone()), (2, vec![Arrival { person: id(&anna, "ben"), member: his.clone() }]));
    look(&mut ws);
    assert_eq!(count(&ws), 2);
    // Her own word takes him out.
    act(&mut ws, TeamAct::TakeOut(his));
    assert_eq!((count(&ws), ws.team.strangers.len()), (1, 0));
}

/// The first look of a new administrator saw a list without the line that lets him in (a program that copies files brings them one by one). With the
/// next one everything in the list was taken for something that he had taken away.
#[test]
fn an_administrator_whose_line_comes_late_takes_nothing_away() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    anna.workspace.set_role("ben@example.org", Role::Admin).unwrap();
    look(&mut anna);
    let ben = id(&anna, "ben");
    act(&mut anna, TeamAct::Invite(ben));
    let mut ben = comes_with(&at_ben, &message(&anna));
    look(&mut anna);
    let (log, last) = list_of(&folder);
    let one = anna.team.arrivals.first().cloned().unwrap();
    act(&mut anna, TeamAct::LetIn { person: one.person, member: one.member });
    // the lines that let him in are not there yet
    let aside = TempDir::new("team-late");
    let late: Vec<(PathBuf, PathBuf)> = (last + 1..=list_of(&folder).1).map(|number| line_in(&log, number)).map(|line| (aside.path().join(line.file_name().unwrap()), line)).collect();
    late.iter().for_each(|(there, line)| std::fs::rename(line, there).unwrap());
    act(&mut ben, TeamAct::Look);
    assert!(ben.team.file.as_ref().is_some_and(|file| file.state.read > 0 && file.me().is_none()) && ben.workspace.servers.is_empty());
    late.iter().for_each(|(there, line)| std::fs::rename(there, line).unwrap());
    assert!(is_told(&ben, JOINED));
    look(&mut ben);
    assert!(!is_told(&ben, JOINED) && !is_told(&ben, OTHER_STATE), "{:?}", ben.team.told);
    look(&mut ben);
    look(&mut anna);
    for ws in [&anna, &ben] {
        assert_eq!((ws.workspace.people.len(), ws.workspace.servers.len()), (2, 1));
    }
    assert_eq!(team::shared(&ben.workspace), team::shared(&anna.workspace));
    assert_eq!(ben.actor_role(), Some(Role::Admin));
}

/// The list got another history that is as long as the one before and does not name him, and somebody let him in again. What only the new history
/// had was signed as taken away by him.
#[test]
fn a_history_that_does_not_name_him_takes_nothing_from_the_others() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    let new = NewServer { name: "mail".to_string(), host: "192.0.2.2".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] };
    anna.workspace.add_server(new, &Limits::default()).unwrap();
    look(&mut anna);
    look(&mut anna);
    // He has judged as many lines as she has, and they do not name him.
    let mut state = serde_json::to_value(&anna.team.file.as_ref().unwrap().state).unwrap();
    let him = serde_json::json!(["person", id(&anna, "ben")]);
    let entry = state["entries"].as_array_mut().unwrap().iter_mut().find(|entry| entry[0] == him).unwrap();
    entry[1]["value"].as_object_mut().unwrap().remove("member").unwrap();
    let file = ben.team.file.as_mut().unwrap();
    file.state = serde_json::from_value(state).unwrap();
    assert!(file.me().is_none());
    ben.workspace.list_read = file.state.read;
    assert_eq!(ben.workspace.servers.len(), 1);

    anna.workspace.people.iter_mut().find(|person| person.is("ben@example.org")).unwrap().name = "Ben Example".to_string();
    look(&mut anna);
    look(&mut ben);
    assert!(is_told(&ben, OTHER_STATE), "{:?}", ben.team.told);
    look(&mut ben);
    look(&mut anna);
    for ws in [&anna, &ben] {
        assert_eq!((ws.workspace.people.len(), ws.workspace.servers.len()), (2, 2));
    }
}

/// The workspace was saved and the list beside it was not. What somebody had taken away by then was there again, and the next start took it away from
/// everybody.
#[test]
fn a_list_that_was_not_saved_takes_nothing_from_the_others() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let limits = Limits::default();
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    anna.workspace.add_domain("example.net", &limits).unwrap();
    look(&mut anna);
    look(&mut ben);
    at_ben.save(&ben);
    anna.workspace.remove_domain("example.net").unwrap();
    look(&mut anna);
    look(&mut ben);
    assert_eq!(ben.workspace.domains.len(), 1);
    azworkspace_core::admin_model::save(at_ben.dir.path(), &ben.workspace, &limits).unwrap();
    anna.workspace.add_domain("example.net", &limits).unwrap();
    look(&mut anna);

    let mut again = at_ben.start();
    let list = &again.team.file.as_ref().unwrap().state;
    assert_eq!((again.workspace.list_read, list.changes(&again.workspace)), (list.read, Vec::new()));
    assert!(waits_untold(&again), "he is told");
    again.login = ben.login;
    look(&mut again);
    look(&mut again);
    look(&mut anna);
    for ws in [&anna, &again] {
        assert_eq!(ws.workspace.domains.len(), 2);
    }
}

/// An administrator was taken out, his workspace came out of a backup, and he was put in again. What the backup did not have was signed as taken away
/// by him.
#[test]
fn whoever_is_put_in_again_with_an_older_workspace_takes_nothing_away() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let limits = Limits::default();
    let mut anna = anna(&at_anna, &folder);
    let mut ben = ben_the_administrator(&at_ben, &folder, &mut anna);
    at_ben.save(&ben);
    let path = azworkspace_core::admin_model::path_in(at_ben.dir.path());
    let backup = std::fs::read(&path).unwrap();
    let new = NewServer { name: "mail".to_string(), host: "192.0.2.2".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] };
    anna.workspace.add_server(new, &limits).unwrap();
    look(&mut anna);
    look(&mut ben);
    assert_eq!(ben.workspace.servers.len(), 2);
    // he was taken out, and the list still names him
    ben.team.file.as_mut().unwrap().standing = Standing::Closed;
    at_ben.save(&ben);
    std::fs::write(&path, backup).unwrap();
    let mut again = at_ben.start();
    let file = again.team.file.as_ref().unwrap();
    assert!(file.me().is_none() && file.state.person_of(&file.member).is_some() && again.workspace.servers.len() == 1);
    again.login = ben.login;
    look(&mut again);
    assert!(again.team.file.as_ref().unwrap().me().is_some(), "he is in again");
    look(&mut again);
    look(&mut anna);
    for ws in [&anna, &again] {
        assert_eq!(ws.workspace.servers.len(), 2);
    }
}

/// The name and the rule for guests that he had set in the empty workspace went to everybody.
#[test]
fn whoever_joins_brings_no_name_and_no_rules_along() {
    let (at_anna, at_ben, folder) = (Desk::new("team-anna"), Desk::new("team-ben"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    anna.workspace.set_role("ben@example.org", Role::Admin).unwrap();
    let ben = id(&anna, "ben");
    act(&mut anna, TeamAct::Invite(ben));
    let was = team::shared(&anna.workspace);
    let mut ben = at_ben.start();
    press(&mut ben, Act::Login(LoginAct::Create));
    ben.workspace.name = "Mine".to_string();
    ben.workspace.groups.guest_membership_goes_up = false;
    says_yes(&mut ben, &message(&anna));
    assert_eq!((ben.team.problem.clone(), ben.workspace.name.as_str()), (None, ""));
    look(&mut anna);
    let one = anna.team.arrivals.first().cloned().unwrap();
    act(&mut anna, TeamAct::LetIn { person: one.person, member: one.member });
    look(&mut ben);
    look(&mut ben);
    look(&mut anna);
    assert_eq!(ben.actor_role(), Some(Role::Admin));
    let is = team::shared(&anna.workspace);
    for kind in [Kind::About, Kind::GroupRules] {
        let key = (kind, String::new());
        assert_eq!(is.get(&key), was.get(&key));
    }
}

/// The names of secrets, agents, networks and pages are something, too: the list of the others would take their place.
#[test]
fn a_computer_with_something_of_its_own_does_not_join() {
    let desk = Desk::new("team-own");
    let mut ws = desk.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.workspace.runners.secrets.push(azworkspace_core::runners::SecretRef { id: "sec-1".to_string(), name: "DEPLOY".to_string() });
    act(&mut ws, TeamAct::OpenJoin);
    assert_eq!((ws.notice.clone(), ws.flows.shown()), (Some(Words::new("azworkspace-team-not-empty")), None));
    assert!(ws.team.file.is_none());
}
