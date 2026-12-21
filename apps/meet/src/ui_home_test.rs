use super::*;

fn row(room: &str, next: Option<u64>) -> RoomRow {
    RoomRow { room: room.to_string(), chat: next.is_none(), title: room.to_string(), detail: String::new(), next, unread: 0 }
}

#[test]
fn the_next_meetings_come_first_by_their_start_and_the_rooms_keep_their_order() {
    let rooms = [row("chat-1", None), row("late", Some(900)), row("chat-2", None), row("soon", Some(100))];
    let (next, rest) = in_order(&rooms);
    let ids = |rows: Vec<&RoomRow>| rows.iter().map(|r| r.room.clone()).collect::<Vec<_>>();
    assert_eq!(ids(next), ["soon", "late"]);
    assert_eq!(ids(rest), ["chat-1", "chat-2"]);
}

#[test]
fn more_rooms_than_the_list_holds_are_left_out() {
    let rooms: Vec<RoomRow> = (0..ROOMS_MAX + 5).map(|i| row(&format!("r{i}"), None)).collect();
    assert_eq!(in_order(&rooms).1.len(), ROOMS_MAX);
}

#[test]
fn a_long_device_name_is_cut_and_a_short_one_is_not() {
    assert_eq!(short("System default"), "System default");
    assert_eq!(short("Größeres Konferenzmikrofon USB"), "Größeres Konferenzmik\u{2026}");
}
