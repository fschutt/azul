use std::path::PathBuf;

use azworkspace_core::{
    groups::{day_of, GROUP_PERMISSIONS},
    groups_ops::sample_with_groups,
    limits::Limits,
};

use super::*;
use crate::{has_id, ws::Services};

fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_groups(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws
}

fn person_id(ws: &Ws, local: &str) -> String {
    ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == local)).map(|p| p.id.clone()).expect("a person")
}

fn app() -> RefAny {
    RefAny::new(())
}

// ---- what a role may do ----

#[test]
fn a_role_that_gains_or_loses_says_what_in_one_line_each() {
    let _words = crate::l10n::in_english();
    assert_eq!(role_change(Role::Member, Role::Admin), vec!["They may then: Add and remove people, Change servers and domains.".to_string()]);
    assert_eq!(role_change(Role::Admin, Role::Member), vec!["They may no longer: Add and remove people, Change servers and domains.".to_string()]);
    assert_eq!(
        role_change(Role::Owner, Role::Guest),
        vec!["They may no longer: Write shared files, Add and remove people, Change servers and domains, Choose owners.".to_string()]
    );
    assert_eq!(role_change(Role::Guest, Role::Member), vec!["They may then: Write shared files.".to_string()]);
}

#[test]
fn the_same_role_changes_nothing_and_says_so() {
    let _words = crate::l10n::in_english();
    for role in ROLES {
        assert_eq!(role_change(role, role), vec!["Permissions stay the same".to_string()], "{role:?}");
    }
}

#[test]
fn every_action_has_words_of_its_own_and_every_role_an_id_of_its_own() {
    let _words = crate::l10n::in_english();
    let mut said: Vec<String> = PERMISSIONS.iter().map(|(action, _)| t(action_words(*action))).collect();
    assert!(said.iter().all(|text| !text.starts_with("azworkspace-")), "{said:?}");
    said.sort();
    said.dedup();
    assert_eq!(said.len(), PERMISSIONS.len());
    let mut slugs: Vec<&str> = ROLES.iter().map(|role| role_slug(*role)).collect();
    slugs.sort_unstable();
    slugs.dedup();
    assert_eq!(slugs.len(), ROLES.len());
}

#[test]
fn the_roles_run_from_the_highest_down() {
    assert!(ROLES.windows(2).all(|pair| pair[0] > pair[1]));
}

// ---- the tables ----

#[test]
fn the_table_of_the_workspace_has_a_cell_per_role_and_a_higher_role_may_what_a_lower_one_may() {
    let cells = workspace_cells();
    assert_eq!(cells.len(), PERMISSIONS.len());
    for (action, row) in &cells {
        assert_eq!(row.len(), ROLES.len(), "{action:?}");
        assert!(row.windows(2).all(|pair| pair[0] || !pair[1]), "{action:?}: a lower role may what a higher one may not");
    }
    let of = |wanted: Action| cells.iter().find(|(action, _)| *action == wanted).map(|(_, row)| row.clone()).expect("a row");
    assert_eq!(of(Action::Read), vec![true, true, true, true]);
    assert_eq!(of(Action::Write), vec![true, true, true, false]);
    assert_eq!(of(Action::ManagePeople), vec![true, true, false, false]);
    assert_eq!(of(Action::ManageOwners), vec![true, false, false, false]);
}

#[test]
fn the_table_of_the_groups_is_the_table_of_the_model_with_the_deleting() {
    let cells = group_cells();
    assert_eq!(cells.len(), GROUP_PERMISSIONS.len(), "every row of the model, the deleting too");
    assert!(cells.iter().all(|(_, row)| row.len() == 4));
    let column = |at: usize| cells.iter().filter(|(_, row)| row[at]).count();
    assert_eq!(column(0), 0, "a plain member of a group changes nothing in it");
    assert_eq!(column(1), 6, "an admin of a group: add, remove, rename, move, make a group, set rules");
    assert_eq!(column(2), 10, "an owner of a group: all of it");
    assert_eq!(column(3), 10, "an admin of the workspace: all of it");
    let _words = crate::l10n::in_english();
    let delete: Vec<&(azworkspace_core::words::Words, Vec<bool>)> = cells.iter().filter(|(label, _)| crate::ws_look::say(label).to_lowercase().contains("delete")).collect();
    assert_eq!(delete.len(), 1, "one row says that an empty group is deleted");
    assert_eq!(delete[0].1, vec![false, false, true, true], "only an owner of the group and an admin of the workspace may delete it");
}

// ---- the people ----

