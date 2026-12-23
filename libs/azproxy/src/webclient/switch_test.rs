use azul_storage::testing::TempDir;

use super::*;

const NOW: u64 = 1_800_000_000;

#[test]
fn the_switch_is_kept_as_a_word_and_what_cannot_be_read_is_off() {
    let dir = TempDir::new("azproxy-switch");
    let store = Store::new(dir.path().join("site"));
    assert_eq!(load(&store), Told { switch: Switch::On, clean: 0 }, "nobody said anything");
    for switch in Switch::ALL {
        let told = take(&store, Order::Set(switch), NOW).unwrap();
        assert_eq!((told, load(&store)), (Told { switch, clean: 0 }, told));
        assert_eq!(std::fs::read_to_string(file_of(&store)).unwrap(), format!("{}\n", switch.word()));
    }
    for order in Order::ALL {
        assert_eq!(Order::of_word(order.word()), Some(order));
    }
    for wrong in ["", "perhaps", "on off", "clean", "on 1 2", "on -1"] {
        std::fs::write(file_of(&store), wrong).unwrap();
        assert_eq!(load(&store), Told { switch: Switch::Off, clean: 0 }, "{wrong:?}");
    }
    assert_eq!((Order::of_word("OFF"), Order::of_word("clean 1")), (None, None));
}

#[test]
fn a_clean_start_has_a_number_that_only_rises_and_the_other_words_leave_it() {
    let dir = TempDir::new("azproxy-switch-clean");
    let store = Store::new(dir.path().join("site"));
    take(&store, Order::Set(Switch::Reload), NOW).unwrap();
    assert_eq!(take(&store, Order::Clean, NOW).unwrap(), Told { switch: Switch::Reload, clean: NOW });
    // A browser that was away since before the clean start must not find its number again.
    for switch in Switch::ALL {
        assert_eq!(take(&store, Order::Set(switch), NOW + 5).unwrap(), Told { switch, clean: NOW });
        assert_eq!(load(&store), Told { switch, clean: NOW });
    }
    assert_eq!(take(&store, Order::Clean, NOW - 100).unwrap().clean, NOW + 1, "the clock of the owner was put back");
    // Nobody knows the number of before.
    std::fs::write(file_of(&store), "on what").unwrap();
    assert_eq!(take(&store, Order::Set(Switch::On), NOW + 9).unwrap(), Told { switch: Switch::On, clean: NOW + 9 });
}
