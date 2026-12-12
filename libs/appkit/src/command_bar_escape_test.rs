//! Escape in the bar: two presses leave it. The first clears the line (that closes the popup and ends a search), the second gives the
//! keyboard back to the view.

use super::*;

static COMMANDS: [Command; 2] = [Command::new("bold", 1).title("Bold"), Command::new("border", 2).title("Border")];

fn ctx() -> Ctx<'static> {
    Ctx::plain(Registry::new(&COMMANDS, false, DEFAULT_MAX_COMMANDS))
}

#[test]
fn escape_in_a_command_clears_the_bar_and_closes_the_popup_and_the_next_one_gives_the_keyboard_back() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    assert!(bar.popup_open());
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Clear, "one press: the line goes");
    assert_eq!(bar.text(), "");
    assert!(!bar.popup_open(), "and the popup with it");
    assert_eq!(bar.mode(), Mode::Search);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Blur, "two presses leave the bar");
}

#[test]
fn escape_in_a_bare_slash_clears_it_too() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/", &ctx);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Clear);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Blur);
}

#[test]
fn escape_after_a_press_outside_closed_the_popup_clears_the_line_in_one_press() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    bar.close_popup();
    assert!(!bar.popup_open());
    assert_eq!(bar.text(), "/bo", "a press outside keeps the text");
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Clear);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Blur);
}

#[test]
fn the_arrows_are_the_fields_when_a_press_outside_closed_the_popup() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    bar.close_popup();
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Pass);
}

#[test]
fn typing_after_a_press_outside_opens_the_popup_again() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    bar.close_popup();
    bar.set_text("/bol", &ctx);
    assert!(bar.popup_open());
}

#[test]
fn escape_in_a_search_clears_it_and_the_next_one_gives_the_keyboard_back() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("budget", &ctx);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Clear);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Blur);
}
