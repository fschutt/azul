use super::*;

#[test]
fn only_a_whole_answer_is_one() {
    assert_eq!(read("120 nothing\n"), Some((120, Found::Nothing)));
    assert_eq!(read("120 something"), Some((120, Found::Something)));
    for bad in ["", "120", "nothing", "x nothing", "120 ", "120 nothing left", "-1 nothing", "120 passed"] {
        assert_eq!(read(bad), None, "{bad:?}");
    }
}

#[test]
fn a_program_that_is_not_the_one_of_the_set_up_gets_no_answer_and_that_is_no_nothing() {
    assert_eq!(left(), Left::Programs);
}
