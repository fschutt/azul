use azul_storage::testing::TempDir;

use super::*;

#[test]
fn the_switch_is_kept_as_a_word_and_what_cannot_be_read_is_off() {
    let dir = TempDir::new("azproxy-switch");
    let store = Store::new(dir.path().join("site"));
    assert_eq!(load(&store), Switch::On, "nobody said anything");
    for switch in Switch::ALL {
        save(&store, switch).unwrap();
        assert_eq!(load(&store), switch);
        assert_eq!(Switch::of_word(switch.word()), Some(switch));
    }
    for wrong in ["", "perhaps", "on off"] {
        std::fs::write(file_of(&store), wrong).unwrap();
        assert_eq!(load(&store), Switch::Off, "{wrong:?}");
    }
    assert_eq!(Switch::of_word("OFF"), None);
}
