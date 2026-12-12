//! The invite secret of 260 bits across the room code (CRYPTO-D1-16): the two lengths that a link
//! can carry are the same in `invite.rs`, in `rooms.rs` (which a program without `invite.rs`
//! compiles) and in what an invite takes.

use crate::crypto::{random_secret, Invite};
use crate::invite::{is_secret, SECRET_LEN, SECRET_LEN_V1};
use crate::rooms::{read_room_link, RoomKey};
use crate::rooms;

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const OLD_SECRET: &str = "k7qz2m9x4c8v1b6n3r5t0w2y8p";

#[test]
fn the_link_reader_and_the_invite_agree_on_the_two_lengths() {
    assert_eq!(rooms::SECRET_LEN, SECRET_LEN);
    assert_eq!(rooms::SECRET_LEN_V1, SECRET_LEN_V1);
}

#[test]
fn a_new_invite_has_a_secret_of_260_bits_that_its_link_carries() {
    let invite = Invite::generate(ROOM).expect("an invite");
    assert_eq!(invite.secret().len(), SECRET_LEN);
    assert!(is_secret(invite.secret()));
    let link = rooms::link_with_secret(&format!("azlin://meet/{ROOM}"), Some(invite.secret()));
    let read = read_room_link(&link).expect("a link");
    assert_eq!(read.key, RoomKey::Id(ROOM.to_string()));
    assert_eq!(read.secret.as_deref(), Some(invite.secret()));
    // The room is registered with the key the secret derives, and the invite signs with it.
    assert_eq!(Some(invite.invite_key()), crate::invite::invite_key(ROOM, invite.secret()));
    let again = Invite::new(ROOM, invite.secret()).expect("the same invite from its secret");
    assert_eq!(again.invite_key(), invite.invite_key());
    assert_ne!(Invite::generate(ROOM).expect("another").secret(), invite.secret());
    assert_eq!(random_secret().expect("a secret").len(), SECRET_LEN);
}

#[test]
fn a_link_of_130_bits_is_read_and_opens_an_invite_but_is_never_made() {
    let link = format!("azlin://meet/{ROOM}#{OLD_SECRET}");
    assert_eq!(read_room_link(&link).and_then(|l| l.secret).as_deref(), Some(OLD_SECRET));
    let invite = Invite::new(ROOM, OLD_SECRET).expect("an old secret opens");
    assert_eq!(Some(invite.invite_key()), crate::invite::invite_key(ROOM, OLD_SECRET));
    assert_eq!(
        invite.invite_key(),
        "ccb342c6649ef79ce977c76bc83b944e778253cb1899167be279246c0f3774c1",
        "the vector the Worker's suite pins"
    );
    for _ in 0..8 {
        assert_eq!(Invite::generate(ROOM).expect("an invite").secret().len(), SECRET_LEN, "a new one is long");
    }
}

#[test]
fn a_secret_of_another_length_is_no_invite_and_no_fragment() {
    for len in [0, 1, 25, 27, 51, 53] {
        let secret = "k".repeat(len);
        assert!(Invite::new(ROOM, &secret).is_none(), "{len} characters");
        let link = format!("azlin://meet/{ROOM}#{secret}");
        assert_eq!(read_room_link(&link).and_then(|l| l.secret), None, "{len} characters");
    }
}
