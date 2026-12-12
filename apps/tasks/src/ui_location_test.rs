//! The title of the Home band: the plain mapping, no window.

use super::*;

#[test]
fn the_big_line_of_the_band_is_the_selected_tasks_title() {
    let place = nav::place_of("Tasks", "Azlin launch", "Design");
    assert_eq!(title_of(&place, Some("Write the brief")), "Write the brief");
}

#[test]
fn with_no_task_selected_the_big_line_is_the_name_of_the_place() {
    let in_group = nav::place_of("Tasks", "Azlin launch", "Design");
    assert_eq!(title_of(&in_group, None), "Design");
    let smart = nav::place_of("Tasks", "", "Today");
    assert_eq!(title_of(&smart, None), "Today");
}
