//! What a confirmation or a name box starts.

use super::*;

#[test]
fn deleting_a_folder_or_all_of_it_starts_the_delete_of_the_server() {
    let folder = Ask::DeleteFolder {
        folder: String::from("Work"),
        display: String::from("Work"),
    };
    assert_eq!(
        action_of(&folder),
        Some(ImapAction::DeleteFolder {
            folder: String::from("Work")
        })
    );
    let all = Ask::DeleteAll {
        folder: String::from("inbox"),
        display: String::from("Inbox"),
        uids: vec![1, 2, 3],
        in_trash: false,
    };
    assert_eq!(
        action_of(&all),
        Some(ImapAction::Delete {
            folder: String::from("inbox"),
            uids: vec![1, 2, 3]
        })
    );
    let name = Ask::Name {
        rename: None,
        text: String::from("x"),
    };
    assert_eq!(action_of(&name), None, "a name box asks for a name, not a yes");
}

#[test]
fn a_name_starts_a_new_folder_or_a_rename_and_a_bad_name_is_asked_again() {
    let new = Ask::Name {
        rename: None,
        text: String::from("Work/2027"),
    };
    assert_eq!(
        named(&new),
        Ok(ImapAction::CreateFolder {
            name: String::from("Work/2027")
        })
    );
    let rename = Ask::Name {
        rename: Some(String::from("Work")),
        text: String::from("Büro"),
    };
    assert_eq!(
        named(&rename),
        Ok(ImapAction::RenameFolder {
            folder: String::from("Work"),
            name: String::from("Büro")
        })
    );
    for bad in ["", "   ", "a*b", "50%"] {
        let ask = Ask::Name {
            rename: None,
            text: bad.to_string(),
        };
        assert!(named(&ask).is_err(), "{bad:?}");
    }
}

#[test]
fn delete_in_the_trash_is_asked_about_and_deletes_the_chosen_messages() {
    let chosen = Ask::DeleteForGood {
        folder: String::from("trash"),
        uids: vec![4],
    };
    assert_eq!(
        action_of(&chosen),
        Some(ImapAction::Delete {
            folder: String::from("trash"),
            uids: vec![4]
        })
    );
}
