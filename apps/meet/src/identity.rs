//! Where AzMeet's identity seed lives (CRYPTO.md section 3). The file side and the `Source` are
//! the shared `azlin-room-core` ones (the same code AzChat uses); AzMeet adds the name of its
//! keyring entry and the words that describe a `Source` (keys of AzMeet's resources,
//! `azul_appkit::l10n`).

use azul_appkit::l10n::{t, t_args, t_text, Arg};

pub use azul_room_core::identity::{load_or_create, Source};

/// The keyring entry of AzMeet's seed (every azul app shares one keyring service, so the name
/// says the app).
pub const KEYRING_KEY: &str = "AzMeet/identity";

/// What the settings say about a [`Source`], in the window's language.
pub trait Describe {
    /// The words for where the seed lives.
    fn describe(&self) -> String;
}

impl Describe for Source {
    fn describe(&self) -> String {
        match self {
            Source::Keyring => t("azmeet-identity-keyring"),
            Source::File(path) => t_args("azmeet-identity-file", &[("path", Arg::from(path))]),
            Source::Session(why) => t_args("azmeet-identity-session", &[("why", Arg::from(t_text(why)))]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azul_appkit::phrase::Text;

    #[test]
    fn the_source_says_where_the_seed_lives() {
        assert_eq!(Source::Keyring.word(), "keyring");
        assert_eq!(Source::File(String::from("/tmp/x")).word(), "file");
        let _words = crate::l10n::in_english();
        let why = Text::from(azul_appkit::l10n::Phrase::new("azmeet-keyring-is").arg("state", "unavailable"));
        assert_eq!(
            Source::Session(why).describe(),
            "for this run only: the system keyring is unavailable"
        );
    }
}
