//! Two and three people with a computer each, and a folder that all of them can write.

use std::sync::Arc;

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::{
    admin_model::{NewServer, ServerRole},
    limits::Limits,
    team::Kind,
    team_file,
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce as press_one, Act},
    ws_e2e::press,
    ws_login::LoginAct,
};

struct Desk {
    keys: Arc<MemoryKeyring>,
    dir: TempDir,
}

impl Desk {
    fn new(name: &str) -> Desk {
        Desk { keys: Arc::new(MemoryKeyring::new()), dir: TempDir::new(name) }
    }

    fn start(&self) -> Ws {
        let mut services = Services::sample();
        services.sample_dns = None;
        services.keyring = self.keys.clone();
        Ws::open(self.dir.path().to_path_buf(), services)
    }

    /// Writes both files, as the window does after each answer.
    fn save(&self, ws: &Ws) {
        azworkspace_core::admin_model::save(self.dir.path(), &ws.workspace, &Limits::default()).unwrap();
        if let Some(file) = &ws.team.file {
            team_file::save(self.dir.path(), file).unwrap();
        }
    }
}

fn act(ws: &mut Ws, act: TeamAct) {
    press(ws, Act::Team(act));
}

fn look(ws: &mut Ws) {
    act(ws, TeamAct::Look);
    assert_eq!(ws.team.problem, None);
}

/// Anna, who made the workspace, with a server; and she shared it in `folder`.
fn anna(desk: &Desk, folder: &TempDir) -> Ws {
    let limits = Limits::default();
    let mut ws = desk.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.workspace.add_domain("example.org", &limits).unwrap();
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
    assert_eq!((ws.actor(), ws.actor_role()), ("anna@example.org".to_string(), Some(Role::Owner)));
    ws
}

/// Ben joins with a code of Anna's, and she lets him in.
fn ben(desk: &Desk, folder: &TempDir, anna: &mut Ws) -> Ws {
    act(anna, TeamAct::Invite("ben@example.org".to_string()));
    let (address, code) = anna.team.code.clone().unwrap();
    assert_eq!((address.as_str(), &anna.sheet), ("ben@example.org", &Sheet::Team(TeamSheet::Code)));
    let mut ws = desk.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    act(&mut ws, TeamAct::OpenJoin);
    ws.drafts.team_folder = folder.path().display().to_string();
    ws.drafts.team_code = code.to_string();
    act(&mut ws, TeamAct::Join);
    assert_eq!(ws.team.problem, None);
    assert!(ws.waits_for_the_team() && ws.is_stranger() && ws.actor_role().is_none());
    look(&mut ws);
    assert!(ws.is_stranger() && ws.workspace.servers.is_empty(), "nobody let him in yet");
    look(anna);
    let one = anna.team.arrivals.first().cloned().unwrap();
    assert_eq!((one.address.as_str(), Some(&one.member)), ("ben@example.org", ws.team.file.as_ref().map(|file| &file.member)));
    act(anna, TeamAct::LetIn { address: one.address, member: one.member });
    look(&mut ws);
    look(&mut ws);
    assert_eq!((ws.actor(), ws.actor_role(), ws.is_stranger()), ("ben@example.org".to_string(), Some(Role::Member), false));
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
    assert_eq!((again.actor(), again.workspace.servers.len()), ("ben@example.org".to_string(), 1));
    // new things of two computers have other names
    let new = || NewServer { name: "db".to_string(), host: "192.0.2.9".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
    let ids = [&mut anna, &mut ben].map(|ws| ws.workspace.add_server(new(), &Limits::default()).unwrap().id);
    assert_ne!(ids[0], ids[1]);
    look(&mut anna);
    look(&mut ben);
    look(&mut anna);
    assert_eq!((anna.workspace.servers.len(), ben.workspace.servers.len()), (3, 3));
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
    let mut value = file.state.entry(Kind::Person, "ben@example.org").unwrap().value.clone();
    value["role"] = "Owner".into();
    let change = Change { kind: Kind::Person, id: "ben@example.org".to_string(), value: Some(value) };
    let space = ben.team.service.clone().unwrap().space(team::SPACE, false).unwrap();
    for line in team::lines(&[change]).unwrap() {
        space.log(team::LOG).unwrap().append(&line).unwrap();
    }
    look(&mut anna);
    let file = anna.team.file.as_ref().unwrap();
    assert_eq!(file.state.person_of(&ben.team.file.as_ref().unwrap().member), Some(("ben@example.org".to_string(), Role::Member)));
    assert_eq!(anna.workspace.people[1].role, Role::Member);
    assert!(!file.state.refused.is_empty());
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
    act(&mut ben, TeamAct::Look);
    assert!(ben.is_stranger() && ben.actor_role().is_none(), "{:?}", ben.team.problem);
    assert_eq!(ben.stranger_words().key, "azworkspace-team-ended");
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
    assert_eq!(anna.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-team-moved"));
}

/// Another computer of Anna: she is the same person there, and nobody has to let her in.
#[test]
fn a_second_computer_of_the_same_person() {
    let (at_anna, laptop, folder) = (Desk::new("team-anna"), Desk::new("team-laptop"), TempDir::new("team-folder"));
    let mut anna = anna(&at_anna, &folder);
    act(&mut anna, TeamAct::AddComputer);
    let (address, code) = anna.team.code.clone().unwrap();
    assert!(address.is_empty());
    let mut ws = laptop.start();
    press(&mut ws, Act::Login(LoginAct::Create));
    act(&mut ws, TeamAct::OpenJoin);
    ws.drafts.team_folder = folder.path().display().to_string();
    ws.drafts.team_code = code.to_string();
    act(&mut ws, TeamAct::Join);
    assert_eq!((ws.actor(), ws.actor_role(), ws.workspace.servers.len()), ("anna@example.org".to_string(), Some(Role::Owner), 1));
    look(&mut anna);
    let other = anna.team.computers.iter().find(|computer| !computer.own).unwrap().id.clone();
    assert_eq!(anna.team.computers.len(), 2);
    act(&mut anna, TeamAct::RemoveComputer(other));
    act(&mut ws, TeamAct::Look);
    assert!(ws.is_stranger());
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
    assert_eq!(ws.team.problem.as_ref().map(|words| words.key.as_str()), Some("azworkspace-team-yourself-first"));
    // the file of a shared one that cannot be read: nobody decides alone then
    std::fs::write(desk.dir.path().join(team_file::FILE), "{").unwrap();
    let ws = desk.start();
    assert_eq!(ws.unreadable.as_ref().map(|words| words.key.as_str()), Some("azworkspace-team-not-read"));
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
