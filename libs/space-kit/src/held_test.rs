use super::*;

/// N363: a device that had no key for a held file at one moment took it for rubbish, and the manager never saw it.
#[test]
fn a_box_that_was_only_locked_is_looked_at_again() {
    let drive = || String::from("books");
    let later = [
        DriveError::Locked { drive: drive() },
        DriveError::KeyRefused { drive: drive(), reason: String::from("another key") },
        DriveError::NotArrived { key: String::from("k"), what: "the older keys of this space" },
    ];
    for error in later {
        assert_eq!(Look::of(Err(error.clone())), Ok(Look::Later), "{error}");
    }
    let rubbish = [denied("nobody who ever sent files here sent this one"), DriveError::Corrupt { key: String::from("h/x"), reason: String::from("no box") }];
    for error in rubbish {
        assert_eq!(Look::of(Err(error.clone())), Ok(Look::Seen(Seen::Rubbish)), "{error}");
    }
    let offline = DriveError::Transport(String::from("no network"));
    assert_eq!(Look::of(Err(offline.clone())), Err(offline));
}
