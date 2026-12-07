//! The first two rows of the Home band.

use super::*;

#[test]
fn over_the_list_a_selected_task_is_the_big_row_under_the_shown_list_and_its_count() {
    let place = nav::place_of("Tasks", "Azlin launch", "Design");
    assert_eq!(rows_of(&place, Some("Write the brief"), 7), ("Design \u{b7} 7".to_string(), "Write the brief".to_string()));
}

#[test]
fn with_no_task_the_rows_are_the_last_crumb_and_the_name() {
    let in_group = nav::place_of("Tasks", "Azlin launch", "Design");
    assert_eq!(rows_of(&in_group, None, 7), ("Azlin launch".to_string(), "Design".to_string()));
    let smart = nav::place_of("Tasks", "", "Today");
    assert_eq!(rows_of(&smart, None, 3), ("Tasks".to_string(), "Today".to_string()));
}
