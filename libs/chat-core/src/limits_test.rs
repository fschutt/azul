use super::*;

#[test]
fn a_long_message_is_cut_at_a_character_and_says_so() {
    let (text, cap) = cap_message(&"ä".repeat(MAX_MESSAGE_BYTES));
    assert!(text.len() <= MAX_MESSAGE_BYTES && text.chars().all(|c| c == 'ä'));
    assert_eq!(cap.map(|c| c.limit), Some(Limit::Message));
    let (short, none) = cap_message("  hello \n");
    assert_eq!((short.as_str(), none), ("hello", None));
}

#[test]
fn a_name_loses_control_characters_and_is_cut() {
    let (name, cap) = cap_name(&format!("A\u{0}da\n{}", "x".repeat(200)));
    assert!(name.starts_with("Ada") && name.len() <= MAX_NAME_BYTES);
    assert_eq!(cap.map(|c| c.limit), Some(Limit::Name));
    assert_eq!(cap_name("  Ben ").0, "Ben");
}

#[test]
fn a_group_and_a_channel_hold_their_own_number_of_people() {
    assert!(room_for_one_more(MAX_GROUP_PEOPLE - 1, false).is_ok());
    assert_eq!(room_for_one_more(MAX_GROUP_PEOPLE, false).unwrap_err().limit, Limit::GroupPeople);
    assert!(room_for_one_more(MAX_GROUP_PEOPLE, true).is_ok());
    assert_eq!(room_for_one_more(MAX_CHANNEL_PEOPLE, true).unwrap_err().allowed, MAX_CHANNEL_PEOPLE);
}

#[test]
fn a_file_travels_inline_up_to_its_limit() {
    assert!(fits_inline(MAX_INLINE_BYTES as u64));
    assert!(!fits_inline(MAX_INLINE_BYTES as u64 + 1));
}
