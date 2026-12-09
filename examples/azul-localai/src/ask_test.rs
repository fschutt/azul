use crate::ask::{AiError, Resident};
use crate::limits::Note;

#[test]
fn a_model_is_loaded_once_and_unloaded_after_it_was_idle() {
    let mut loads = 0;
    let mut slot: Resident<&str> = Resident::default();
    assert!(!slot.is_loaded());
    for now in [1000, 2000, 3000] {
        let m = slot.get_or_load(now, || -> Result<&str, ()> {
            loads += 1;
            Ok("model")
        });
        assert_eq!(m.copied(), Ok("model"));
    }
    assert_eq!(loads, 1);
    assert!(!slot.unload_if_idle(3500, 1000), "used 500 ms ago");
    assert!(slot.unload_if_idle(4000, 1000), "used 1000 ms ago");
    assert!(!slot.is_loaded());
    assert!(!slot.unload_if_idle(9999, 1000), "nothing to unload");
}

#[test]
fn a_failed_load_leaves_the_slot_empty_and_the_error_comes_back() {
    let mut slot: Resident<u8> = Resident::default();
    let r = slot.get_or_load(1, || Err("no memory"));
    assert_eq!(r.err(), Some("no memory"));
    assert!(!slot.is_loaded());
}

#[test]
fn every_error_has_a_key_the_app_can_speak() {
    let note = Note { key: "ai-limit-ram", asked: 1, used: 0 };
    for e in [AiError::NoModel, AiError::Cancelled, AiError::TooLarge(note), AiError::Backend("x".to_string())] {
        assert!(e.key().starts_with("ai-error-"));
    }
}
