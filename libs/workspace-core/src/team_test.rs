use super::*;
use crate::{
    admin_model::{Lock, NewServer},
    groups::GroupKind,
    networks::NetworkKind,
    pages::PagesCtx,
    server_orders::Known,
};

const AT: u64 = 1_800_000_000;
const ANNA: &str = "a1";
const BEN: &str = "b2";
const CARLA: &str = "c3";
const DORA: &str = "d4";

/// The ids of the people of [`workspace`], the ones without a member too.
const ANNA_ID: &str = "person-2";
const BEN_ID: &str = "person-3";
const CARLA_ID: &str = "person-4";
const DORA_ID: &str = "person-5";
const EMIL_ID: &str = "person-6";
const NOBODY_ID: &str = "person-99";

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
    let new = NewServer { name: "web".to_string(), host: "192.0.2.1".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages, ServerRole::Runner] };
    let server = workspace.add_server(new, &limits).unwrap().id;
    for (name, role, member) in [("anna", Role::Owner, Some(ANNA)), ("ben", Role::Admin, Some(BEN)), ("carla", Role::Member, Some(CARLA)), ("dora", Role::Guest, Some(DORA)), ("emil", Role::Member, None)] {
        workspace.add_person_with_mail(name, name, "example.org", role, &limits).unwrap();
        workspace.people.last_mut().unwrap().member = member.map(str::to_string);
    }
    assert_eq!(workspace.people.iter().map(|person| person.id.as_str()).collect::<Vec<_>>(), [ANNA_ID, BEN_ID, CARLA_ID, DORA_ID, EMIL_ID]);
    crate::networks::networks_test::install(&mut workspace, &server, crate::installs::Program::Azproxy);
    let c = PagesCtx { actor: ANNA_ID, today: 1, limits: &limits };
    let network = workspace.add_network(&c, "main", NetworkKind::Pages).unwrap().id;
    workspace.set_network_member(&c, &network, &server, true).unwrap();
    let c = GroupCtx { actor: ANNA_ID, today: day_of(AT), limits: &limits };
    let team = workspace.create_group(&c, "Sales", GroupKind::Team, None).unwrap().id;
    workspace.add_member(&c, &team, CARLA_ID, GroupRole::Admin, None).unwrap();
    workspace.runners.secrets.push(SecretRef { id: "sec-1".to_string(), name: "DEPLOY".to_string() });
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
    counts_at(team, member, AT, changes)
}

/// The same of a line that was written at the time `at`.
fn counts_at(team: &Team, member: &str, at: u64, changes: &[Change]) -> Result<Team, String> {
    let mut after = team.clone();
    let text = lines(changes).unwrap().remove(0);
    after.take(&Said { number: team.read + 1, member, at, text: &text });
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
    let merged = Team::new(ANNA).merge(&team, &[], &mut ben);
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
    assert!(counts(&team, ANNA, &[role(BEN_ID, "Owner")]).is_ok());
    assert!(counts(&team, BEN, &[role(CARLA_ID, "Admin")]).is_ok(), "an administrator names one");
    for (who, change) in [
        (BEN, role(BEN_ID, "Owner")),
        (BEN, role(CARLA_ID, "Owner")),
        (BEN, role(ANNA_ID, "Member")),
        (BEN, gone(Kind::Person, ANNA_ID)),
        (CARLA, role(CARLA_ID, "Admin")),
        (CARLA, gone(Kind::Person, EMIL_ID)),
        (CARLA, role(EMIL_ID, "Guest")),
        (DORA, role(DORA_ID, "Member")),
    ] {
        assert_eq!(counts(&team, who, &[change.clone()]).map(|_| ()), no.clone(), "{who} {change:?}");
    }
    assert_eq!(counts(&team, "nobody", &[role(CARLA_ID, "Admin")]).map(|_| ()), Err("azworkspace-team-nobody".to_string()));
}

#[test]
fn an_administrator_does_not_become_an_owner_by_taking_the_place_of_one() {
    let (_, _, team) = shared_by_anna();
    let member = |address: &str, member: &str| set(&team, Kind::Person, address, |value| value["member"] = member.into());
    // his own member id at her entry
    let both = [set(&team, Kind::Person, BEN_ID, |value| drop(value.as_object_mut().unwrap().remove("member"))), member(ANNA_ID, BEN)];
    assert!(counts(&team, BEN, &both).is_err());
    assert_eq!(counts(&team, BEN, &[member(EMIL_ID, ANNA)]).map(|_| ()), Err("azworkspace-team-member-twice".to_string()));
    // Emil comes in: an administrator writes his member id
    assert!(counts(&team, BEN, &[member(EMIL_ID, "e5")]).is_ok());
    // a second owner who has not come in yet is no free place for a member of his own
    let two = counts(&team, ANNA, &[set(&team, Kind::Person, EMIL_ID, |value| value["role"] = "Owner".into())]).unwrap();
    assert!(counts(&two, BEN, &[member(EMIL_ID, "b9")]).is_err());
    assert!(counts(&two, ANNA, &[member(EMIL_ID, "e5")]).is_ok());
}

#[test]
fn the_last_owner_stays_and_the_founder_is_one_until_the_list_says_who() {
    let (_, _, team) = shared_by_anna();
    let last = Err("azworkspace-model-last-owner".to_string());
    assert_eq!(counts(&team, ANNA, &[gone(Kind::Person, ANNA_ID)]).map(|_| ()), last.clone());
    assert_eq!(counts(&team, ANNA, &[set(&team, Kind::Person, ANNA_ID, |value| value["role"] = "Admin".into())]).map(|_| ()), last);
    let two = counts(&team, ANNA, &[set(&team, Kind::Person, BEN_ID, |value| value["role"] = "Owner".into())]).unwrap();
    // Ben asked for it, and two days are over
    let asked = counts(&two, BEN, &[asks(&two, ANNA_ID)]).unwrap();
    let left = counts_at(&asked, BEN, AT + OWNER_WAIT_SECS, &[gone(Kind::Person, ANNA_ID)]).unwrap();
    assert_eq!((left.person_of(ANNA), left.person_of(BEN)), (None, Some((BEN_ID.to_string(), Role::Owner))), "the founder is nobody any more");
    // before anybody is in the list
    let empty = Team::new(ANNA);
    assert_eq!((empty.person_of(ANNA), empty.person_of(BEN)), (Some((String::new(), Role::Owner)), None));
    assert!(counts(&empty, BEN, &[Change { kind: Kind::About, id: String::new(), value: Some("Mine".into()) }]).is_err());
}

