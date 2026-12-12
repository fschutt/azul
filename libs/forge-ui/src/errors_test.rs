use azul_forge::error::{DoorProblem, ForgeError};

use super::*;
use crate::l10n::{in_english, DE, EN};

/// One value of every variant (and of every door problem).
fn every_error() -> Vec<ForgeError> {
    vec![
        ForgeError::Transport(String::from("x")),
        ForgeError::Unauthorized,
        ForgeError::SsoRequired { url: None, organisations: Vec::new() },
        ForgeError::RateLimited { reset_at: None, retry_after_secs: None, secondary: false },
        ForgeError::Forbidden { needed: None },
        ForgeError::NotFound,
        ForgeError::Status { status: 500, message: String::new() },
        ForgeError::Parse(String::new()),
        ForgeError::Limit(String::new()),
        ForgeError::DoorClosed(DoorProblem::Unavailable),
        ForgeError::DoorClosed(DoorProblem::NotInstalled),
        ForgeError::DoorClosed(DoorProblem::TooOld { found: String::new() }),
        ForgeError::DoorClosed(DoorProblem::NotSignedIn),
        ForgeError::DoorClosed(DoorProblem::WrongAccount { active: String::new() }),
        ForgeError::DoorClosed(DoorProblem::LoginRejected),
        ForgeError::DoorClosed(DoorProblem::WantedInput),
        ForgeError::DoorClosed(DoorProblem::Failed(String::new())),
        ForgeError::Keyring(String::new()),
        ForgeError::Store(String::new()),
        ForgeError::Cancelled,
    ]
}

#[test]
fn every_error_has_its_own_sentence_in_both_languages() {
    let errors = every_error();
    assert_eq!(errors.len(), SENTENCES.len());
    let mut keys: Vec<&str> = Vec::new();
    for error in &errors {
        let code = error.code();
        let (_, key) = SENTENCES
            .iter()
            .find(|(c, _)| *c == code)
            .unwrap_or_else(|| panic!("no sentence for {code}"));
        assert!(!keys.contains(key), "{key} is used twice");
        keys.push(key);
        assert!(EN.contains(&format!("{key} = ")), "{key} is not in English");
        assert!(DE.contains(&format!("{key} = ")), "{key} is not in German");
    }
}

#[test]
fn the_sentences_never_say_more_than_the_code() {
    let _words = in_english();
    let secret = ForgeError::Transport(String::from("https://x.example/?token=SECRET"));
    assert!(!error_text(&secret).contains("SECRET"));
    assert_eq!(error_text(&ForgeError::NotFound), "Not found, or not visible to this account.");
    assert_eq!(key_of("a code from the future"), "azforge-error-status");
}
