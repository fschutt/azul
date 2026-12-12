//! The words of the enums, the error text and the empty directory.

use super::*;

#[test]
fn the_words_of_the_roles_are_the_ones_the_log_writes() {
    let words: Vec<&str> = [
        Role::Owner,
        Role::Admin,
        Role::GroupAdmin,
        Role::Helpdesk,
        Role::Member,
        Role::Guest,
    ]
    .iter()
    .map(|r| r.as_str())
    .collect();
    assert_eq!(words, ["owner", "admin", "group_admin", "helpdesk", "member", "guest"]);
}

#[test]
fn the_words_of_the_group_kinds() {
    assert_eq!(GroupKind::Team.as_str(), "team");
    assert_eq!(GroupKind::Department.as_str(), "department");
    assert_eq!(GroupKind::Project.as_str(), "project");
    assert_eq!(GroupKind::Everyone.as_str(), "everyone");
}

#[test]
fn a_cap_error_names_what_and_how_many() {
    let error = DirectoryError::TooMany { what: "groups", max: 10 };
    assert_eq!(error.to_string(), "more than 10 groups");
}

#[test]
fn the_empty_directory_has_nothing_and_never_changes() {
    let directory = EmptyDirectory;
    assert_eq!(directory.version(), 0);
    assert!(directory.members().is_empty());
    assert!(directory.groups().is_empty());
    assert_eq!(directory.member("anna"), None);
    assert_eq!(directory.group("g"), None);
    assert!(directory.expand("g").is_empty());
    assert!(directory.groups_of("anna").is_empty());
    assert!(!directory.is_member("anna", "g"));
    assert_eq!(directory.changes_since(0), Some(Vec::new()));
    assert_eq!(directory.changes_since(1), None);
}

#[test]
fn a_directory_can_be_used_through_the_trait_object() {
    let boxed: Box<dyn Directory> = Box::new(EmptyDirectory);
    assert_eq!(boxed.version(), 0);
}