/// The change that asks an owner to go. The time that it says is not the one that counts.
fn asks(team: &Team, person: &str) -> Change {
    set(team, Kind::Person, person, |value| value["leaves_at"] = 1.into())
}

/// Two owners: neither throws the other one out, or makes less of him, on the same day.
#[test]
fn an_owner_goes_two_days_after_another_one_asked() {
    let (_, _, team) = shared_by_anna();
    let team = counts(&team, ANNA, &[set(&team, Kind::Person, BEN_ID, |value| value["role"] = "Owner".into())]).unwrap();
    let less = |team: &Team| set(team, Kind::Person, BEN_ID, |value| { value["role"] = "Member".into(); drop(value.as_object_mut().unwrap().remove("leaves_at")); });
    let waits = Err("azworkspace-owner-waits".to_string());
    for change in [gone(Kind::Person, BEN_ID), less(&team)] {
        assert_eq!(counts(&team, ANNA, &[change.clone()]).map(|_| ()), waits, "nobody asked: {change:?}");
        assert_eq!(counts_at(&team, ANNA, AT + 9 * OWNER_WAIT_SECS, &[asks(&team, BEN_ID), change]).map(|_| ()), waits, "both in one line");
    }
    let asked = counts(&team, ANNA, &[asks(&team, BEN_ID)]).unwrap();
    assert_eq!(asked.person(BEN_ID).unwrap().leaves_at, Some(AT + OWNER_WAIT_SECS), "from the time of the line");
    let again = counts_at(&asked, ANNA, AT + 100, &[set(&asked, Kind::Person, BEN_ID, |value| value["leaves_at"] = 2.into())]).unwrap();
    assert_eq!(again.person(BEN_ID).unwrap().leaves_at, Some(AT + OWNER_WAIT_SECS), "whoever asks twice changes nothing");
    for change in [gone(Kind::Person, BEN_ID), less(&asked)] {
        assert_eq!(counts_at(&asked, ANNA, AT + OWNER_WAIT_SECS - 1, &[change.clone()]).map(|_| ()), waits, "{change:?}");
        assert!(counts_at(&asked, ANNA, AT + OWNER_WAIT_SECS, &[change.clone()]).is_ok(), "{change:?}");
    }
    assert!(asked.has_to_wait(BEN_ID, ANNA, AT + OWNER_WAIT_SECS - 1) && !asked.has_to_wait(BEN_ID, ANNA, AT + OWNER_WAIT_SECS));
    // he goes by himself whenever he wants
    assert!(counts(&team, BEN, &[gone(Kind::Person, BEN_ID)]).is_ok());
}

/// Ben says no, and Anna has to ask anew.
#[test]
fn an_owner_who_says_no_stays() {
    let (_, _, team) = shared_by_anna();
    let team = counts(&team, ANNA, &[set(&team, Kind::Person, BEN_ID, |value| value["role"] = "Owner".into())]).unwrap();
    let asked = counts(&team, ANNA, &[asks(&team, BEN_ID)]).unwrap();
    let no = |value: &mut Value| drop(value.as_object_mut().unwrap().remove("leaves_at"));
    let stays = counts_at(&asked, BEN, AT + 47 * 3600, &[set(&asked, Kind::Person, BEN_ID, no)]).unwrap();
    let late = AT + 2 * OWNER_WAIT_SECS;
    assert_eq!(counts_at(&stays, ANNA, late, &[gone(Kind::Person, BEN_ID)]).map(|_| ()), Err("azworkspace-owner-waits".to_string()));
    let anew = counts_at(&stays, ANNA, late, &[asks(&stays, BEN_ID)]).unwrap();
    assert_eq!(anew.person(BEN_ID).unwrap().leaves_at, Some(late + OWNER_WAIT_SECS));
}

/// Only an owner asks, and only an owner who is in is asked: an administrator does not, and somebody who never came in needs no time to say no.
#[test]
fn only_owners_ask_an_owner_to_go() {
    let (_, _, team) = shared_by_anna();
    let no = Err("azworkspace-not-allowed".to_string());
    assert_eq!(counts(&team, BEN, &[asks(&team, ANNA_ID)]).map(|_| ()), no);
    assert!(counts(&team, ANNA, &[asks(&team, BEN_ID)]).is_err(), "Ben is no owner");
    let two = counts(&team, ANNA, &[set(&team, Kind::Person, EMIL_ID, |value| value["role"] = "Owner".into())]).unwrap();
    assert!(counts(&two, ANNA, &[asks(&two, EMIL_ID)]).is_err(), "nobody came in as Emil");
    assert!(counts(&two, ANNA, &[gone(Kind::Person, EMIL_ID)]).is_ok());
}

/// The workspace was shared as Anna, and belongs to Emil. Emil is an owner now and comes in; Anna's entry goes two days later, and not before.
#[test]
fn a_wrong_owner_is_replaced_and_leaves_after_48_hours() {
    let (mut anna, _, team) = shared_by_anna();
    anna.hand_over(ANNA_ID, EMIL_ID, AT).unwrap();
    let change = team.changes(&anna);
    assert_eq!(change.len(), 2, "one line with the two entries: {change:?}");
    let handed = counts(&team, ANNA, &change).unwrap();
    assert_eq!((handed.expected_role(EMIL_ID), handed.person(ANNA_ID).unwrap().leaves_at), (Some(Role::Owner), Some(AT + OWNER_WAIT_SECS)));
    // an administrator lets nobody in as an owner, so Anna does it
    let emil = |value: &mut Value| value["member"] = "e5".into();
    assert!(counts(&handed, BEN, &[set(&handed, Kind::Person, EMIL_ID, emil)]).is_err());
    let in_now = counts(&handed, ANNA, &[set(&handed, Kind::Person, EMIL_ID, emil)]).unwrap();
    assert_eq!(counts_at(&in_now, "e5", AT + OWNER_WAIT_SECS - 1, &[gone(Kind::Person, ANNA_ID)]).map(|_| ()), Err("azworkspace-owner-waits".to_string()));
    let right = counts_at(&in_now, "e5", AT + OWNER_WAIT_SECS, &[gone(Kind::Person, ANNA_ID)]).unwrap();
    assert_eq!((right.person_of(ANNA), right.person_of("e5")), (None, Some((EMIL_ID.to_string(), Role::Owner))));
    assert!(right.took_out(ANNA));
}

