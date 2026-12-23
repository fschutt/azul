use super::*;
use crate::{
    admin_model::NewServer,
    groups::GroupKind,
    networks::NetworkKind,
    pages::PagesCtx,
};

const AT: u64 = 1_800_000_000;
const ANNA: &str = "a1";
const BEN: &str = "b2";
const CARLA: &str = "c3";
const DORA: &str = "d4";

/// What stands for the log: the members who signed the lines, and the lines.
#[derive(Default)]
struct Log(Vec<(String, String)>);

impl Log {
    fn write(&mut self, member: &str, changes: &[Change]) {
        for line in lines(changes).unwrap() {
            self.0.push((member.to_string(), line));
        }
    }

    /// The state for a computer that knew `team` and reads what came since.
    fn read(&self, mut team: Team) -> Team {
        for (at, (member, text)) in self.0.iter().enumerate().skip(team.read as usize) {
            team.take(&Said { number: at as u64 + 1, member, at: AT, text });
        }
        team
    }
}

fn workspace() -> Workspace {
    let limits = Limits::default();
    let mut workspace = Workspace { name: "Example".to_string(), ..Workspace::default() };
    workspace.add_domain("example.org", &limits).unwrap();
    for (name, role, member) in [("anna", Role::Owner, Some(ANNA)), ("ben", Role::Admin, Some(BEN)), ("carla", Role::Member, Some(CARLA)), ("dora", Role::Guest, Some(DORA)), ("emil", Role::Member, None)] {
        workspace.add_person(name, name, "example.org", role, &limits).unwrap();
        workspace.people.last_mut().unwrap().member = member.map(str::to_string);
    }
    let new = NewServer { name: "web".to_string(), host: "192.0.2.1".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages, ServerRole::Runner] };
    let server = workspace.add_server(new, &limits).unwrap().id;
    crate::networks::networks_test::install(&mut workspace, &server, crate::installs::Program::Azproxy);
    let c = PagesCtx { actor: "anna@example.org", today: 1, limits: &limits };
    let network = workspace.add_network(&c, "main", NetworkKind::Pages).unwrap().id;
    workspace.set_network_member(&c, &network, &server, true).unwrap();
    let c = GroupCtx { actor: "anna@example.org", today: day_of(AT), limits: &limits };
    let team = workspace.create_group(&c, "Sales", GroupKind::Team, None).unwrap().id;
    workspace.add_member(&c, &team, "carla@example.org", GroupRole::Admin, None).unwrap();
    workspace.runners.secrets.push(SecretRef { id: "sec-1".to_string(), name: "DEPLOY".to_string() });
    workspace.runners.settings.push(RunnerSetting::new(&server));
    workspace
}

/// The workspace of Anna, who shared it: its state in the log, and the state that everybody read.
fn shared_by_anna() -> (Workspace, Log, Team) {
    let workspace = workspace();
    let mut log = Log::default();
    log.write(ANNA, &Team::new(ANNA).changes(&workspace));
    let team = log.read(Team::new(ANNA));
    assert!(team.refused.is_empty(), "{:?}", team.refused);
    (workspace, log, team)
}

fn set(team: &Team, kind: Kind, id: &str, change: impl FnOnce(&mut Value)) -> Change {
    let mut value = team.entry(kind, id).map_or(Value::Null, |held| held.value.clone());
    change(&mut value);
    Change { kind, id: id.to_string(), value: Some(value) }
}

fn gone(kind: Kind, id: &str) -> Change {
    Change { kind, id: id.to_string(), value: None }
}

/// Whether the line of `member` counts.
fn counts(team: &Team, member: &str, changes: &[Change]) -> Result<Team, String> {
    let mut after = team.clone();
    let text = lines(changes).unwrap().remove(0);
    after.take(&Said { number: team.read + 1, member, at: AT, text: &text });
    match after.refused.last().filter(|refused| refused.line == after.read) {
        None => Ok(after),
        Some(refused) => {
            assert_eq!(after.entries, team.entries, "nothing of the line stays");
            Err(refused.why.key.clone())
        }
    }
}