#[test]
fn the_page_shows_the_person_chosen_and_else_the_first() {
    let mut ws = window();
    assert_eq!(open_person(&ws), Some(person_id(&ws, "anna")));
    ws.groups_ui.person = Some(person_id(&ws, "ben"));
    assert_eq!(open_person(&ws), Some(person_id(&ws, "ben")));
    ws.groups_ui.person = Some("gone@nowhere.example".to_string());
    assert_eq!(open_person(&ws), Some(person_id(&ws, "anna")), "a person who is gone is not shown");
    ws.workspace.people.clear();
    assert_eq!(open_person(&ws), None);
}

#[test]
fn the_groups_of_a_person_are_the_ones_they_were_put_into_and_everyone_is_left_out() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let names = group_names(&ws, &person_id(&ws, "ben"));
    assert!(names.contains("Engineering") && names.contains("Docs team"), "{names}");
    assert!(!names.contains("Release 2.0"), "{names}: only what was put directly");
    assert!(!names.to_lowercase().contains("everyone"), "{names}");
    let fay = ws.workspace.add_person("Fay Example", Role::Member, &Limits::default()).expect("a person").id;
    assert_eq!(group_names(&ws, &fay), "No group");
}

#[test]
fn the_card_of_a_person_has_a_chip_per_role_the_groups_and_the_button_that_removes() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let card = person_card(&ws, &app(), &person_id(&ws, "ben"));
    for id in ["workspace-person-detail", "workspace-person-role-owner", "workspace-person-role-admin", "workspace-person-role-member", "workspace-person-role-guest", "workspace-person-groups", "workspace-person-remove"] {
        assert!(has_id(&card, id), "{id}");
    }
    assert!(!has_id(&card, "workspace-person-role-ask"), "nothing is asked before a role is pressed");
}

#[test]
fn a_role_that_was_pressed_is_asked_with_a_yes_and_a_no() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.groups_ui.role_ask = Some((person_id(&ws, "ben"), Role::Admin));
    assert!(!has_id(&person_card(&ws, &app(), &person_id(&ws, "clara")), "workspace-person-role-ask"), "it is about Ben");
    let card = person_card(&ws, &app(), &person_id(&ws, "ben"));
    for id in ["workspace-person-role-ask", "workspace-person-role-yes", "workspace-person-role-no"] {
        assert!(has_id(&card, id), "{id}");
    }
}

#[test]
fn the_card_of_a_person_who_is_gone_says_nobody_is_open() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let card = person_card(&ws, &app(), "gone@nowhere.example");
    assert!(has_id(&card, "workspace-person-detail"));
    assert!(!has_id(&card, "workspace-person-remove"));
}

/// The one who made the workspace stands in the list from the start, with the role, and before anybody they add.
#[test]
fn the_one_who_made_the_workspace_stands_in_the_list() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.workspace.people.clear();
    ws.workspace.maker = Some(crate::ws::SAMPLE_ACCOUNT.to_string());
    let id = ws.actor();
    assert_eq!((open_person(&ws), is_unlisted(&ws)), (Some(id.clone()), true));
    let card = person_card(&ws, &app(), &id);
    assert!(has_id(&card, "workspace-people-your-address") && !has_id(&card, "workspace-person-remove"));
    ws.workspace.add_domain("shop.example", &Limits::default()).expect("a domain");
    ws.workspace.add_person_with_mail("Lena", "lena", "shop.example", Role::Member, &Limits::default()).expect("a person");
    assert_eq!(open_person(&ws), Some(id));
    let card = person_card(&ws, &app(), "lena@shop.example");
    assert!(has_id(&card, "workspace-person-is-me") && !has_id(&card, "workspace-person-role-why"));
    assert_eq!(whose(&ws, Whose::SomebodyElse), Whose::SomebodyElse);
    ws.drafts.whose = Some(Whose::Mine);
    assert_eq!(whose(&ws, Whose::SomebodyElse), Whose::Mine);
    ws.workspace.maker = None;
    assert_eq!(whose(&ws, Whose::Mine), Whose::SomebodyElse, "only the one who has no entry has one to add");
}

/// The last owner keeps the role: the other roles and "Remove person" are off, and the reasons stand on the card.
#[test]
fn the_card_says_why_a_button_is_off() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let card = person_card(&ws, &app(), &person_id(&ws, "anna"));
    assert!(has_id(&card, "workspace-person-role-why") && has_id(&card, "workspace-person-remove-why"));
    let card = person_card(&ws, &app(), &person_id(&ws, "ben"));
    assert!(!has_id(&card, "workspace-person-role-why") && !has_id(&card, "workspace-person-remove-why"));
}

#[test]
fn the_people_the_page_lists_are_the_people_of_the_workspace_in_the_order_they_were_added() {
    let ws = window();
    let order: Vec<&str> = ws.workspace.people.iter().filter_map(|p| p.name.split_whitespace().next()).collect();
    assert_eq!(order, ["Anna", "Ben", "Clara", "Dora", "Emil"]);
}