/// Who joined says which account is the own one, and nothing else.
#[test]
fn a_member_writes_the_own_account_and_nothing_more_of_the_list() {
    let (_, _, team) = shared_by_anna();
    let own = set(&team, Kind::Person, CARLA_ID, |value| value["account"] = "carla-key".into());
    assert!(counts(&team, CARLA, &[own.clone()]).is_ok());
    assert!(counts(&team, DORA, &[own.clone()]).is_err());
    for who in [BEN, ANNA] {
        let after = counts(&team, who, &[own.clone()]).unwrap();
        assert_eq!(after.entries.get(&(Kind::Person, own.id.clone())).unwrap().value, team.entry(Kind::Person, &own.id).unwrap().value, "nobody says it for her");
    }
    // nor does she say that she has the one of somebody else
    let said = counts(&team, CARLA, &[own]).unwrap();
    let same = set(&said, Kind::Person, BEN_ID, |value| value["account"] = "carla-key".into());
    assert_eq!(counts(&said, BEN, &[same]).map(|_| ()), Err("azworkspace-team-account-twice".to_string()));
    let more = set(&team, Kind::Person, CARLA_ID, |value| (value["account"], value["name"]) = ("carla-key".into(), "The boss".into()));
    assert!(counts(&team, CARLA, &[more]).is_err());
}

