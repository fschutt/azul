use super::*;

fn members() -> Vec<(&'static str, &'static str)> {
    vec![("dev-me", "Me"), ("dev-anna", "Anna"), ("dev-bernd", "Bernd")]
}

fn lines() -> Vec<(usize, &'static str)> {
    vec![(1, "Is the gate green?"), (0, "Run #7 is out."), (2, "Great, publishing next."), (1, "Check the sizes first.")]
}

#[test]
fn a_sample_room_is_a_room_of_members_with_their_messages() {
    let chat = ChatRoom::sample("room-1", "4k7-29q", RoomKind::Meeting, "dev-me", &members(), &lines(), 0);
    assert_eq!(chat.state, Membership::Member, "a member: Join call works");
    assert_eq!(chat.members().count(), 3);
    assert_eq!(chat.messages().len(), 4);
    assert_eq!(chat.code, "4k7-29q");
    assert_eq!(chat.kind, RoomKind::Meeting);
    let mine: Vec<bool> = chat.messages().iter().map(|m| m.mine).collect();
    assert_eq!(mine, vec![false, true, false, false]);
    assert!(chat.member("dev-anna").is_some_and(|m| m.name == "Anna" && !m.safety_code.is_empty()));
}

#[test]
fn the_last_messages_of_the_others_are_unread() {
    let read = ChatRoom::sample("r", "c", RoomKind::Chat, "dev-me", &members(), &lines(), 0);
    assert_eq!(read.unread(), 0);
    let two = ChatRoom::sample("r", "c", RoomKind::Chat, "dev-me", &members(), &lines(), 2);
    assert_eq!(two.unread(), 2);
    // asking for more than the others wrote leaves everything of theirs unread
    let all = ChatRoom::sample("r", "c", RoomKind::Chat, "dev-me", &members(), &lines(), 99);
    assert_eq!(all.unread(), 3, "three messages of the others");
}

#[test]
fn a_sample_room_asks_no_server_and_holds_no_key() {
    let chat = ChatRoom::sample("r", "c", RoomKind::Chat, "dev-me", &members(), &lines(), 1);
    assert_eq!(chat.retry_at, u64::MAX, "its next request never comes");
    assert!(chat.keys.is_empty());
    assert!(!chat.peers_only());
}

#[test]
fn a_line_of_a_member_that_is_not_there_is_left_out_and_the_codes_differ_by_member() {
    let chat = ChatRoom::sample("r", "c", RoomKind::Chat, "dev-me", &members(), &[(9, "nobody"), (1, "hello")], 0);
    assert_eq!(chat.messages().len(), 1);
    let codes: Vec<String> = ["dev-me", "dev-anna", "dev-bernd"]
        .iter()
        .filter_map(|d| chat.member(d).map(|m| m.safety_code.clone()))
        .collect();
    assert_eq!(codes.len(), 3);
    assert!(codes[0] != codes[1] && codes[1] != codes[2], "{codes:?}");
    for code in &codes {
        assert_eq!(code.split(' ').count(), 4);
        assert!(code.split(' ').all(|g| g.len() == 5 && g.chars().all(|c| c.is_ascii_digit())), "{code}");
    }
}
