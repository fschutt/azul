use super::*;

const ROOM: &str = "abcdefghijklmnopqrstuvwxyz";

#[test]
fn only_a_link_of_a_conversation_is_taken_and_the_last_one_counts() {
    let id = azul_room_core::crypto::random_id().expect("an id");
    let (first, second) = (format!("azlin://chat/{id}"), format!("  AZLIN://chat/{id}#k=x "));
    assert_eq!(chat_link_of(&[first.clone(), second.clone()]), Some(second.trim().to_string()));
    assert_eq!(chat_link_of(&[first.clone(), format!("azlin://meet/{ROOM}")]), Some(first));
    assert_eq!(chat_link_of(&[format!("azlin://meet/{ROOM}"), String::from("https://example.com"), String::new()]), None);
    assert_eq!(chat_link_of(&[format!("azlin://chat/{id}#{}", "a".repeat(MAX_LINK_CHARS))]), None);
}