#[test]
fn servers_pages_and_secrets_are_for_administrators() {
    let (_, _, team) = shared_by_anna();
    let address = set(&team, Kind::Server, "srv-1", |value| value["host"] = "203.0.113.66".into());
    let renamed = set(&team, Kind::Secret, "sec-1", |value| value["name"] = "OTHER".into());
    let name = Change { kind: Kind::About, id: String::new(), value: Some("Other".into()) };
    for change in [address, renamed, name, gone(Kind::Server, "srv-1"), gone(Kind::Secret, "sec-1"), gone(Kind::Network, "net-1")] {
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
    assert!(counts(&team, ANNA, &[Change { kind: Kind::Secret, id: "sec-9".to_string(), value: team.entry(Kind::Secret, "sec-1").map(|held| held.value.clone()) }]).is_err(), "an entry about another one");
}

#[test]
fn a_group_is_changed_by_its_admins_and_by_nobody_else() {
    let (workspace, _, team) = shared_by_anna();
    let sales = workspace.groups.groups.iter().find(|group| group.name == "Sales").unwrap().id.clone();
    let day = day_of(AT);
    let member = |person: &str, role: GroupRole| {
        let one = Membership { group: sales.clone(), person: person.to_string(), role, added_by: CARLA_ID.to_string(), added_on: day, expires_on: None };
        Change { kind: Kind::Membership, id: format!("{sales}|{person}"), value: Some(value_of(&one)) }
    };
    let rename = set(&team, Kind::Group, &sales, |value| value["name"] = "Sales and more".into());
    // Carla is an admin of the group: she lets people in, and names no admin.
    assert!(counts(&team, CARLA, &[member(EMIL_ID, GroupRole::Member), rename.clone()]).is_ok());
    assert!(counts(&team, CARLA, &[member(EMIL_ID, GroupRole::Admin)]).is_err());
    assert!(counts(&team, CARLA, &[gone(Kind::Group, &sales)]).is_err());
    assert!(counts(&team, CARLA, &[Change { kind: Kind::GroupRules, id: String::new(), value: team.entry(Kind::GroupRules, "").map(|held| held.value.clone()) }]).is_err());
    let other = Change { kind: Kind::Membership, id: format!("grp-9|{CARLA_ID}"), value: member(CARLA_ID, GroupRole::Owner).value };
    assert!(counts(&team, ANNA, &[other]).is_err(), "an entry about another group than its id");
    assert!(counts(&team, DORA, &[member(DORA_ID, GroupRole::Member)]).is_err());
    assert!(counts(&team, BEN, &[member(EMIL_ID, GroupRole::Owner), rename]).is_ok());
}

/// One change that may not be made, among others that may.
#[test]
fn a_line_counts_whole_or_not_at_all() {
    let (_, _, team) = shared_by_anna();
    let good = set(&team, Kind::Server, "srv-1", |value| value["name"] = "Website".into());
    let bad = set(&team, Kind::Person, BEN_ID, |value| value["role"] = "Owner".into());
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
    Team::new(ANNA).merge(&team, &[], &mut carla);
    let before = carla.clone();
    carla.set_role(CARLA_ID, Role::Owner).unwrap();
    carla.name = "Mine".to_string();
    assert!(!team.agrees(Kind::Person, CARLA_ID, &carla) && team.agrees(Kind::Person, BEN_ID, &carla));
    let keys: Vec<Key> = team.changes(&carla).into_iter().map(|change| (change.kind, change.id)).collect();
    team.undo(&keys, &mut carla);
    assert_eq!(shared(&carla), shared(&before));
    assert!(team.agrees(Kind::Secret, "sec-1", &carla) && team.agrees(Kind::Secret, "sec-9", &carla), "what neither has is the same");
}

#[test]
fn who_added_somebody_stays_when_others_change_the_entry() {
    let (_, _, team) = shared_by_anna();
    let after = counts(&team, BEN, &[set(&team, Kind::Person, CARLA_ID, |value| value["name"] = "Carla".into())]).unwrap();
    let held = after.entry(Kind::Person, CARLA_ID).unwrap();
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
    Team::new(ANNA).merge(&base, &[], &mut ben);
    anna.servers[0].name = "Website".to_string();
    anna.name = "Example Ltd".to_string();
    ben.servers[0].name = "Pages".to_string();
    ben.people.retain(|person| person.id != EMIL_ID);
    log.write(ANNA, &base.changes(&anna));
    // Ben reads before he writes, and says only what still stands.
    let newer = log.read(base.clone());
    let merged = base.merge(&newer, &[], &mut ben);
    assert_eq!(merged.overtaken, [(Kind::Server, "srv-1".to_string())]);
    log.write(BEN, &newer.changes(&ben));
    let last = log.read(newer);
    assert!(last.refused.is_empty() && last.changes(&ben).is_empty());
    let merged = base.merge(&last, &[], &mut anna);
    assert!(merged.changed);
    assert_eq!(shared(&anna), shared(&ben));
    assert_eq!((anna.servers[0].name.as_str(), anna.name.as_str(), anna.people.len()), ("Website", "Example Ltd", 4));
}

/// The keys of this computer go to a new address only after the person here confirmed the server.
#[test]
fn a_server_with_another_address_is_asked_about_and_loses_what_was_confirmed() {
    let (mut anna, mut log, base) = shared_by_anna();
    (anna.servers[0].host_key, anna.servers[0].ipv4) = (Some("SHA256:old".to_string()), Some("192.0.2.1".to_string()));
    anna.servers[0].orders = TakesOrders::Yes { known: Known { server: azlin_orders::ServerId([5; 32]), last: azlin_orders::Number::new(7), changed: azlin_orders::Number::NONE }, lock: Lock::Open, opens: crate::admin_model::KeyOpens::Shell };
    log.write(BEN, &[set(&base, Kind::Server, "srv-1", |value| value["host"] = "203.0.113.66".into())]);
    let newer = log.read(base.clone());
    let merged = base.merge(&newer, &[], &mut anna);
    assert_eq!((merged.asks, merged.other_keys), (vec!["srv-1".to_string()], Vec::new()));
    assert_eq!((anna.servers[0].host.as_str(), &anna.servers[0].host_key), ("203.0.113.66", &None));
    assert_eq!((&anna.servers[0].ipv4, anna.servers[0].orders), (&None, TakesOrders::NotYet), "what was seen is about the old place");
    // another name asks nothing
    let mut log = Log::default();
    log.write(BEN, &[set(&newer, Kind::Server, "srv-1", |value| value["name"] = "Web".into())]);
    let mut named = newer.clone();
    named.take(&Said { number: named.read + 1, member: BEN, at: AT, text: &log.0[0].1 });
    assert!(newer.merge(&named, &[], &mut anna).asks.is_empty());
    assert_eq!(anna.servers[0].name, "Web");
}

#[test]
fn many_changes_are_several_lines_that_each_hold() {
    let limits = Limits::default();
    let mut workspace = workspace();
    let c = GroupCtx { actor: ANNA_ID, today: 1, limits: &limits };
    for n in 0..150 {
        let group = workspace.create_group(&c, &format!("{n} {}", "x".repeat(40)), GroupKind::Team, None).unwrap().id;
        if n < 30 {
            workspace.add_member(&c, &group, CARLA_ID, GroupRole::Member, None).unwrap();
        }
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

/// Whoever is to go, or to have a lower role, changes his own entry all the time.
#[test]
fn what_is_taken_from_somebody_is_taken_whatever_he_writes_meanwhile() {
    let (mut anna, _, base) = shared_by_anna();
    let newer = counts(&base, BEN, &[set(&base, Kind::Person, BEN_ID, |value| value["account"] = "ben-2".into())]).unwrap();
    anna.set_role(BEN_ID, Role::Member).unwrap();
    let change = base.changes(&anna).remove(0);
    let (left, is_lost) = base.rebase(&newer, &change, ANNA);
    let after = counts(&newer, ANNA, &[left.unwrap()]).unwrap();
    assert!(!is_lost);
    let ben = after.person(BEN_ID).unwrap();
    assert_eq!((ben.role, ben.account.as_deref()), (Role::Member, Some("ben-2")));
    // and he was quicker once more, between the look and the line
    let quicker = counts(&newer, BEN, &[set(&newer, Kind::Person, BEN_ID, |value| value["account"] = "ben-3".into())]).unwrap();
    let after = counts(&quicker, ANNA, &[base.rebase(&newer, &change, ANNA).0.unwrap()]).unwrap();
    assert_eq!(after.person(BEN_ID).map(|ben| (ben.role, ben.account)), Some((Role::Member, Some("ben-3".to_string()))));
    // out, and her own computer has it so, too
    anna.people.retain(|person| person.id != BEN_ID);
    let sent = base.changes(&anna);
    let out = sent.iter().find(|change| change.kind == Kind::Person && change.value.is_none()).unwrap();
    assert_eq!(base.rebase(&newer, out, ANNA), (Some(out.clone()), false));
    assert!(!base.merge(&newer, &[], &mut anna).changed && anna.people.iter().all(|person| person.id != BEN_ID));
}

#[test]
fn two_changes_of_one_entry_come_together_as_far_as_they_go() {
    let (anna, _, base) = shared_by_anna();
    let members = |ids: &[&str]| set(&base, Kind::Network, "net-1", |value| value["members"] = serde_json::json!(ids));
    // both put a server more into the network
    let base = counts(&base, ANNA, &[members(&["srv-1", "srv-2"])]).unwrap();
    let newer = counts(&base, BEN, &[members(&["srv-1", "srv-2", "srv-3"])]).unwrap();
    let (left, is_lost) = base.rebase(&newer, &members(&["srv-2", "srv-4"]), ANNA);
    assert_eq!((&left.unwrap().value.unwrap()["members"], is_lost), (&serde_json::json!(["srv-2", "srv-3", "srv-4"]), false), "srv-1 was taken away, and stays away");
    // the name of one and the address of the other
    let of = |name: &str, value: &str| set(&base, Kind::Server, "srv-1", |held| held[name] = value.into());
    let newer = counts(&base, BEN, &[of("host", "203.0.113.66")]).unwrap();
    let (left, is_lost) = base.rebase(&newer, &of("name", "Website"), ANNA);
    let value = left.unwrap().value.unwrap();
    assert_eq!((&value["name"], &value["host"], is_lost), (&"Website".into(), &"203.0.113.66".into(), false));
    let newer = counts(&base, BEN, &[of("host", "203.0.113.66")]).unwrap();
    // two addresses: the first one, whole, and the second person hears of it
    assert_eq!(base.rebase(&newer, &of("user", "admin"), ANNA), (None, true));
    // but not when it was his own change of before, on another computer or in a try that broke off
    assert!(matches!(base.rebase(&newer, &of("user", "admin"), BEN), (Some(_), false)));
    drop(anna);
}

/// Ben moved the server and Anna at the same time, which she hears; the name that she gave it went into the list with his address. Then her program
/// was closed before it saved the end of that look, and says everything once more: the last line is hers, but the address in it is his.
#[test]
fn a_look_whose_end_was_not_saved_takes_nothing_back_that_somebody_else_said() {
    let (_, _, base) = shared_by_anna();
    let of = |state: &Team, change: &dyn Fn(&mut Value)| set(state, Kind::Server, "srv-1", |held| change(held));
    let wanted = of(&base, &|held| {
        held["host"] = "198.51.100.9".into();
        held["name"] = "Website".into();
    });
    let newer = counts(&base, BEN, &[of(&base, &|held| held["host"] = "203.0.113.66".into())]).unwrap();
    let (left, is_lost) = base.rebase(&newer, &wanted, ANNA);
    let after = counts(&newer, ANNA, &[left.unwrap()]).unwrap();
    let held = after.entry(Kind::Server, "srv-1").unwrap();
    assert_eq!((is_lost, held.by.as_str(), &held.value["host"], &held.value["name"]), (true, ANNA, &"203.0.113.66".into(), &"Website".into()));
    assert_eq!(base.rebase(&after, &wanted, ANNA), (None, true), "nothing is said again, and she hears once more that his address holds");
    // what she herself said on another computer gives way to what she says now, also beside his address
    let shop = counts(&after, ANNA, &[of(&after, &|held| held["name"] = "Shop".into())]).unwrap();
    let (left, is_lost) = base.rebase(&shop, &of(&base, &|held| held["name"] = "Blog".into()), ANNA);
    let value = left.unwrap().value.unwrap();
    assert_eq!((&value["name"], &value["host"], is_lost), (&"Blog".into(), &"203.0.113.66".into(), false));
    // each rule for groups is a field of a field
    let rule = |state: &Team, name: &str, value: u32| {
        let mut rules = state.entry(Kind::GroupRules, "").map_or_else(|| unsaid()[&(Kind::GroupRules, String::new())].clone(), |held| held.value.clone());
        rules["policy"][name] = value.into();
        Change { kind: Kind::GroupRules, id: String::new(), value: Some(rules) }
    };
    let newer = counts(&base, BEN, &[rule(&base, "max_devices", 7)]).unwrap();
    let after = counts(&newer, ANNA, &[rule(&newer, "credential_hours", 9)]).unwrap();
    assert_eq!(base.rebase(&after, &rule(&base, "max_devices", 11), ANNA), (None, true));
    let (left, is_lost) = base.rebase(&after, &rule(&base, "credential_hours", 17), ANNA);
    let rules = left.unwrap().value.unwrap();
    assert_eq!((&rules["policy"]["max_devices"], &rules["policy"]["credential_hours"], is_lost), (&7.into(), &17.into(), false));
}

/// Emil was invited as a member. Ben lets in whoever came for him, and Anna makes him an administrator at the same time: nobody made that stranger one.
#[test]
fn whoever_comes_in_does_not_get_a_higher_role_of_the_same_moment() {
    let (_, _, base) = shared_by_anna();
    let lets_in = set(&base, Kind::Person, EMIL_ID, |value| value["member"] = "x9".into());
    let of = |role: &str| set(&base, Kind::Person, EMIL_ID, |value| value["role"] = role.into());
    // the higher role is in the list: he is let in once more, by somebody who sees it
    let newer = counts(&base, ANNA, &[of("Admin")]).unwrap();
    assert_eq!(base.rebase(&newer, &lets_in, BEN), (None, true));
    // he is in the list: the higher role is given once more, by somebody who sees who has it
    let newer = counts(&base, BEN, &[lets_in.clone()]).unwrap();
    assert_eq!(base.rebase(&newer, &of("Admin"), ANNA), (None, true));
    assert_eq!(base.rebase(&newer, &of("Owner"), ANNA), (None, true));
    // two came for him: the one in the list stays, with the role that the list has, also when Ben said both on two computers
    let other = set(&base, Kind::Person, EMIL_ID, |value| {
        value["member"] = "y8".into();
        value["role"] = "Admin".into();
    });
    let newer = counts(&base, BEN, &[other]).unwrap();
    assert_eq!((base.rebase(&newer, &lets_in, BEN), base.rebase(&newer, &lets_in, ANNA)), ((None, true), (None, true)));
    // a lower role and coming in go together, whoever is first
    for (first, second) in [(of("Guest"), lets_in.clone()), (lets_in.clone(), of("Guest"))] {
        let newer = counts(&base, ANNA, &[first]).unwrap();
        let (both, is_lost) = base.rebase(&newer, &second, BEN);
        let value = both.unwrap().value.unwrap();
        assert_eq!((&value["role"], &value["member"], is_lost), (&"Guest".into(), &"x9".into(), false));
    }
}

/// Anna makes Emil an admin of the group until a day, and Carla takes the end away: nobody made him an admin for ever.
#[test]
fn two_changes_of_a_membership_give_no_right_that_nobody_gave() {
    let (workspace, _, team) = shared_by_anna();
    let sales = workspace.groups.groups.iter().find(|group| group.name == "Sales").unwrap().id.clone();
    let key = format!("{sales}|{EMIL_ID}");
    let of = |role: GroupRole, end: Option<u32>| {
        let one = Membership { group: sales.clone(), person: EMIL_ID.to_string(), role, added_by: String::new(), added_on: 1, expires_on: end };
        Change { kind: Kind::Membership, id: key.clone(), value: Some(value_of(&one)) }
    };
    let today = day_of(AT);
    let base = counts(&team, ANNA, &[of(GroupRole::Member, Some(today + 9))]).unwrap();
    let is = |state: &Team| read::<Membership>(&state.entry(Kind::Membership, &key).unwrap().value).map(|one| (one.role, one.expires_on)).unwrap();
    for (first, second) in [
        (of(GroupRole::Admin, Some(today + 9)), of(GroupRole::Member, None)),
        (of(GroupRole::Member, None), of(GroupRole::Admin, Some(today + 9))),
        (of(GroupRole::Member, Some(today + 9)), of(GroupRole::Admin, None)),
    ] {
        let newer = counts(&base, ANNA, &[first.clone()]).unwrap();
        let (left, _) = base.rebase(&newer, &second, BEN);
        let after = left.map_or_else(|| newer.clone(), |left| counts(&newer, BEN, &[left]).unwrap());
        let is_nothing_new = first == of(GroupRole::Member, Some(today + 9));
        assert_eq!(is(&after), if is_nothing_new { (GroupRole::Admin, None) } else { (GroupRole::Member, Some(today + 9)) }, "{first:?} {second:?}");
    }
    // Of two ends the earlier one, whoever was first.
    let newer = counts(&base, ANNA, &[of(GroupRole::Member, Some(today + 5))]).unwrap();
    assert_eq!(base.rebase(&newer, &of(GroupRole::Member, Some(today + 7)), BEN), (None, true));
    let (left, is_lost) = base.rebase(&newer, &of(GroupRole::Member, Some(today + 3)), BEN);
    assert_eq!((left, is_lost), (Some(of(GroupRole::Member, Some(today + 3))), false));
}

/// Who was in the list and went, and who was never there: only the first ones are taken out of the space without a question.
#[test]
fn the_list_knows_whom_it_took_out() {
    let (_, _, base) = shared_by_anna();
    assert!(!base.took_out(BEN) && !base.took_out("e5"));
    let after = counts(&base, ANNA, &[gone(Kind::Person, BEN_ID)]).unwrap();
    assert!(after.took_out(BEN) && !after.took_out(CARLA));
    // A line that does not count takes nobody out: Dora may not.
    assert!(counts(&base, DORA, &[gone(Kind::Person, BEN_ID)]).is_err());
    let mut tried = base.clone();
    let text = lines(&[gone(Kind::Person, BEN_ID), gone(Kind::Person, ANNA_ID)]).unwrap().remove(0);
    tried.take(&Said { number: base.read + 1, member: ANNA, at: AT, text: &text });
    assert!(!tried.took_out(BEN), "the last owner stays, so the whole line counts for nothing");
}

/// Anna works without a connection: a server gets another name, and Emil comes into a group. Ben has taken Emil out meanwhile. Only that is undone.
#[test]
fn one_change_that_cannot_be_any_more_does_not_take_the_others_with_it() {
    let (workspace, _, base) = shared_by_anna();
    let sales = workspace.groups.groups.iter().find(|group| group.name == "Sales").unwrap().id.clone();
    let newer = counts(&base, BEN, &[gone(Kind::Person, EMIL_ID)]).unwrap();
    let one = Membership { group: sales.clone(), person: EMIL_ID.to_string(), role: GroupRole::Member, added_by: String::new(), added_on: 1, expires_on: None };
    let name = set(&base, Kind::Server, "srv-1", |value| value["name"] = "Website".into());
    let changes = [Change { kind: Kind::Membership, id: format!("{sales}|{EMIL_ID}"), value: Some(value_of(&one)) }, name.clone()];
    assert_eq!(counts(&newer, ANNA, &changes).map(|_| ()), Err("azworkspace-team-gone".to_string()), "as one line nothing would count");
    let sorted = newer.sort_out(&changes, ANNA, AT);
    assert_eq!(sorted.fit, [name]);
    assert_eq!(sorted.refused, [((Kind::Membership, changes[0].id.clone()), Words::new("azworkspace-team-gone"))]);
    assert!(counts(&newer, ANNA, &sorted.fit).is_ok());
    // What needs what lies before it in the same line is judged after it.
    let mut whole = Team::new(ANNA).changes(&workspace);
    whole.reverse();
    let own: Vec<Change> = whole.iter().filter(|change| change.kind == Kind::Person && change.id == ANNA_ID).cloned().collect();
    let first = counts(&Team::new(ANNA), ANNA, &own).unwrap();
    assert!(first.sort_out(&whole, ANNA, AT).refused.is_empty());
    assert_eq!(keys_of(&lines(&changes).unwrap()[0]).len(), 2);
}

/// She changes the same thing again while the first change is on its way.
#[test]
fn a_second_change_during_the_look_stays() {
    let (mut anna, _, base) = shared_by_anna();
    anna.servers[0].name = "One".to_string();
    let sent = base.changes(&anna);
    let newer = counts(&base, ANNA, &sent).unwrap();
    anna.servers[0].name = "Two".to_string();
    let merged = base.merge(&newer, &sent, &mut anna);
    assert_eq!((anna.servers[0].name.as_str(), merged.overtaken.len()), ("Two", 0));
    assert_eq!(newer.changes(&anna).len(), 1, "it goes with the next look");
    // back to what it was, meanwhile
    anna.servers[0].name = "web".to_string();
    base.merge(&newer, &sent, &mut anna);
    assert_eq!(anna.servers[0].name, "web");
}

/// Two computers that never agree about something would write a line with each look.
#[test]
fn a_mailbox_that_was_made_is_there_for_everybody() {
    let (mut anna, _, base) = shared_by_anna();
    let mut carla = Workspace::default();
    Team::new(ANNA).merge(&base, &[], &mut carla);
    carla.people[2].mail.as_mut().unwrap().mailbox = Mailbox::Failed(Words::new("x"));
    anna.people[1].mail.as_mut().unwrap().mailbox = Mailbox::Yes;
    let newer = counts(&base, ANNA, &base.changes(&anna)).unwrap();
    base.merge(&newer, &[], &mut carla);
    assert_eq!([1, 2].map(|at| carla.people[at].mail.clone().unwrap().mailbox), [Mailbox::Yes, Mailbox::Failed(Words::new("x"))]);
    assert!(newer.changes(&carla).is_empty());
}

/// What a load would drop, and something else with it, is not taken.
#[test]
fn groups_keep_within_the_limits_of_the_window() {
    let (workspace, _, team) = shared_by_anna();
    let sales = workspace.groups.groups.iter().find(|group| group.name == "Sales").unwrap().clone();
    let group = |id: &str, parent: Option<&str>, change: &dyn Fn(&mut Group)| {
        let mut one = Group { id: id.to_string(), parent: parent.map(str::to_string), name: id.to_string(), kind: GroupKind::Team, ..sales.clone() };
        change(&mut one);
        Change { kind: Kind::Group, id: id.to_string(), value: Some(value_of(&one)) }
    };
    assert!(counts(&team, CARLA, &[group("a", Some(&sales.id), &|_| ())]).is_ok());
    for bad in [
        group("a", Some(&sales.id), &|one| one.kind = GroupKind::Everyone),
        group("a", Some(&sales.id), &|one| one.name = "x".repeat(5000)),
        group("a", Some(&sales.id), &|one| one.name.clear()),
        group("a", Some("grp-none"), &|_| ()),
        group(&sales.id, Some(&sales.id), &|_| ()),
        gone(Kind::Group, EVERYONE_ID),
    ] {
        assert!(counts(&team, ANNA, &[bad.clone()]).is_err() && counts(&team, CARLA, &[bad.clone()]).is_err(), "{bad:?}");
    }
    let mut more = value_of(&sales);
    more["junk"] = "x".into();
    assert!(counts(&team, ANNA, &[Change { kind: Kind::Group, id: sales.id.clone(), value: Some(more) }]).is_err(), "nothing that the form does not have");
    // one below the other, however the ids are ordered; and no deeper than the window lets anybody go
    let limits = Limits::default();
    let chain = |depth: usize| (0..=depth).map(|n| group(&format!("g{}", 99 - n), (n > 0).then(|| format!("g{}", 100 - n)).as_deref(), &|_| ())).collect::<Vec<Change>>();
    let deep = counts(&team, ANNA, &chain(limits.group_depth)).unwrap();
    assert!(counts(&team, ANNA, &chain(limits.group_depth + 1)).is_err());
    assert!(counts(&deep, ANNA, &[group("g99", Some(&sales.id), &|_| ())]).is_err(), "what is below it would lie too deep");
    assert!(counts(&deep, ANNA, &[group("g99", Some("g95"), &|_| ())]).is_err(), "a group in itself");
    // too many
    let mut full = Log::default();
    full.write(ANNA, &(0..limits.groups).map(|n| group(&format!("a{n}"), None, &|_| ())).collect::<Vec<Change>>());
    let mut after = team.clone();
    for (at, (member, text)) in full.0.iter().enumerate() {
        after.take(&Said { number: team.read + 1 + at as u64, member, at: AT, text });
    }
    assert!(after.groups().groups.len() <= limits.groups && after.refused.len() == 1, "{:?}", after.refused);
    // up to the last one: then the window has all of them, and "everyone"
    let mut at = 0;
    let mut most = after.clone();
    while let Ok(one) = counts(&most, ANNA, &[group(&format!("b{at}"), None, &|_| ())]) {
        (most, at) = (one, at + 1);
    }
    assert_eq!(most.groups().groups.len(), limits.groups);
    let mut here = Workspace::default();
    most.put_all(&mut here);
    let _notes = here.heal_groups(&limits);
    assert!(most.changes(&here).iter().all(|change| change.kind != Kind::Group), "a load drops none");
    assert!(after.entry(Kind::Group, &sales.id).is_some());
    // and nobody is put into more groups than he can be in, or into none that is there
    let member = |group: &str, person: &str| {
        let one = Membership { group: group.to_string(), person: person.to_string(), role: GroupRole::Member, added_by: String::new(), added_on: 1, expires_on: None };
        Change { kind: Kind::Membership, id: format!("{group}|{person}"), value: Some(value_of(&one)) }
    };
    assert!(counts(&team, ANNA, &[member("grp-none", EMIL_ID)]).is_err() && counts(&team, ANNA, &[member(&sales.id, NOBODY_ID)]).is_err());
    let many: Vec<Change> = (0..=limits.groups_per_person).map(|n| member(&format!("a{n}"), EMIL_ID)).collect();
    assert!(counts(&after, ANNA, &many[1..]).is_ok() && counts(&after, ANNA, &many).is_err());
}

/// Somebody who joins gives up only a workspace in which there is nothing.
#[test]
fn a_name_alone_is_nothing() {
    assert!(has_nothing(&Workspace::default()));
    assert!(has_nothing(&Workspace { name: "Example".to_string(), ..Workspace::default() }));
    assert!(!has_nothing(&workspace()));
    let mut own = Workspace::default();
    own.runners.secrets.push(SecretRef { id: "sec-1".to_string(), name: "DEPLOY".to_string() });
    assert!(own.is_empty() && !has_nothing(&own));
}

/// The right of Carla in the group ends on a day. She sets her clock back.
#[test]
fn a_right_that_ended_does_not_come_back_with_an_old_clock() {
    let (workspace, _, team) = shared_by_anna();
    let sales = workspace.groups.groups.iter().find(|group| group.name == "Sales").unwrap().id.clone();
    let id = format!("{sales}|{CARLA_ID}");
    let today = day_of(AT);
    let until = |end: Option<u32>| set(&team, Kind::Membership, &id, |value| value["expires_on"] = end.map_or(Value::Null, Into::into));
    let team = counts(&team, ANNA, &[until(Some(today + 5))]).unwrap();
    let rename = set(&team, Kind::Group, &sales, |value| value["name"] = "Mine".into());
    assert!(counts(&team, CARLA, &[rename.clone()]).is_ok(), "it has not ended");
    let later = AT + 6 * 86_400;
    assert!(!team.is_behind(AT + 4 * 86_400) && team.is_behind(later));
    // the computer of an administrator says which day it is
    let mut told = team.clone();
    told.take(&Said { number: team.read + 1, member: BEN, at: later, text: "" });
    assert!(!told.is_behind(later));
    for change in [rename, until(None)] {
        assert!(counts(&told, CARLA, &[change.clone()]).is_err(), "{change:?}");
    }
    // what somebody else says of the day counts for nobody but him
    let mut wrong = team.clone();
    wrong.take(&Said { number: team.read + 1, member: DORA, at: later * 2, text: "" });
    assert_eq!(wrong.said_at, team.said_at);
}

/// Carla is an admin of a project that ends. She writes the lines of her window herself, so they are judged and not only her buttons.
#[test]
fn an_admin_of_a_project_does_not_write_its_end_away() {
    let (mut workspace, _, team) = shared_by_anna();
    let (limits, today) = (Limits::default(), day_of(AT));
    let c = GroupCtx { actor: ANNA_ID, today, limits: &limits };
    let project = workspace.create_group(&c, "Release", GroupKind::Project, None).unwrap().id;
    workspace.add_member(&c, &project, CARLA_ID, GroupRole::Admin, None).unwrap();
    workspace.set_project_end(&c, &project, Some(today + 5)).unwrap();
    let team = counts(&team, ANNA, &team.changes(&workspace)).unwrap();
    let says = |change: &dyn Fn(&mut Value)| set(&team, Kind::Group, &project, |value| change(value));
    let rename = says(&|value| value["name"] = "Mine".into());
    assert!(counts(&team, CARLA, &[rename.clone()]).is_ok());
    let ways = [says(&|value| value["ends_on"] = Value::Null), says(&|value| value["ends_on"] = (today + 500).into()), says(&|value| value["kind"] = "Team".into())];
    for way in &ways {
        assert_eq!(counts(&team, CARLA, &[way.clone()]).map(|_| ()), Err("azworkspace-groups-not-allowed".to_string()), "{way:?}");
        assert!(counts(&team, ANNA, &[way.clone()]).is_ok(), "{way:?}");
    }
    // The day comes, and she sets her clock back.
    let later = AT + 6 * 86_400;
    assert!(!team.is_behind(AT + 4 * 86_400) && team.is_behind(later));
    let mut told = team.clone();
    told.take(&Said { number: team.read + 1, member: BEN, at: later, text: "" });
    assert!(!told.is_behind(later));
    assert!(counts(&told, CARLA, &[rename]).is_err());
    // Nobody new comes in, whoever writes it, until an owner moves the day.
    let one = Membership { group: project.clone(), person: EMIL_ID.to_string(), role: GroupRole::Member, added_by: ANNA_ID.to_string(), added_on: today, expires_on: None };
    let comes_in = Change { kind: Kind::Membership, id: format!("{project}|{EMIL_ID}"), value: Some(value_of(&one)) };
    assert_eq!(counts(&told, ANNA, &[comes_in.clone()]).map(|_| ()), Err("azworkspace-groups-project-over".to_string()));
    assert!(counts(&told, ANNA, &[ways[1].clone(), comes_in]).is_ok());
}

/// A name can be there twice, an address cannot: a mail server and a site know people by it.
#[test]
fn two_people_have_the_same_name_and_never_the_same_address() {
    let (mut anna, _, base) = shared_by_anna();
    let limits = Limits::default();
    let second = anna.add_person("emil", Role::Member, &limits).unwrap().id;
    assert!(second != EMIL_ID && anna.people.iter().filter(|person| person.name == "emil").count() == 2);
    let newer = counts(&base, ANNA, &base.changes(&anna)).unwrap();
    assert!(newer.expects(&second) && newer.expects(EMIL_ID) && newer.person(&second).unwrap().mail.is_none());
    // two administrators give two people the same address at once: the first line holds
    let gives = |state: &Team, person: &str| set(state, Kind::Person, person, |value| value["mail"] = serde_json::json!({"local_part": "info", "domain": "example.org", "is_made": false}));
    let first = counts(&newer, ANNA, &[gives(&newer, &second)]).unwrap();
    let sorted = first.sort_out(&[gives(&first, EMIL_ID)], BEN, AT);
    assert_eq!((sorted.fit.len(), sorted.refused[0].1.key.as_str()), (0, "azworkspace-model-person-exists"));
    // what is no id of a person names nobody
    for id in ["info@example.org", "person-", "person-1|2", "person-x", "srv-1", ""] {
        assert_eq!(counts(&newer, ANNA, &[Change { kind: Kind::Person, id: id.to_string(), value: newer.entry(Kind::Person, EMIL_ID).map(|held| held.value.clone()) }]).map(|_| ()), Err("azworkspace-team-line-unreadable".to_string()), "{id}");
    }
}

/// An address waits for its domain on every computer: the look of another administrator does not take it away, and two people who wait with the
/// same first part are no clash until both have the same domain.
#[test]
fn an_address_without_a_domain_is_shared_as_it_is() {
    let limits = Limits::default();
    let (mut anna, mut log, team) = shared_by_anna();
    for person in ["Flora One", "Flora Two"] {
        anna.add_person_with_mail(person, "flora", "", Role::Member, &limits).unwrap();
    }
    log.write(ANNA, &team.changes(&anna));
    let newer = log.read(team.clone());
    assert!(newer.refused.is_empty(), "{:?}", newer.refused);
    let mut ben = Workspace::default();
    let _merged = Team::new(ANNA).merge(&newer, &[], &mut ben); // drop: what it put in is compared below
    let waiting = |ws: &Workspace| ws.people.iter().filter(|person| person.address().is_none()).filter_map(|person| person.mail.as_ref()).map(|mail| mail.local_part.clone()).collect::<Vec<_>>();
    assert_eq!((waiting(&ben), waiting(&anna)), (vec!["flora".to_string(); 2], vec!["flora".to_string(); 2]));
    assert!(newer.changes(&ben).is_empty() && newer.changes(&anna).is_empty());
    // both get the domain at once: the second one is refused
    let ids: Vec<String> = anna.people.iter().filter(|person| person.address().is_none()).map(|person| person.id.clone()).collect();
    let at = |id: &str| set(&newer, Kind::Person, id, |value| value["mail"]["domain"] = "example.org".into());
    let first = counts(&newer, ANNA, &[at(&ids[0])]).unwrap();
    assert_eq!(counts(&first, ANNA, &[at(&ids[1])]).map(|_| ()), Err("azworkspace-model-person-exists".to_string()));
}
