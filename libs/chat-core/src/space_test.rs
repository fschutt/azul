use super::*;
use azul_room_core::entry::{place, Entry};

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const SECRET: &str = "k7qz2m9x4c8v1b6n3r5t0w2y8p";

#[test]
fn a_chat_link_round_trips_and_a_meeting_link_is_none_of_its_business() {
    let link = chat_link(ROOM, SECRET);
    assert_eq!(read_chat_link(&link), Some((ROOM.to_string(), Some(SECRET.to_string()))));
    assert_eq!(read_chat_link(&format!("AZLIN://CHAT/{}#K={}", ROOM.to_uppercase(), SECRET.to_uppercase())).map(|l| l.0), Some(ROOM.to_string()));
    assert_eq!(read_chat_link(&format!("{LINK_PREFIX}{ROOM}")), Some((ROOM.to_string(), None)), "a knock");
    assert_eq!(read_chat_link(&format!("azlin://meet/{ROOM}#{SECRET}")), None);
    assert_eq!(read_chat_link(&format!("azlin://203.0.113.7:12611/{ROOM}#{SECRET}")), None, "an address is a storage");
    assert_eq!(read_chat_link(&format!("{LINK_PREFIX}short#{SECRET}")), None);
    assert_eq!(read_chat_link("azlin://ch"), None);
}

fn named(id: &str, kind: SpaceKind, title: &str, active: u64) -> Space {
    let mut s = Space::new(id, kind, title);
    s.active = active;
    s
}

#[test]
fn the_list_puts_pinned_first_then_the_newest_then_the_title() {
    let mut index = Index::default();
    index.put(named("a", SpaceKind::Channel, "alpha", 5));
    index.put(named("b", SpaceKind::Channel, "beta", 9));
    let mut pinned = named("c", SpaceKind::Channel, "gamma", 1);
    pinned.pinned = true;
    index.put(pinned);
    index.put(named("d", SpaceKind::Direct, "Anna", 7));
    let ids: Vec<&str> = index.listed(SpaceState::Active, &[SpaceKind::Channel], "me").iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["c", "b", "a"]);
    let dm: Vec<&str> = index.listed(SpaceState::Active, &[SpaceKind::Direct, SpaceKind::Group], "me").iter().map(|s| s.id.as_str()).collect();
    assert_eq!(dm, vec!["d"]);
}

#[test]
fn the_newest_message_says_where_a_conversation_stands_in_the_list() {
    let mut space = named("a", SpaceKind::Channel, "alpha", 5);
    let at = |entry: Entry, ts: u64| Record { id: format!("r{ts}"), sender: String::from("anna"), entry: Entry { ts, ..entry } };
    let said = [at(Entry::message("one", None, 0), 7), at(Entry::message("two", None, 0), 9), at(Entry::place(place::TOPIC, "alpha", "", None, true, 0), 12)];
    space.heard(&said);
    assert_eq!(space.active, 9, "what a conversation says of itself does not move it");
    space.heard(&said[..1]);
    assert_eq!(space.active, 9, "an older one neither");
}

#[test]
fn a_space_without_a_title_is_named_after_the_others() {
    let mut s = Space::new("x", SpaceKind::Group, "");
    s.people = vec![
        Person { device: String::from("me"), name: String::from("Me") },
        Person { device: String::from("a"), name: String::from("Anna") },
        Person { device: String::from("b"), name: String::from("Bernd") },
    ];
    assert_eq!(s.shown_title("me"), "Anna, Bernd");
}

#[test]
fn a_blocked_person_closes_the_conversation_with_only_them() {
    let mut index = Index::default();
    let mut dm = named("dm", SpaceKind::Direct, "", 1);
    dm.people = vec![Person { device: String::from("spam"), name: String::from("Spam") }];
    index.put(dm);
    let mut group = named("g", SpaceKind::Group, "friends", 1);
    group.people = vec![Person { device: String::from("spam"), name: String::from("Spam") }];
    index.put(group);
    index.block("spam");
    assert!(index.is_blocked("spam"));
    assert_eq!(index.find("dm").unwrap().state, SpaceState::Blocked);
    assert_eq!(index.find("g").unwrap().state, SpaceState::Active, "a group stays: others are in it");
    index.unblock("spam");
    assert!(!index.is_blocked("spam"));
}

