use azcloud_kit::devices::Role;

use super::*;

fn colleague(number: u8, name: Option<&str>) -> Colleague {
    Colleague {
        member: MemberId::from_bytes([number; 16]),
        is_me: false,
        role: Role::Member,
        stands: ColleagueStands::In,
        name: name.map(|name| Name::new(name).unwrap()),
        mail: None,
    }
}

/// Anna has two people with the name Bob, and she wants to give her files to one of them. RED when the first one in the list gets them, and when nobody
/// can be named who has no name yet.
#[test]
fn whoever_is_named_is_one_person_or_nobody() {
    let people = [colleague(0x11, Some("Bob")), colleague(0x22, Some("Bob")), colleague(0x33, Some("Carol")), colleague(0x44, None)];
    let found = |said: &str| one_of(&people, said).map(|row| row.member.to_string()[..2].to_string()).map_err(|why| why.to_string());
    assert_eq!(found("Carol"), Ok(String::from("33")));
    assert_eq!(found("44444444"), Ok(String::from("44")));
    assert_eq!(found("22222222"), Ok(String::from("22")));
    let both = found("Bob").unwrap_err();
    assert!(both.contains("11111111") && both.contains("22222222"), "{both}");
    for nobody in ["bob", "Mallory", "4444", "", "4444444x"] {
        assert!(found(nobody).is_err(), "{nobody:?}");
    }
}

/// Somebody calls himself like the number of another person. RED when he gets what is meant for her.
#[test]
fn a_name_that_looks_like_a_number_takes_nothing_from_its_owner() {
    let people = [colleague(0x11, Some("22222222")), colleague(0x22, Some("Carol"))];
    assert!(one_of(&people, "22222222").is_err());
    assert_eq!(one_of(&people, "Carol").unwrap().member, people[1].member);
}
