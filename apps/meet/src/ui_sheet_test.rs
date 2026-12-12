use super::*;

#[test]
fn a_rooms_sheet_ends_with_leave_room_in_red_and_every_row_has_a_name_and_an_icon() {
    assert_eq!(ROOM_ROWS.last().map(|r| (r.0, r.2)), Some(("azmeet-leave-room", true)));
    assert_eq!(ROOM_ROWS.iter().filter(|r| r.2).count(), 1, "one dangerous row, the last");
    for (name, icon, _) in ROOM_ROWS.iter() {
        assert!(name.starts_with("azmeet-") && !icon.is_empty(), "{name}");
    }
    for (name, icon) in FILE_ROWS.iter() {
        assert!(name.starts_with("azmeet-") && !icon.is_empty(), "{name}");
    }
}

#[test]
fn the_rows_of_a_sheet_are_told_apart_by_their_place() {
    // the tag of a row is its place in the table: `on_sheet` indexes the same table
    assert_eq!(ROOM_ROWS.len(), 4);
    assert_eq!(FILE_ROWS.len(), 3);
}
