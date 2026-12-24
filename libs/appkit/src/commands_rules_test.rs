//! One list of commands: what is a button, what is behind the "...", what the context menu holds, and how a choice is drawn.

use super::{picker_for, Command, Commands, Held, Mark, Picker, Row, Weight, MOST_SEGMENTS, SEGMENT_LETTERS_PHONE};

fn command(id: &str) -> Command<u8> {
    Command::new(id, id, "edit", 0)
}

fn names(rows: &[Row<'_, u8>]) -> Vec<String> {
    rows.iter()
        .map(|row| match row {
            Row::Command(_, command) => command.id.clone(),
            Row::Group(group) => format!("{} >", group.label),
            Row::Line => String::from("---"),
        })
        .collect()
}

fn server() -> Commands<u8> {
    Commands::of("server-1", "Mail server").main(command("check")).with(command("change")).danger(command("remove"))
}

#[test]
fn the_main_command_is_the_button_and_the_rest_is_behind_the_dots() {
    let list = server();
    assert_eq!(list.button().map(|c| c.id.as_str()), Some("check"));
    assert_eq!(names(&list.behind_the_dots()), ["change", "---", "remove"]);
}

#[test]
fn the_context_menu_holds_every_command() {
    assert_eq!(names(&server().whole_menu()), ["check", "change", "---", "remove"]);
}

#[test]
fn whatever_is_no_button_is_behind_the_dots() {
    for list in [server(), Commands::of("a", "A").with(command("one")).with(command("two")), Commands::of("a", "A").danger(command("remove")), Commands::of("a", "A").with(command("one")), server().sign(command("again"))] {
        let button = list.button().map(|c| c.id.clone());
        let menu = names(&list.behind_the_dots());
        for (_, command) in list.all() {
            assert!(button.as_deref() == Some(command.id.as_str()) || list.signs().iter().any(|sign| sign.id == command.id) || menu.contains(&command.id), "{} is nowhere", command.id);
        }
    }
}

#[test]
fn what_takes_something_away_is_never_a_button() {
    let alone = Commands::of("a", "A").danger(command("remove"));
    assert!(alone.button().is_none());
    assert_eq!(names(&alone.behind_the_dots()), ["remove"], "no line where nothing stands before it");
}

#[test]
fn a_single_command_needs_no_menu() {
    let one = Commands::of("a", "A").with(command("open"));
    assert_eq!(one.button().map(|c| c.id.as_str()), Some("open"));
    assert!(one.behind_the_dots().is_empty());
    assert!(Commands::<u8>::of("a", "A").is_empty());
}

#[test]
fn a_sign_stands_beside_the_button_and_in_the_context_menu() {
    let list = server().sign(command("again"));
    assert_eq!(names(&list.behind_the_dots()), ["change", "---", "remove"]);
    assert_eq!(names(&list.whole_menu()), ["check", "again", "change", "---", "remove"]);
    let beside = Commands::of("a", "A").sign(command("again")).with(command("open"));
    assert!(beside.button().is_none(), "with a sign the only other command is behind the dots");
    assert_eq!(names(&beside.behind_the_dots()), ["open"]);
}

#[test]
fn a_second_main_command_loses_nothing() {
    let list = Commands::of("a", "A").main(command("first")).main(command("second"));
    assert_eq!(list.main_command().map(|c| c.id.as_str()), Some("second"));
    assert_eq!(names(&list.behind_the_dots()), ["first"]);
}

#[test]
fn the_first_reason_stays() {
    let held = command("remove").held_while(true, "in-use").held_while(true, "busy").held_while(false, "never");
    assert_eq!(held.held, Held::Because(String::from("in-use")));
    assert_eq!(command("remove").held_while(false, "busy").held, Held::No);
}

#[test]
fn danger_comes_last_whatever_the_order() {
    let list = Commands::of("a", "A").danger(command("remove")).with(command("open")).main(command("check"));
    let weights: Vec<Weight> = list.all().map(|(weight, _)| weight).collect();
    assert_eq!(weights, [Weight::Main, Weight::Usual, Weight::Danger]);
}

#[test]
fn the_parts_of_a_menu_have_one_line_between_them_and_none_at_the_ends() {
    let list = Commands::of("a", "A").line().with(command("one")).line().line().with(command("two")).line().group("every", vec![command("ten").marked(true), command("never").marked(false)]).danger(command("remove"));
    assert_eq!(names(&list.whole_menu()), ["one", "---", "two", "---", "every >", "---", "remove"]);
    assert!(list.find("never").is_some(), "what is in the choice is a command too");
    assert!(Commands::of("a", "A").with(command("one")).group("every", vec![command("ten")]).button().is_none(), "with a choice the one command is behind the dots");
    assert_eq!((command("a").mark, command("a").marked(true).mark, command("a").marked(false).mark), (Mark::None, Mark::Chosen, Mark::Open));
}

#[test]
fn a_choice_is_segments_only_while_it_fits_and_something_is_chosen() {
    assert_eq!(picker_for(&["Table", "Text"], Some(0), false), Picker::Segments);
    assert_eq!(picker_for(&["Table", "Text"], None, false), Picker::List);
    assert_eq!(picker_for(&["Table", "Text"], Some(7), false), Picker::List);
    let many = vec!["a"; MOST_SEGMENTS + 1];
    assert_eq!(picker_for(&many, Some(0), false), Picker::List);
    let long = "x".repeat(SEGMENT_LETTERS_PHONE);
    assert_eq!(picker_for(&[long.as_str(), "y"], Some(0), true), Picker::List);
    assert_eq!(picker_for(&[long.as_str(), "y"], Some(0), false), Picker::Segments);
}