#[test]
fn a_workspace_that_is_shared_comes_out_on_another_computer_without_what_only_one_knows() {
    let (mut anna, _, team) = shared_by_anna();
    anna.servers[0].key = Some(crate::ssh_keys::KeyRef { label: "web".to_string(), path: "/home/anna/.ssh/id".to_string(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: false });
    let mut ben = Workspace::default();
    let merged = Team::new(ANNA).merge(&team, &mut ben);
    assert!(merged.changed && merged.overtaken.is_empty());
    assert_eq!(shared(&ben), shared(&anna));
    assert!(ben.servers[0].key.is_none() && ben.servers[0].host_key.is_none(), "the key of a login never travels, and the person here confirms the host key");
    assert!(team.changes(&ben).is_empty() && team.changes(&anna).is_empty());
    let text = serde_json::to_string(&team).unwrap();
    assert!(!text.contains("/home/anna"));
    assert_eq!(serde_json::from_str::<Team>(&text).unwrap(), team, "it is kept in a file");
}

#[test]
fn nobody_gives_or_takes_a_role_above_the_own_one() {
    let (_, _, team) = shared_by_anna();
    let role = |address: &str, role: &str| set(&team, Kind::Person, address, |value| value["role"] = role.into());
    let no = Err("azworkspace-not-allowed".to_string());
    assert!(counts(&team, ANNA, &[role("ben@example.org", "Owner")]).is_ok());
    assert!(counts(&team, BEN, &[role("carla@example.org", "Admin")]).is_ok(), "an administrator names one");
    for (who, change) in [
        (BEN, role("ben@example.org", "Owner")),
        (BEN, role("carla@example.org", "Owner")),
        (BEN, role("anna@example.org", "Member")),
        (BEN, gone(Kind::Person, "anna@example.org")),
        (CARLA, role("carla@example.org", "Admin")),
        (CARLA, gone(Kind::Person, "emil@example.org")),
        (CARLA, role("emil@example.org", "Guest")),
        (DORA, role("dora@example.org", "Member")),
    ] {
        assert_eq!(counts(&team, who, &[change.clone()]).map(|_| ()), no.clone(), "{who} {change:?}");
    }
    assert_eq!(counts(&team, "nobody", &[role("carla@example.org", "Admin")]).map(|_| ()), Err("azworkspace-team-nobody".to_string()));
}

#[test]
fn an_administrator_does_not_become_an_owner_by_taking_the_place_of_one() {
    let (_, _, team) = shared_by_anna();
    let member = |address: &str, member: &str| set(&team, Kind::Person, address, |value| value["member"] = member.into());
    // his own member id at her entry
    let both = [set(&team, Kind::Person, "ben@example.org", |value| drop(value.as_object_mut().unwrap().remove("member"))), member("anna@example.org", BEN)];
    assert!(counts(&team, BEN, &both).is_err());
    assert_eq!(counts(&team, BEN, &[member("emil@example.org", ANNA)]).map(|_| ()), Err("azworkspace-team-member-twice".to_string()));
    // Emil comes in: an administrator writes his member id
    assert!(counts(&team, BEN, &[member("emil@example.org", "e5")]).is_ok());
    // a second owner who has not come in yet is no free place for a member of his own
    let two = counts(&team, ANNA, &[set(&team, Kind::Person, "emil@example.org", |value| value["role"] = "Owner".into())]).unwrap();
    assert!(counts(&two, BEN, &[member("emil@example.org", "b9")]).is_err());
    assert!(counts(&two, ANNA, &[member("emil@example.org", "e5")]).is_ok());
}

#[test]
fn the_last_owner_stays_and_the_founder_is_one_until_the_list_says_who() {
    let (_, _, team) = shared_by_anna();
    let last = Err("azworkspace-model-last-owner".to_string());
    assert_eq!(counts(&team, ANNA, &[gone(Kind::Person, "anna@example.org")]).map(|_| ()), last.clone());
    assert_eq!(counts(&team, ANNA, &[set(&team, Kind::Person, "anna@example.org", |value| value["role"] = "Admin".into())]).map(|_| ()), last);
    let two = counts(&team, ANNA, &[set(&team, Kind::Person, "ben@example.org", |value| value["role"] = "Owner".into())]).unwrap();
    let left = counts(&two, BEN, &[gone(Kind::Person, "anna@example.org")]).unwrap();
    assert_eq!((left.person_of(ANNA), left.person_of(BEN)), (None, Some(("ben@example.org".to_string(), Role::Owner))), "the founder is nobody any more");
    // before anybody is in the list
    let empty = Team::new(ANNA);
    assert_eq!((empty.person_of(ANNA), empty.person_of(BEN)), (Some((String::new(), Role::Owner)), None));
    assert!(counts(&empty, BEN, &[Change { kind: Kind::About, id: String::new(), value: Some("Mine".into()) }]).is_err());
}

/// Who joined says which account is the own one, and nothing else.
#[test]
fn a_member_writes_the_own_account_and_nothing_more_of_the_list() {
    let (_, _, team) = shared_by_anna();
    let own = set(&team, Kind::Person, "carla@example.org", |value| value["account"] = "carla-key".into());
    assert!(counts(&team, CARLA, &[own.clone()]).is_ok());
    assert!(counts(&team, DORA, &[own.clone()]).is_err());
    assert!(counts(&team, BEN, &[own.clone()]).is_err() && counts(&team, ANNA, &[own]).is_err(), "nobody says it for her");
    let more = set(&team, Kind::Person, "carla@example.org", |value| (value["account"], value["name"]) = ("carla-key".into(), "The boss".into()));
    assert!(counts(&team, CARLA, &[more]).is_err());
}

#[test]
fn servers_pages_runners_and_secrets_are_for_administrators() {
    let (_, _, team) = shared_by_anna();
    let address = set(&team, Kind::Server, "srv-1", |value| value["host"] = "203.0.113.66".into());
    let sees = set(&team, Kind::Runner, "srv-1", |value| value["sees"] = serde_json::json!(["sec-1"]));
    let name = Change { kind: Kind::About, id: String::new(), value: Some("Other".into()) };
    for change in [address, sees, name, gone(Kind::Server, "srv-1"), gone(Kind::Secret, "sec-1"), gone(Kind::Network, "net-1")] {
        if team.entry(change.kind, &change.id).is_none() {
            panic!("{change:?} is about nothing: {:?}", team.entries.keys().collect::<Vec<_>>());
        }
        assert!(counts(&team, BEN, &[change.clone()]).is_ok(), "{change:?}");
        for who in [CARLA, DORA] {
            assert_eq!(counts(&team, who, &[change.clone()]).map(|_| ()), Err("azworkspace-not-allowed".to_string()), "{change:?}");
        }
    }
    // what is no server is refused from everybody, and the name of the workspace does not go
    assert!(counts(&team, ANNA, &[Change { kind: Kind::Server, id: "srv-9".to_string(), value: Some("x".into()) }]).is_err());
    assert!(counts(&team, ANNA, &[gone(Kind::About, "")]).is_err());
    assert!(counts(&team, ANNA, &[Change { kind: Kind::Runner, id: "srv-9".to_string(), value: team.entry(Kind::Runner, "srv-1").map(|held| held.value.clone()) }]).is_err(), "an entry about another one");
}

#[test]
fn a_group_is_changed_by_its_admins_and_by_nobody_else() {
    let (workspace, _, team) = shared_by_anna();
    let sales = workspace.groups.groups.iter().find(|group| group.name == "Sales").unwrap().id.clone();
    let day = day_of(AT);
    let member = |person: &str, role: GroupRole| {
        let one = Membership { group: sales.clone(), person: person.to_string(), role, added_by: "carla@example.org".to_string(), added_on: day, expires_on: None };
        Change { kind: Kind::Membership, id: format!("{sales}|{person}"), value: Some(value_of(&one)) }
    };
    let rename = set(&team, Kind::Group, &sales, |value| value["name"] = "Sales and more".into());
    // Carla is an admin of the group: she lets people in, and names no admin.
    assert!(counts(&team, CARLA, &[member("emil@example.org", GroupRole::Member), rename.clone()]).is_ok());
    assert!(counts(&team, CARLA, &[member("emil@example.org", GroupRole::Admin)]).is_err());
    assert!(counts(&team, CARLA, &[gone(Kind::Group, &sales)]).is_err());
    assert!(counts(&team, CARLA, &[Change { kind: Kind::GroupRules, id: String::new(), value: team.entry(Kind::GroupRules, "").map(|held| held.value.clone()) }]).is_err());
    let other = Change { kind: Kind::Membership, id: "grp-9|carla@example.org".to_string(), value: member("carla@example.org", GroupRole::Owner).value };
    assert!(counts(&team, ANNA, &[other]).is_err(), "an entry about another group than its id");
    assert!(counts(&team, DORA, &[member("dora@example.org", GroupRole::Member)]).is_err());
    assert!(counts(&team, BEN, &[member("emil@example.org", GroupRole::Owner), rename]).is_ok());
}

/// One change that may not be made, among others that may.
#[test]
fn a_line_counts_whole_or_not_at_all() {
    let (_, _, team) = shared_by_anna();
    let good = set(&team, Kind::Server, "srv-1", |value| value["name"] = "Website".into());
    let bad = set(&team, Kind::Person, "ben@example.org", |value| value["role"] = "Owner".into());
    assert!(counts(&team, BEN, &[good, bad]).is_err());
    for text in ["hello", "{\"v\":2,\"changes\":[]}", "{\"v\":1,\"changes\":[{\"kind\":\"moon\",\"id\":\"1\"}]}", "{\"v\":1}"] {
        let mut after = team.clone();
        after.take(&Said { number: team.read + 1, member: ANNA, at: AT, text });
        assert_eq!((after.refused.len(), after.read), (1, team.read + 1), "{text}");
    }
    let mut after = team.clone();
    after.take(&Said { number: team.read + 1, member: BEN, at: AT, text: "" });
    assert!(after.refused.is_empty(), "a line that only says that somebody was here");
}

/// A change that did not count goes back on the computer that made it, and nothing else does.
#[test]
fn what_did_not_count_is_undone() {
    let (_, _, team) = shared_by_anna();
    let mut carla = Workspace::default();
    Team::new(ANNA).merge(&team, &mut carla);
    let before = carla.clone();
    carla.set_role("carla@example.org", Role::Owner).unwrap();
    carla.name = "Mine".to_string();
    assert!(!team.agrees(Kind::Person, "carla@example.org", &carla) && team.agrees(Kind::Person, "ben@example.org", &carla));
    let keys: Vec<Key> = team.changes(&carla).into_iter().map(|change| (change.kind, change.id)).collect();
    team.undo(&keys, &mut carla);
    assert_eq!(shared(&carla), shared(&before));
    assert!(team.agrees(Kind::Runner, "srv-1", &carla) && team.agrees(Kind::Runner, "srv-9", &carla), "what neither has is the same");
}

#[test]
fn who_added_somebody_stays_when_others_change_the_entry() {
    let (_, _, team) = shared_by_anna();
    let after = counts(&team, BEN, &[set(&team, Kind::Person, "carla@example.org", |value| value["name"] = "Carla".into())]).unwrap();
    let held = after.entry(Kind::Person, "carla@example.org").unwrap();
    assert_eq!((held.by.as_str(), held.added_by.as_str(), held.added_at), (BEN, ANNA, AT));
}

#[test]
fn two_computers_give_their_things_other_numbers() {
    let (mut anna, limits) = (workspace(), Limits::default());
    let mut ben = anna.clone();
    own_numbers(&mut anna, 7);
    own_numbers(&mut ben, 9_000);
    let new = || NewServer { name: "db".to_string(), host: "192.0.2.9".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
    let ids = [anna.add_server(new(), &limits).unwrap().id, ben.add_server(new(), &limits).unwrap().id];
    assert_ne!(ids[0], ids[1]);
    own_numbers(&mut anna, 0);
    assert!(anna.counter > (1 << 20) + 7, "a number never goes back");
}

/// Two people change things at the same time, each on the own computer.
#[test]
fn what_two_people_change_at_once_comes_together_and_the_first_line_of_two_holds() {
    let (mut anna, mut log, base) = shared_by_anna();
    let mut ben = Workspace::default();
    Team::new(ANNA).merge(&base, &mut ben);
    anna.servers[0].name = "Website".to_string();
    anna.name = "Example Ltd".to_string();
    ben.servers[0].name = "Pages".to_string();
    ben.people.retain(|person| person.local_part != "emil");
    log.write(ANNA, &base.changes(&anna));
    // Ben reads before he writes, and says only what still stands.
    let newer = log.read(base.clone());
    let merged = base.merge(&newer, &mut ben);
    assert_eq!(merged.overtaken, [(Kind::Server, "srv-1".to_string())]);
    log.write(BEN, &newer.changes(&ben));
    let last = log.read(newer);
    assert!(last.refused.is_empty() && last.changes(&ben).is_empty());
    let merged = base.merge(&last, &mut anna);
    assert!(merged.changed);
    assert_eq!(shared(&anna), shared(&ben));
    assert_eq!((anna.servers[0].name.as_str(), anna.name.as_str(), anna.people.len()), ("Website", "Example Ltd", 4));
}

/// The keys of this computer go to a new address only after the person here confirmed the server.
#[test]
fn a_server_with_another_address_is_asked_about_and_loses_what_was_confirmed() {
    let (mut anna, mut log, base) = shared_by_anna();
    anna.servers[0].host_key = Some("SHA256:old".to_string());
    log.write(BEN, &[set(&base, Kind::Server, "srv-1", |value| value["host"] = "203.0.113.66".into())]);
    let newer = log.read(base.clone());
    let merged = base.merge(&newer, &mut anna);
    assert_eq!(merged.asks, ["srv-1"]);
    assert_eq!((anna.servers[0].host.as_str(), &anna.servers[0].host_key), ("203.0.113.66", &None));
    // another name asks nothing
    let mut log = Log::default();
    log.write(BEN, &[set(&newer, Kind::Server, "srv-1", |value| value["name"] = "Web".into())]);
    let mut named = newer.clone();
    named.take(&Said { number: named.read + 1, member: BEN, at: AT, text: &log.0[0].1 });
    assert!(newer.merge(&named, &mut anna).asks.is_empty());
    assert_eq!(anna.servers[0].name, "Web");
}

#[test]
fn many_changes_are_several_lines_that_each_hold() {
    let limits = Limits::default();
    let mut workspace = workspace();
    let c = GroupCtx { actor: "anna@example.org", today: 1, limits: &limits };
    for n in 0..150 {
        let group = workspace.create_group(&c, &format!("{n} {}", "x".repeat(40)), GroupKind::Team, None).unwrap().id;
        workspace.add_member(&c, &group, "carla@example.org", GroupRole::Member, None).unwrap();
    }
    let changes = Team::new(ANNA).changes(&workspace);
    let texts = lines(&changes).unwrap();
    assert!(texts.len() > 1 && texts.iter().all(|line| line.len() <= LINE_BYTES + 100), "{}", texts.len());
    let mut log = Log::default();
    log.write(ANNA, &changes);
    let team = log.read(Team::new(ANNA));
    assert!(team.refused.is_empty() && team.changes(&workspace).is_empty(), "{:?}", team.refused);
    // and all of it goes again
    log.write(ANNA, &team.changes(&Workspace { people: workspace.people.clone(), groups: Groups::default(), ..Workspace::default() }));
    let team = log.read(team);
    assert!(team.refused.is_empty(), "{:?}", team.refused);
    let huge = Change { kind: Kind::About, id: String::new(), value: Some("x".repeat(LINE_BYTES).into()) };
    assert_eq!(lines(&[huge]).unwrap_err().key, "azworkspace-team-too-big");
}
