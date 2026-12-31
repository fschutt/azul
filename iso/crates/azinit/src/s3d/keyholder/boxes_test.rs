//! What is sealed to this server opens here and on no other server.

use azlin_proto::keys::seal_to_b64;

use super::*;

fn sealed(to: &BoxKey, secret: &[u8]) -> String {
    seal_to_b64(&to.public_b64(), secret).unwrap()
}

#[test]
fn the_key_of_a_block_opens_with_the_key_of_this_server_alone() {
    let (own, other, block) = (BoxKey::generate(), BoxKey::generate(), BoxKey::generate());
    let row = sealed(&own, &block.secret());
    let opened = own.block_key(&row).unwrap();
    assert_eq!(opened.public_b64(), block.public_b64());
    assert!(other.block_key(&row).is_err());
}

#[test]
fn a_token_opens_with_the_key_of_this_server_alone() {
    let (own, other) = (BoxKey::generate(), BoxKey::generate());
    let row = sealed(&own, b"a token");
    assert_eq!(own.token(&row).unwrap().expose(), "a token");
    assert!(other.token(&row).is_err());
}

/// Two bytes that are no text and no key.
#[test]
fn what_is_neither_a_key_nor_a_text_is_refused() {
    let own = BoxKey::generate();
    let row = sealed(&own, &[0xff, 0xfe]);
    assert!(own.block_key(&row).is_err());
    assert!(own.token(&row).is_err());
}
