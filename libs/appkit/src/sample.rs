//! The sample content of an app (`--sample`, the pictures of the website) in the language of its words. The app keeps its sample in
//! English and a table of pairs beside it; a text without a pair stays as it is.

/// `text` in `language` (a tag, "de" or "de-DE"): its partner in `german`, pairs of the English and the German text, when the language
/// is German; else `text`.
#[must_use]
pub fn content(language: &str, text: &str, german: &[(&str, &str)]) -> String {
    let said = if is_german(language) { german.iter().find(|(english, _)| *english == text) } else { None };
    said.map_or(text, |(_, german)| *german).to_string()
}

/// [`content`] of a text that is there already.
pub fn say(language: &str, text: &mut String, german: &[(&str, &str)]) {
    if is_german(language) {
        *text = content(language, text, german);
    }
}

/// Whether `language` is German, of any country.
#[must_use]
pub fn is_german(language: &str) -> bool {
    language == "de" || language.starts_with("de-")
}

#[cfg(test)]
#[path = "sample_test.rs"]
mod sample_test;
