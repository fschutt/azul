use super::*;
use crate::package::STANDARD;

fn corners(cells: &[(u32, u32)]) -> Extent {
    let mut extent = Extent::default();
    for &(row, column) in cells {
        extent.add(row, column);
    }
    extent
}

#[test]
fn the_sizes_counted_are_the_ones_of_the_reader() {
    assert_eq!(CELL_BYTES, std::mem::size_of::<calamine::Cell<calamine::Data>>() as u64);
    assert_eq!(VALUE_BYTES, std::mem::size_of::<calamine::Data>() as u64);
    assert_eq!(FORMULA_BYTES, std::mem::size_of::<String>() as u64);
}

#[test]
fn a_rectangle_goes_from_the_first_cell_to_the_last_in_any_order() {
    assert_eq!(corners(&[]).size(), (0, 0));
    assert_eq!(corners(&[(7, 3)]).size(), (1, 1));
    assert_eq!(corners(&[(9, 3), (2, 5), (4, 1)]).size(), (8, 5));
    assert_eq!(corners(&[(0, 0), (u32::MAX, u32::MAX)]).size(), (1 << 32, 1 << 32));
}

#[test]
fn the_largest_sheet_of_the_old_format_has_room_and_a_larger_one_is_named() {
    let largest = corners(&[(0, 0), (65_535, 255)]);
    assert_eq!(Room::new(&STANDARD).take_sheet(&largest, &Extent::default(), 0), Ok(()));
    let far = corners(&[(0, 0), (65_535, 65_535)]);
    let refused = Refusal::SheetTooBig { rows: 65_536, columns: 65_536, max: 22_020_096 };
    assert_eq!(Room::new(&STANDARD).take_sheet(&far, &Extent::default(), 0), Err(refused.clone()));
    assert_eq!(Room::new(&STANDARD).take_sheet(&Extent::default(), &far, 0), Err(refused));
}

#[test]
fn the_sheets_share_one_room() {
    let largest = corners(&[(0, 0), (65_535, 255)]);
    let mut room = Room::new(&STANDARD);
    assert_eq!(room.take_sheet(&largest, &Extent::default(), 0), Ok(()));
    assert_eq!(room.take_sheet(&largest, &Extent::default(), 0), Err(Refusal::TotalTooLarge { max: 840 << 20 }));
    // what does not fit takes nothing: a small sheet after it still has room
    assert_eq!(room.take_sheet(&corners(&[(0, 0), (99, 9)]), &Extent::default(), 0), Ok(()));
    assert_eq!(Room::new(&STANDARD).take_sheet(&Extent::default(), &Extent::default(), u64::MAX), Err(Refusal::TotalTooLarge { max: 840 << 20 }));
}

#[test]
fn the_room_follows_the_limit_for_old_workbooks() {
    let small = Limits { max_legacy_sheet_bytes: 1 << 20, ..STANDARD };
    assert_eq!(Room::new(&small).max_cells(), 1_835_008);
    let open = Limits { max_legacy_sheet_bytes: u64::MAX, ..STANDARD };
    assert_eq!(Room::new(&open).max_cells(), u64::MAX / CELL_BYTES, "no overflow");
}
