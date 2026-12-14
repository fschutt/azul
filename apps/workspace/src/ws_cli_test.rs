use super::*;
use crate::has_id;

#[test]
fn the_line_has_its_box_and_a_button_that_copies_it() {
    let _words = crate::l10n::in_english();
    let dom = command(&RefAny::new(()), "a-command", "azproxy site list --network main");
    assert!(has_id(&dom, "a-command"));
    assert!(has_id(&dom, "a-command-copy"));
}
