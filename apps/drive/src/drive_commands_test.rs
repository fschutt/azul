use super::*;

fn ids(list: &Commands<Act>) -> Vec<&str> {
    list.all().map(|(_, command)| command.id.as_str()).collect()
}

fn main_of(list: &Commands<Act>) -> &str {
    list.main_command().map_or("", |command| command.id.as_str())
}

/// The two rare ways to a drive are both there; Buy and Connect are the tiles above them.
#[test]
fn add_drive_has_its_rare_ways_behind_the_dots() {
    let _words = crate::l10n::in_english();
    let list = crate::ui_add_drive::other_ways();
    assert_eq!(ids(&list), ["__azdrive_add_choice_claim", "__azdrive_add_choice_operators"]);
    assert!(list.buttons().is_empty(), "nothing beside the dots");
}

/// A page with a code is kept in three ways, and the page of a contact's share has ids of its own.
#[cfg(feature = "encryption")]
#[test]
fn a_recovery_page_is_kept_in_three_ways() {
    let _words = crate::l10n::in_english();
    let kit = recovery::paper_commands(Which::Shown);
    assert_eq!(ids(&kit), ["__azdrive_kit_save", "__azdrive_kit_print", "__azdrive_kit_usb"]);
    assert_eq!(main_of(&kit), "__azdrive_kit_save");
    let share = recovery::paper_commands(Which::Share(2));
    assert_eq!(ids(&share), ["__azdrive_share_save_2", "__azdrive_share_print_2", "__azdrive_share_usb_2"]);
    assert_ne!(kit.box_id(), share.box_id());
}

/// A contact makes a key, takes the share for it, then helps: the button follows, and all three stay.
#[cfg(feature = "encryption")]
#[test]
fn a_contacts_button_is_the_next_door() {
    use crate::recovery_health::HeldShare;
    let _words = crate::l10n::in_english();
    let held = |sealed: &str| HeldShare { key_id: String::from("k"), label: String::from("Lena"), sealed: sealed.to_string(), split: String::new(), made: 1, received: None };
    for (held, main) in [
        (vec![], "__azdrive_contact_be"),
        (vec![held("")], "__azdrive_contact_take"),
        (vec![held("sealed"), held("")], "__azdrive_contact_take"),
        (vec![held("sealed")], "__azdrive_contact_help"),
    ] {
        let list = recovery_contacts::contact_commands(&held);
        assert_eq!(main_of(&list), main);
        assert_eq!(ids(&list).len(), 3);
    }
}
