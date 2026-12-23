use crate::ask::AiError;
use crate::limits::Note;

#[test]
fn every_error_has_a_key_the_app_can_speak() {
    let note = Note { key: "ai-limit-ram", asked: 1, used: 0 };
    for e in [AiError::NoModel, AiError::Cancelled, AiError::TooLarge(note), AiError::Backend("x".to_string())] {
        assert!(e.key().starts_with("ai-error-"));
    }
}
