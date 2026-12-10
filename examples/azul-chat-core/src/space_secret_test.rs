//! A chat link carries an invite secret of 52 characters (CRYPTO-D1-16); a link made before has
//! 26 and is still read.

use super::*;

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const OLD_SECRET: &str = "k7qz2m9x4c8v1b6n3r5t0w2y8p";
const SECRET: &str = "5s7fhd3kx1zq9nvvn9qz1xk3dhf7s5bb5s7fhd3kx1zq9nvvn9qz";

#[test]
fn a_link_with_a_secret_of_260_bits_is_read_and_one_of_130_bits_still_is() {
    assert_eq!(read_chat_link(&chat_link(ROOM, SECRET)), Some((ROOM.to_string(), Some(SECRET.to_string()))));
    assert_eq!(read_chat_link(&chat_link(ROOM, OLD_SECRET)), Some((ROOM.to_string(), Some(OLD_SECRET.to_string()))));
    let shouted = format!("AZLIN://CHAT/{}#k={}", ROOM.to_uppercase(), SECRET.to_uppercase());
    assert_eq!(read_chat_link(&shouted), Some((ROOM.to_string(), Some(SECRET.to_string()))), "the prefix k=, and the room and the secret in any case");
}

#[test]
fn a_secret_of_another_length_is_no_secret_and_the_link_is_a_knock() {
    for len in [1, 25, 27, 51, 53, 78] {
        let secret = SECRET.chars().cycle().take(len).collect::<String>();
        assert_eq!(read_chat_link(&chat_link(ROOM, &secret)), Some((ROOM.to_string(), None)), "{len} characters");
    }
    let with_u = format!("{}u", &SECRET[..51]);
    assert_eq!(read_chat_link(&chat_link(ROOM, &with_u)), Some((ROOM.to_string(), None)), "u is not in the alphabet");
}
