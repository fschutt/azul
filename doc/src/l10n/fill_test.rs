use super::*;

#[test]
fn a_place_is_the_english_of_its_key() {
    assert_eq!(fill("<a href=\"#m\">{{shell-skip}}</a>"), "<a href=\"#m\">Skip to main content</a>");
    assert_eq!(fill("no places"), "no places");
    assert_eq!(fill("{{shell-skip}}{{shell-dismiss}}"), "Skip to main contentDismiss");
}

#[test]
fn a_place_can_give_the_anchors_of_a_rich_text() {
    let out = fill("<p>{{shell-footer; amdg=href=\"https://example.org/\" target=\"_blank\"}}</p>");
    assert_eq!(out, "<p><a href=\"https://example.org/\" target=\"_blank\">A.M.D.G.</a> - Azlin Project 2026</p>");
}

#[test]
#[should_panic(expected = "has a field with no `=`")]
fn a_field_with_no_equals_sign_is_refused() {
    fill("{{shell-skip; oops}}");
}
