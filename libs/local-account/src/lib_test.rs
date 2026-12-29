use super::*;

#[test]
fn the_line_of_passwd_says_whether_somebody_can_type_a_password() {
    assert_eq!(status_of("ann P 2026-01-01 0 99999 7 -1\n"), HasPassword::Yes);
    assert_eq!(status_of("ann PS 2026-01-01 0 99999 7 -1 (Password set, SHA512 crypt.)\n"), HasPassword::Yes);
    for none in ["ann L 2026-01-01 0 99999 7 -1", "ann LK 1969-12-31", "ann NP"] {
        assert_eq!(status_of(none), HasPassword::No, "{none}");
    }
    for other in ["", "ann", "ann X", "passwd: Permission denied."] {
        assert_eq!(status_of(other), HasPassword::NotKnown, "{other}");
    }
}
