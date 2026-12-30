use super::*;
use azul_directory::{Change, DeviceKeys, Group, GroupId, Member, MemberId, MemberKind, Role};

struct Fixed {
    members: Vec<Member>,
    team: Vec<MemberId>,
}

impl Directory for Fixed {
    fn version(&self) -> u64 {
        1
    }
    fn members(&self) -> Vec<Member> {
        self.members.clone()
    }
    fn member(&self, id: &str) -> Option<Member> {
        self.members.iter().find(|m| m.id == id).cloned()
    }
    fn groups(&self) -> Vec<Group> {
        Vec::new()
    }
    fn group(&self, _id: &str) -> Option<Group> {
        None
    }
    fn expand(&self, _group: &str) -> Vec<MemberId> {
        self.team.clone()
    }
    fn groups_of(&self, _member: &str) -> Vec<GroupId> {
        Vec::new()
    }
    fn is_member(&self, _member: &str, _group: &str) -> bool {
        false
    }
    fn changes_since(&self, _version: u64) -> Option<Vec<Change>> {
        None
    }
}

fn member(id: &str, name: &str, active: bool, keys: bool) -> Member {
    Member {
        id: id.to_string(),
        display_name: name.to_string(),
        role: Role::Member,
        kind: MemberKind::Person,
        managed: None,
        active,
        devices: if keys { vec![DeviceKeys { id: format!("{id}-dev"), sign: vec![0; 32], seal: vec![0; 32] }] } else { Vec::new() },
    }
}

fn dir() -> Fixed {
    Fixed {
        members: vec![
            member("u3", "zoe", true, false),
            member("u1", "Anna", true, true),
            member("u2", "Bernd", false, true),
            member("me", "Me", true, true),
            member("u4", "", true, false),
        ],
        team: vec![String::from("u1"), String::from("u3")],
    }
}

#[test]
fn the_picker_lists_the_active_people_by_name_without_me_and_marks_who_has_a_key() {
    let c = contacts(&dir(), "me");
    let names: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["Anna", "u4", "zoe"], "a person without a name shows the id; a removed one is not listed");
    assert_eq!(c.iter().map(|c| c.reachable).collect::<Vec<_>>(), vec![true, false, false]);
}

#[test]
fn a_group_gives_its_people_and_a_query_filters() {
    let team = group_contacts(&dir(), "team", "me");
    assert_eq!(team.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["u1", "u3"]);
    assert_eq!(matching(&team, "AN").len(), 1);
    assert_eq!(matching(&team, "").len(), 2);
}

fn people() -> Vec<Person> {
    ["Anna", "Anna Maria", "Bernd"]
        .iter()
        .enumerate()
        .map(|(i, n)| Person { device: format!("d{i}"), name: n.to_string() })
        .collect()
}

#[test]
fn a_mention_completes_by_the_start_of_a_name() {
    let p = people();
    let names: Vec<&str> = complete(&p, "@an").iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, vec!["Anna", "Anna Maria"]);
    assert_eq!(open_mention("hello @An"), Some("An"));
    assert_eq!(open_mention("hello @Anna and"), None, "the cursor has left the mention");
    assert_eq!(open_mention("mail@x"), None, "an address is no mention");
    assert_eq!(open_mention("@"), Some(""));
}

#[test]
fn a_text_mentions_the_people_it_names_once_and_the_longer_name_wins() {
    let p = people();
    assert_eq!(mentions_in("@Anna Maria and @bernd, @Bernd!", &p), vec![String::from("d1"), String::from("d2")]);
    assert_eq!(mentions_in("@Anna lunch?", &p), vec![String::from("d0")]);
    assert_eq!(mentions_in("@Annabel", &p), Vec::<String>::new(), "a name is whole: Annabel is not Anna");
    assert!(mentions_in("no one", &p).is_empty());
}
