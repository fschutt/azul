use super::*;

#[test]
fn every_wish_comes_out_of_its_text_as_it_went_in() {
    for wish in [
        Wish::Window,
        Wish::Screen("pages".to_string()),
        Wish::Update("azwriter".to_string()),
        Wish::Deploy("/home/ada/Café & more".to_string()),
        // a folder may have a line break in its name
        Wish::Deploy("/home/ada/one\ntwo".to_string()),
        Wish::RollOut("/home/ada/blog".to_string()),
        Wish::Jobs("/home/ada/work".to_string()),
        Wish::Join("azlin://join/abc~".to_string()),
    ] {
        assert_eq!(Wish::of_text(&wish.text()), Some(wish));
    }
    assert_eq!(Wish::Window.text(), "");
}

#[test]
fn a_text_that_says_nothing_known_is_no_wish() {
    let others = ["join\nhttps://example.org", "join\nazlin://meet/abc-def-ghj", "join\nazlin://203.0.113.7:12611/abc~", "join\nazlin://join/"];
    for text in ["deploy", "deploy\n", "remove\n/home/ada", "\n", "screen\n"].into_iter().chain(others) {
        assert_eq!(Wish::of_text(text), None, "{text:?}");
    }
}
