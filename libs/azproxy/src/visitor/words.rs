//! The words of the sign-in pages and of the mail, German and English, from `en.ftl` and `de.ftl` beside this file. Only the plain form
//! `name = text` with one place `{ $site }` is used.

/// The words of one language.
#[derive(Clone, Copy, Debug)]
pub struct Words {
    pub lang: &'static str,
    text: &'static str,
}

/// The languages, the first is the one of a visitor who asks for none of them.
pub static LANGUAGES: [Words; 2] = [Words { lang: "en", text: include_str!("en.ftl") }, Words { lang: "de", text: include_str!("de.ftl") }];

impl Words {
    /// The language that an `Accept-Language` header likes best.
    #[must_use]
    pub fn of(header: Option<&str>) -> Words {
        let mut best = (0.0f32, LANGUAGES[0]);
        for item in header.unwrap_or("").split(',').take(20) {
            let (tag, rest) = item.split_once(';').unwrap_or((item, ""));
            let quality = rest.trim().strip_prefix("q=").map_or(1.0, |text| text.trim().parse::<f32>().unwrap_or(0.0));
            let primary = tag.trim().split('-').next().unwrap_or("").to_ascii_lowercase();
            if let Some(words) = LANGUAGES.iter().find(|words| words.lang == primary) {
                if quality > best.0 {
                    best = (quality, *words);
                }
            }
        }
        best.1
    }

    /// The text of `name`, or the name itself (a test looks that none is missing).
    #[must_use]
    pub fn get(&self, name: &str) -> &'static str {
        self.all().find(|(known, _)| *known == name).map_or("", |(_, text)| text)
    }

    /// The text of `name` with the name of the site in it.
    #[must_use]
    pub fn with(&self, name: &str, site: &str) -> String {
        self.get(name).replace("{ $site }", site)
    }

    /// Every name with its text.
    pub fn all(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.text.lines().filter(|line| !line.starts_with('#')).filter_map(|line| line.split_once(" = "))
    }
}

#[cfg(test)]
#[path = "words_test.rs"]
mod tests;
