//! For whom the passkeys of our own apps are made (`passkeys.rs`).

use azlin_webauthn::WebauthnError;

use super::kit::{hash, passkey_key};
use super::signed::{answer, VERIFIED};
use crate::passkeys::PasskeyParty;

/// What the passkey of the member 1 says to an entry, when this program asks it for this domain.
fn asked_by(program: &str, domain: &str) -> Result<(), WebauthnError> {
    let entry = hash(9);
    let answer = answer(1, &entry, domain, program, VERIFIED);
    passkey_key(1).said_yes(&answer, entry.as_bytes(), &PasskeyParty::of_our_apps())
}

/// Windows gives the passkey no page that asks, so our app writes the words of a page itself:
/// `https://` and the name of the domain. The text here is the one that the test of the app holds
/// (`the_client_data_is_what_a_browser_writes_for_the_relying_party`), with a challenge of 48 zeros.
#[test]
fn the_words_that_windows_writes_are_taken() {
    let written = answer(1, &hash(0), "azlin.io", "https://azlin.io", VERIFIED);
    let text = String::from_utf8(written.client_data.as_bytes().to_vec()).expect("a text");
    let zeros = "A".repeat(64);
    assert_eq!(
        text,
        format!(
            r#"{{"type":"webauthn.get","challenge":"{zeros}","origin":"https://azlin.io","crossOrigin":false}}"#
        )
    );
    assert_eq!(asked_by("https://azlin.io", "azlin.io"), Ok(()));
}

#[test]
fn the_pages_of_our_apps_are_taken() {
    for page in ["https://workspace.azlin.io", "https://drive.azlin.io"] {
        assert_eq!(asked_by(page, "azlin.io"), Ok(()), "{page}");
    }
}

/// This page shows files that somebody has shared by a link, also files of strangers. If a script in one of them ever ran
/// there, it could ask for the finger of whoever looks at the file.
#[test]
fn the_page_for_links_asks_for_no_passkey() {
    let answer = asked_by("https://open.azlin.io", "azlin.io");
    assert_eq!(answer, Err(WebauthnError::Origin));
}

/// The browser gives a passkey for `azlin.io` to every page below that name. Only the list decides which of them counts.
#[test]
fn another_name_below_azlin_io_is_refused() {
    for page in [
        "https://app.azlin.io",
        "https://pages.azlin.io",
        "https://drive.azlin.io.evil.example",
        "https://evil.example/https://drive.azlin.io",
        "https://drive.azlin.io/",
        "https://drive.azlin.io:8443",
        "http://drive.azlin.io",
        "https://DRIVE.azlin.io",
        "azlin.io",
        "",
    ] {
        assert_eq!(
            asked_by(page, "azlin.io"),
            Err(WebauthnError::Origin),
            "{page}"
        );
    }
    // A passkey that was made for another domain, and says that our page asked it.
    let foreign = asked_by("https://drive.azlin.io", "evil.example");
    assert_eq!(foreign, Err(WebauthnError::RelyingParty));
}
