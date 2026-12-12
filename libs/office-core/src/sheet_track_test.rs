use super::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

fn plan_of(track: &SheetTrack, now: &[&str]) -> Option<Vec<(String, Option<usize>)>> {
    track.plan(&names(now)).map(|p| p.into_iter().map(|s| (s.name, s.from)).collect())
}

fn entry(name: &str, from: Option<usize>) -> (String, Option<usize>) {
    (name.to_string(), from)
}

#[test]
fn a_workbook_nobody_changed_is_the_file() {
    let track = SheetTrack::new(&names(&["A", "B"]));
    assert_eq!(plan_of(&track, &["A", "B"]), Some(vec![entry("A", Some(0)), entry("B", Some(1))]));
    assert_eq!(track.original(), ["A", "B"]);
}

#[test]
fn a_new_sheet_is_last_and_has_no_place_in_the_file() {
    let mut track = SheetTrack::new(&names(&["A", "B"]));
    track.add();
    assert_eq!(plan_of(&track, &["A", "B", "Sheet3"]), Some(vec![entry("A", Some(0)), entry("B", Some(1)), entry("Sheet3", None)]));
    assert_eq!(track.id_at(2), Some(2));
    assert_eq!(track.index_of(2), Some(2));
}

#[test]
fn a_rename_a_delete_and_a_move_are_followed() {
    let mut track = SheetTrack::new(&names(&["A", "B", "C"]));
    track.rename(1, "Beta");
    track.move_to(2, 0);
    track.delete(2);
    // C, A, (B deleted)
    assert_eq!(plan_of(&track, &["C", "A"]), Some(vec![entry("C", Some(2)), entry("A", Some(0))]));
    assert_eq!(track.index_of(1), None, "the sheet that was deleted");
    assert_eq!(track.index_of(0), Some(1));
    assert_eq!(track.id_at(0), Some(2));
}

#[test]
fn the_identity_of_a_sheet_is_the_same_wherever_it_stands() {
    let mut track = SheetTrack::new(&names(&["A", "B"]));
    track.move_to(0, 1);
    assert_eq!((track.id_at(0), track.id_at(1)), (Some(1), Some(0)));
    track.add();
    track.delete(0);
    assert_eq!(track.index_of(0), Some(0));
    assert_eq!(track.index_of(2), Some(1));
}

#[test]
fn what_the_engine_has_must_be_what_was_expected() {
    let mut track = SheetTrack::new(&names(&["A", "B"]));
    track.rename(0, "Alpha");
    // an engine that did not rename, or renamed otherwise, or has another count
    assert_eq!(plan_of(&track, &["A", "B"]), None);
    assert_eq!(plan_of(&track, &["Alpha 2", "B"]), None);
    assert_eq!(plan_of(&track, &["Alpha"]), None);
    assert!(plan_of(&track, &["Alpha", "B"]).is_some());
}

#[test]
fn a_new_sheet_that_has_the_name_of_a_sheet_of_the_file_is_an_undo_and_not_a_plan() {
    let mut track = SheetTrack::new(&names(&["A", "B"]));
    track.delete(1);
    track.add();
    // the engine has the sheet B again (the deletion was undone): the new sheet would take its place
    assert_eq!(plan_of(&track, &["A", "B"]), None);
    assert!(plan_of(&track, &["A", "Sheet2"]).is_some());
}

#[test]
fn names_that_are_the_same_in_another_case_are_no_plan() {
    let mut track = SheetTrack::new(&names(&["A", "B"]));
    track.add();
    assert_eq!(plan_of(&track, &["A", "B", "b"]), None);
}

#[test]
fn a_command_that_names_a_sheet_that_is_not_there_breaks_the_track() {
    for step in [|t: &mut SheetTrack| t.rename(5, "x"), |t: &mut SheetTrack| t.delete(5), |t: &mut SheetTrack| t.move_to(0, 5), |t: &mut SheetTrack| t.move_to(5, 0)] {
        let mut track = SheetTrack::new(&names(&["A", "B"]));
        step(&mut track);
        assert_eq!(plan_of(&track, &["A", "B"]), None);
    }
}
