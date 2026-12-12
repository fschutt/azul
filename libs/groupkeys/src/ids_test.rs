use crate::ids::{Epoch, GroupId, MemberId};

#[test]
fn hex_is_thirty_two_lowercase_digits() {
    let mut bytes = [0u8; 16];
    bytes[0] = 0xAB;
    bytes[15] = 0x05;
    assert_eq!(GroupId(bytes).to_hex(), "ab000000000000000000000000000005");
    assert_eq!(MemberId(bytes).to_hex(), "ab000000000000000000000000000005");
    assert_eq!(format!("{}", GroupId(bytes)), GroupId(bytes).to_hex());
    assert!(format!("{:?}", MemberId(bytes)).starts_with("MemberId(ab"));
}

#[test]
fn an_epoch_starts_at_one_and_counts_up() {
    assert_eq!(Epoch::new(0), None);
    assert_eq!(Epoch::new(1), Some(Epoch::FIRST));
    assert_eq!(Epoch::FIRST.next().unwrap().get(), 2);
    assert!(Epoch::FIRST < Epoch::FIRST.next().unwrap());
}

#[test]
fn the_last_epoch_cannot_be_followed() {
    let err = Epoch::LAST.next().unwrap_err();
    assert_eq!(err.code(), "tree-epoch-overflow");
}
