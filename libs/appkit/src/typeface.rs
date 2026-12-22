//! The typeface of every Azlin app (feature `azul`): Calmet UI, the face of the blog and of AzDrive's design, regular and italic.
//!
//! The app registers the faces and sets its theme's text in them ([`use_calmet`]); [`crate::ui::app_config`] does it for every app
//! that builds its configuration there, and an app that builds its own `AppConfig` calls it once. The framework keeps its own
//! defaults: the faces live in `azlin-fonts-calmet`, which the apps link and libazul does not. Calmet UI has no bold and about a
//! hundred code points, so the stack names EB Garamond after it: a character Calmet UI lacks is drawn in EB Garamond, one code point
//! at a time ([`STACK`]).

use azul::prelude::AppConfig;

/// The family name a stylesheet gives to the faces: Calmet UI.
pub const FAMILY: &str = azul_fonts_calmet::FAMILY;

/// The font stack of the apps: Calmet UI, then EB Garamond for the characters Calmet UI lacks, then the serifs a computer has.
pub const STACK: &str = azul_fonts_calmet::STACK;

/// The `font-family` declaration of a document's text (a paper, a note, a mail being written): the stack above.
pub const DOCUMENT_TEXT_CSS: &str = "font-family: \"Calmet UI\", \"EB Garamond\", \"Hoefler Text\", Georgia, serif;";

/// The declarations of a line that is a hint or a search: italic, under Flora in the stack above (the flat theme has a face of its own).
pub const HINT_TEXT_CSS: &str =
    "font-style: italic; @theme(flora) { font-family: \"Calmet UI\", \"EB Garamond\", \"Hoefler Text\", Georgia, serif; }";

/// Registers the faces on `config` and sets the theme's text in [`STACK`]. Every window of the app then draws its widgets, its
/// headings and its documents in Calmet UI.
pub fn use_calmet(config: &mut AppConfig) {
    azul_fonts_calmet::use_as_default(config);
}

#[cfg(test)]
#[path = "typeface_test.rs"]
mod typeface_test;