#[test]
fn a_message_request_opens_only_when_accepted() {
    let mut index = Index::default();
    let mut s = named("r", SpaceKind::Direct, "", 1);
    s.state = SpaceState::Request;
    index.put(s);
    assert!(index.listed(SpaceState::Active, &[SpaceKind::Direct], "me").is_empty());
    assert_eq!(index.listed(SpaceState::Request, &[SpaceKind::Direct], "me").len(), 1);
    index.accept("r");
    assert_eq!(index.listed(SpaceState::Active, &[SpaceKind::Direct], "me").len(), 1);
}

#[test]
fn a_device_lists_as_many_spaces_as_the_limit_and_says_no_to_one_more() {
    let mut index = Index::default();
    for n in 0..MAX_SPACES {
        assert!(index.put(Space::new(&format!("s{n}"), SpaceKind::Channel, "x")));
    }
    assert!(!index.put(Space::new("one-more", SpaceKind::Channel, "x")));
    assert!(index.put(Space::new("s3", SpaceKind::Channel, "renamed")), "a space already there is replaced");
}

#[test]
fn the_index_survives_its_json_and_reads_an_older_one_without_the_new_fields() {
    let mut index = Index::default();
    index.put(named("a", SpaceKind::Group, "x", 3));
    index.block("b");
    let json = serde_json::to_string(&index).unwrap();
    assert_eq!(serde_json::from_str::<Index>(&json).unwrap(), index);
    let old = r#"{"spaces":[{"id":"a","kind":"channel","title":"t"}]}"#;
    let read: Index = serde_json::from_str(old).unwrap();
    assert_eq!(read.spaces[0].state, SpaceState::Active);
}

#[test]
fn a_restored_index_joins_this_one_by_the_newer_space_the_further_marker_and_every_block() {
    let mut mine = Index::default();
    let mut a = named("a", SpaceKind::Channel, "old title", 5);
    a.read = Marker { ts: 9, id: String::from("m9") };
    mine.put(a);
    mine.put(named("only-here", SpaceKind::Channel, "x", 1));
    let mut theirs = Index::default();
    let mut a2 = named("a", SpaceKind::Channel, "new title", 8);
    a2.read = Marker { ts: 4, id: String::from("m4") };
    theirs.put(a2);
    theirs.put(named("only-there", SpaceKind::Group, "y", 2));
    theirs.block("spam");
    mine.merge(&theirs);
    let a = mine.find("a").unwrap();
    assert_eq!((a.title.as_str(), a.active), ("new title", 8));
    assert_eq!(a.read.ts, 9, "the further read marker stays");
    assert!(mine.find("only-here").is_some() && mine.find("only-there").is_some());
    assert!(mine.is_blocked("spam"));
}

fn places(records: &[Entry]) -> crate::log::Log {
    let mut log = crate::log::Log::new();
    for (i, e) in records.iter().enumerate() {
        let mut entry = e.clone();
        entry.ts = 10 + i as u64;
        log.apply(&crate::record::Record { id: format!("r{i}"), sender: String::from("ada"), entry });
    }
    log
}

fn text_link(n: u32) -> String {
    chat_link(&crate::sample::room_id(n), &crate::sample::room_id(900 + n))
}

fn listed(n: u32, name: &str, on: bool) -> Entry {
    Entry::place(place::TEXT, name, "", Some(&text_link(n)), on, 0)
}

