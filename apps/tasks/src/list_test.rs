//! The words of the quick-add field.

use std::sync::Arc;

use azul_pim::testing::TempDir;
use azul_storage::LocalDrive;

use super::*;
use crate::{
    model::TaskList,
    views::{Smart, View},
};

fn state(view: View, phone: bool) -> (Tasks, TempDir) {
    let dir = TempDir::create();
    let mut s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), view);
    s.lists = vec![TaskList::new("a".into(), "Work".into(), 1)];
    s.phone = phone;
    (s, dir)
}

#[test]
fn a_desktop_gives_an_example_of_what_the_line_understands() {
    let _words = crate::l10n::in_english();
    let (list, _a) = state(View::List("a".to_string()), false);
    assert_eq!(quick_add_placeholder(&list), "Add to Work: \"Pay rent tomorrow 9am #home !high\"");
    let (today, _b) = state(View::Smart(Smart::Today), false);
    assert_eq!(quick_add_placeholder(&today), "Add a task: \"Pay rent tomorrow 9am #home !high\"");
}

#[test]
fn a_phone_says_only_where_the_task_goes() {
    let _words = crate::l10n::in_english();
    let (list, _a) = state(View::List("a".to_string()), true);
    assert_eq!(quick_add_placeholder(&list), "Add to Work");
    let (today, _b) = state(View::Smart(Smart::Today), true);
    assert_eq!(quick_add_placeholder(&today), "Add a task");
}
