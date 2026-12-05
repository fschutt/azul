//! The table of the bar's commands and what its words run.

use azul_appkit::command_bar_rules;

use super::*;

#[test]
fn the_table_has_no_problem_the_kit_can_name() {
    assert_eq!(command_bar_rules::check(&BAR), Vec::<String>::new());
}

#[test]
fn every_row_has_an_icon_a_title_and_one_action_and_runs_something() {
    let mut seen: Vec<usize> = Vec::new();
    for row in &BAR {
        assert!(!row.icon.is_empty(), "{} has no icon", row.name);
        assert!(row.title.starts_with("azcontacts-"), "{} has no title key", row.name);
        assert!(!seen.contains(&row.action), "{} repeats an action", row.name);
        seen.push(row.action);
        let words = match row.args {
            Args::Choice(choices) => choices[0],
            _ => "",
        };
        assert!(action_of(row.action, words).is_ok(), "{} runs nothing", row.name);
    }
}

#[test]
fn a_number_after_call_or_mail_names_the_place_in_the_list_from_one() {
    assert_eq!(action_of(id::CALL, ""), Ok(Action::Call(0)));
    assert_eq!(action_of(id::CALL, "2"), Ok(Action::Call(1)));
    assert_eq!(action_of(id::MAIL, " 3 "), Ok(Action::Mail(2)));
    assert_eq!(action_of(id::CALL, "0"), Err("azcontacts-bar-number"));
    assert_eq!(action_of(id::CALL, "home"), Err("azcontacts-bar-number"));
}

#[test]
fn the_sort_words_are_the_two_orders_and_nothing_else() {
    assert_eq!(action_of(id::SORT, "first"), Ok(Action::Sort(SortBy::First)));
    assert_eq!(action_of(id::SORT, "Last"), Ok(Action::Sort(SortBy::Last)));
    assert_eq!(action_of(id::SORT, "middle"), Err("azcontacts-bar-sort-word"));
    assert_eq!(action_of(999, ""), Err("azcontacts-bar-unknown"));
}

#[test]
fn the_commands_that_act_on_the_selected_contact_wait_while_none_is_selected() {
    for name in ["edit", "favorite", "call", "mail", "share", "delete", "export contact"] {
        let row = BAR.iter().find(|r| r.name == name).expect("a row");
        assert!(needs_contact(row.action), "{name}");
    }
    for name in ["new contact", "import", "duplicates", "sort", "all", "export list", "settings"] {
        let row = BAR.iter().find(|r| r.name == name).expect("a row");
        assert!(!needs_contact(row.action), "{name}");
    }
}