#[test]
fn a_home_gives_its_members_the_team_and_a_space_for_every_channel() {
    let home = crate::sample::room_id(1);
    let mut index = Index::default();
    index.put(Space::new(&home, SpaceKind::Channel, ""));
    let meet = format!("{MEET_PREFIX}{}#{}", crate::sample::room_id(7), crate::sample::room_id(907));
    let log = places(&[
        Entry::place(place::TEAM, "Harbour", "", None, true, 0),
        Entry::place(place::TOPIC, "general", "Everything", None, true, 0),
        listed(2, "design", true),
        Entry::place(place::VOICE, "Lounge", "", Some(&meet), true, 0),
    ]);
    let made = index.take_places(&home, log.places());
    assert_eq!(made, vec![crate::sample::room_id(2)]);
    assert_eq!(index.teams.len(), 1);
    assert_eq!((index.teams[0].name.as_str(), index.teams[0].voice.len()), ("Harbour", 1));
    assert_eq!(index.teams[0].voice[0].id, crate::sample::room_id(7));
    let names: Vec<&str> = index.channels_of(&home).iter().map(|s| s.title.as_str()).collect();
    assert_eq!(names, vec!["general", "design"], "the home is first");
    assert_eq!(index.find(&home).map(|s| s.topic.as_str()), Some("Everything"));
    assert!(index.take_places(&home, log.places()).is_empty(), "taken in twice, made once");
    assert_eq!(index.drop_team(&home).len(), 2);
    assert!(index.teams.is_empty());
}

#[test]
fn a_channel_taken_away_leaves_the_team_and_a_listed_link_never_takes_another_conversation() {
    let home = crate::sample::room_id(1);
    let mut index = Index::default();
    index.put(Space::new(&home, SpaceKind::Channel, "general"));
    index.put(Space::new(&crate::sample::room_id(3), SpaceKind::Direct, ""));
    let mut elsewhere = Space::new(&crate::sample::room_id(4), SpaceKind::Channel, "theirs");
    elsewhere.team = crate::sample::room_id(9);
    index.put(elsewhere);
    let team = Entry::place(place::TEAM, "Harbour", "", None, true, 0);
    let log = places(&[team.clone(), listed(2, "design", true), listed(3, "mine", true), listed(4, "mine", true)]);
    index.take_places(&home, log.places());
    assert_eq!(index.find(&crate::sample::room_id(3)).map(|s| (s.kind, s.team.is_empty())), Some((SpaceKind::Direct, true)));
    assert_eq!(index.find(&crate::sample::room_id(4)).map(|s| s.title.as_str()), Some("theirs"));
    let log = places(&[team, listed(2, "design", true), listed(2, "", false)]);
    index.take_places(&home, log.places());
    assert_eq!(index.find(&crate::sample::room_id(2)).map(|s| s.team.as_str()), Some(""), "no longer the team's, still here");
    assert_eq!(index.channels_of(&home).len(), 1);
}

/// A member of a team listed another conversation of this person in it: it moved into the team, and leaving the team erased it.
#[test]
fn a_conversation_that_was_here_before_stays_outside_the_team_that_lists_it() {
    let home = crate::sample::room_id(1);
    let mine = crate::sample::room_id(2);
    let mut index = Index::default();
    index.put(Space::new(&home, SpaceKind::Channel, "general"));
    index.put(Space::new(&mine, SpaceKind::Channel, "family"));
    let log = places(&[Entry::place(place::TEAM, "Harbour", "", None, true, 0), listed(2, "work", true)]);
    assert!(index.take_places(&home, log.places()).is_empty());
    assert_eq!(index.find(&mine).map(|s| (s.title.as_str(), s.team.as_str())), Some(("family", "")));
    assert_eq!(index.drop_team(&home), vec![home]);
}

#[test]
fn only_the_link_of_a_meeting_is_one() {
    let (room, secret) = (crate::sample::room_id(7), crate::sample::room_id(907));
    assert!(read_meet_link(&format!("{MEET_PREFIX}{room}#{secret}")).is_some());
    for other in ["file:///etc/passwd", "smb://host/share", "https://example.org/", "azlin://chat/x#y", "", "azlin://meet/", "azlin://meet/x"] {
        assert!(read_meet_link(other).is_none(), "{other}");
    }
}

#[test]
fn a_conversation_kept_before_the_flag_counts_as_not_registered() {
    let kept = r#"{"id":"r1","kind":"channel","title":"general"}"#;
    let space: Space = serde_json::from_str(kept).expect("an older file is read");
    assert_eq!(space.registered, "");
    assert!(!serde_json::to_string(&space).expect("text").contains("registered"));
}
