use super::*;

#[test]
fn a_field_in_a_form_row_takes_the_row_beside_its_label_and_the_whole_row_when_the_row_stacks() {
    let css = field_style();
    assert!(css.starts_with("flex-grow: 1; min-width: 0px;"), "{css}");
    // the block of the narrow window: the label over the field, as the rows of the kit stack (azul_appkit::look::NARROW)
    let narrow = css.split(NARROW).nth(1).expect("a block for the narrow window");
    assert!(narrow.contains("width: 100%"), "{css}");
}
