use super::*;
use crate::ui::NewForm;

#[test]
fn enter_in_the_name_goes_to_what_is_still_empty_and_answers_a_form_that_is_filled_in() {
    let mut team = NewForm::of(NewKind::Team);
    assert_eq!(next(&Reading::New(team.clone())), Next::Field(ids::NEW_NAME));
    team.name = String::from("Garden");
    assert_eq!(next(&Reading::New(team)), Next::Answer(Action::Create));
    assert_eq!(next(&Reading::New(NewForm::of(NewKind::Message))), Next::Field(ids::NEW_SEARCH));
    assert_eq!(next(&Reading::Join(String::from(" "))), Next::Field(ids::JOIN_FIELD));
    assert_eq!(next(&Reading::Join(String::from("azlin://chat/x"))), Next::Answer(Action::RunJoin));
    assert_eq!(next(&Reading::Conversation), Next::Nothing);
}
