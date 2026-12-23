//! The parts of an app that a template leaves to its makers: where they are, their checksums, and where each goes in the folder of the site.
//! `azproxy template init NAME DIR --download` gets them. Nothing here makes a network call.
//!
//! What holds program code is named with its SHA-256. The language files of WordPress are made anew by their translators at any time, so they
//! have no fixed checksum: only the files with texts are taken from them (`.mo`, `.json`), never a script.

/// One download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    /// What it is, for the person.
    pub what: &'static str,
    /// `@LANGUAGE@` stands for the language.
    pub url: &'static str,
    /// None for language files.
    pub sha256: Option<&'static str>,
    pub most_bytes: u64,
    /// The folder of the zip file whose content is taken (`wordpress/`), or empty.
    pub strip: &'static str,
    /// Where it goes in the folder of the site.
    pub into: &'static str,
    /// A file of the zip that is written a second time, under the other name (both from the folder it goes to).
    pub again: Option<(&'static str, &'static str)>,
    /// The file that is written last, in the folder of the site: when it is there, so is the part.
    pub proof: &'static str,
    /// The endings that are taken; empty: all.
    pub only: &'static [&'static str],
    /// The app keeps its data in a file of its own: not for a site with a database.
    pub small: bool,
}

static WORDPRESS: [Part; 3] = [
    Part {
        what: "WordPress 7.2",
        url: "https://downloads.wordpress.org/release/wordpress-7.2.zip",
        sha256: Some("1c2cc8b25bf47aedc0bf5efcdd3188280cadab326ef40f2f90f84940517889a7"),
        most_bytes: 96 << 20,
        strip: "wordpress/",
        into: "app",
        again: None,
        proof: "app/wp-includes/version.php",
        only: &[],
        small: false,
    },
    Part {
        what: "the plugin for the small database",
        url: "https://downloads.wordpress.org/plugin/sqlite-database-integration.3.2.1.zip",
        sha256: Some("931fb6767b8296e69eb6e681725f4b194cc7faabb9b0976150553d14277bf798"),
        most_bytes: 16 << 20,
        strip: "",
        into: "app/wp-content/plugins",
        again: Some(("sqlite-database-integration/db.copy", "app/wp-content/db.php")),
        proof: "app/wp-content/db.php",
        only: &[],
        small: true,
    },
    Part {
        what: "the texts of WordPress in the language @LANGUAGE@",
        url: "https://downloads.wordpress.org/translation/core/7.2/@LANGUAGE@.zip",
        sha256: None,
        most_bytes: 16 << 20,
        strip: "",
        into: "app/wp-content/languages",
        again: None,
        proof: "app/wp-content/languages/@LANGUAGE@.mo",
        only: &[".mo", ".json"],
        small: false,
    },
];

/// The language that WordPress has without a part of its own.
pub const OWN_LANGUAGE: &str = "en_US";

/// Whether `text` can be a language of WordPress (`de_DE_formal`): it goes into an address and a file name.
#[must_use]
pub fn valid_language(text: &str) -> bool {
    let mut words = text.split('_');
    let first = words.next().is_some_and(|word| (2..=3).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase()));
    let rest: Vec<&str> = words.collect();
    first && rest.len() <= 2 && rest.iter().all(|word| (2..=20).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The parts of the template `name` for a site in `language`, whose data is in the file of the app (`small`) or in a database. None for a template that is
/// whole.
#[must_use]
pub fn of(name: &str, language: &str, small: bool) -> Option<Vec<&'static Part>> {
    (name == "wordpress").then(|| WORDPRESS.iter().filter(|part| (small || !part.small) && (part.sha256.is_some() || language != OWN_LANGUAGE)).collect())
}

/// `text` with the language in it.
#[must_use]
pub fn fill(text: &str, language: &str) -> String {
    text.replace("@LANGUAGE@", language)
}

#[cfg(test)]
#[path = "parts_test.rs"]
mod tests;
