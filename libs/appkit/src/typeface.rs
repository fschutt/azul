//! The typeface of every Azlin app (feature `azul`): Calmet UI, the face of the blog and of AzDrive's design, regular and italic.
//!
//! The app registers the faces and sets its theme's text in them ([`use_calmet`]); [`crate::ui::app_config`] does it for every app
//! that builds its configuration there, and an app that builds its own `AppConfig` calls it once. The framework keeps its own
//! defaults: the faces live in `azlin-fonts-calmet`, which the apps link and libazul does not. Calmet UI has no bold and about a
//! hundred code points, so the stack names EB Garamond after it: a character Calmet UI lacks is drawn in EB Garamond, one code point
//! at a time ([`STACK`]).

use azul::{css::Css, dom::Dom, prelude::AppConfig, widgets::RichBullet};

/// The family name a stylesheet gives to the faces: Calmet UI.
pub const FAMILY: &str = azul_fonts_calmet::FAMILY;

/// The font stack of the apps: Calmet UI, then EB Garamond for the characters Calmet UI lacks, then the serifs a computer has.
pub const STACK: &str = azul_fonts_calmet::STACK;

/// The `font-family` declaration of a document's text (a paper, a note, a mail being written): the stack above.
pub const DOCUMENT_TEXT_CSS: &str = "font-family: \"Calmet UI\", \"EB Garamond\", \"Hoefler Text\", Georgia, serif;";

/// The declarations of a line that is a hint or a search: italic, under Flora in the stack above (the flat theme has a face of its own).
pub const HINT_TEXT_CSS: &str =
    "font-style: italic; @theme(flora) { font-family: \"Calmet UI\", \"EB Garamond\", \"Hoefler Text\", Georgia, serif; }";

/// The rule of the bold words in a document whose text is in [`STACK`]: EB Garamond's bold. Calmet UI has no bold, so a word stayed as
/// it was when Bold was pressed. A word with a font of its own, and the inline code, keep theirs (a node's own declarations win).
/// EB Garamond stands 0.0115 em higher in its line than Calmet UI ((1.007 - 0.298 - 0.968 + 0.282) / 2, the two fonts' own heights):
/// that much lower, a line does not grow by a fraction of a pixel when one of its words becomes bold.
const BOLD_WORDS_SHEET: &str =
    ".__azul-rte-bold { font-family: \"EB Garamond\", \"Hoefler Text\", Georgia, serif; vertical-align: -0.0115em; }";

/// What the text of a document is set in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFace<'a> {
    /// The text of Flora: [`STACK`].
    Flora,
    /// The text of the flat theme, a sans serif.
    Flat,
    /// A `font-family` list of the document's own.
    Family(&'a str),
}

impl TextFace<'_> {
    /// The text of the theme.
    #[must_use]
    pub const fn of_theme(flora: bool) -> Self {
        if flora {
            Self::Flora
        } else {
            Self::Flat
        }
    }

    /// The text of the app theme `name` (`CallbackInfo::get_theme`): Flora and its colours (`flora:green`) have Flora's.
    #[must_use]
    pub fn of_theme_named(name: &str) -> Self {
        Self::of_theme(name == "flora" || name.starts_with("flora:"))
    }

    /// Whether the text is set in Calmet UI.
    #[must_use]
    pub fn is_calmet(self) -> bool {
        match self {
            Self::Flora => true,
            Self::Flat => false,
            Self::Family(list) => list
                .split(',')
                .next()
                .is_some_and(|first| first.trim().trim_matches(['"', '\'']).eq_ignore_ascii_case(FAMILY)),
        }
    }
}

/// The bullet that goes with a text in `face`: the petals with Calmet UI, else the font's own round one.
#[must_use]
pub fn bullet_of(face: TextFace<'_>) -> RichBullet {
    if face.is_calmet() {
        RichBullet::Petals
    } else {
        RichBullet::Disc
    }
}

/// `document` (the DOM of an editor whose text is in `face`) with bold words that look bold. A font with a bold of its own needs
/// nothing.
#[must_use]
pub fn with_bold_words(document: Dom, face: TextFace<'_>) -> Dom {
    if face.is_calmet() {
        document.with_component_css(Css::from_string(BOLD_WORDS_SHEET))
    } else {
        document
    }
}

/// Registers the faces on `config` and sets the theme's text in [`STACK`]. Every window of the app then draws its widgets, its
/// headings and its documents in Calmet UI.
pub fn use_calmet(config: &mut AppConfig) {
    azul_fonts_calmet::use_as_default(config);
}

#[cfg(test)]
#[path = "typeface_test.rs"]
mod typeface_test;
