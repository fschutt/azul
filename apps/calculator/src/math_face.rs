//! AzCalc Math: the characters the calculator draws that EB Garamond's bundled slice lacks.
//!
//! Under flora the calculator is set in EB Garamond. Its slice is Latin: it has the minus, the
//! multiplication and division signs and the squares and cubes, but not the radical sign, the cube
//! root, pi, the superscript minus, the subscripts, the erase key and a few more. A text that
//! holds one of them made the layout wait for the system's fonts before the first frame. These
//! characters are cut from DejaVu Sans into one small face (`make_math_face.py`, the licence in
//! `fonts/LICENSE-DejaVu.txt`) that the app registers on its `AppConfig` and the stylesheets
//! name after EB Garamond ([`FAMILY`]).

use azul::prelude::AppConfig;

/// The family the face registers under: what a stylesheet names.
pub const FAMILY: &str = "AzCalc Math";

/// The TrueType bytes of the face.
pub static FACE: &[u8] = include_bytes!("../fonts/CalcMath-Regular.ttf");

/// The characters the face draws: what the keys, the typeset expression and the numbers hold that
/// EB Garamond's slice lacks. `make_math_face.py` cuts the same list.
pub static CHARACTERS: [char; 13] = [
    '\u{0393}', // Gamma
    '\u{03C0}', // pi
    '\u{066B}', // Arabic decimal separator
    '\u{202F}', // narrow no-break space: a group separator
    '\u{207B}', // superscript minus
    '\u{2081}', // subscript one
    '\u{2082}', // subscript two
    '\u{221A}', // square root
    '\u{221B}', // cube root
    '\u{22C5}', // dot operator
    '\u{232B}', // erase to the left: the backspace key
    '\u{25A1}', // white square: the empty place of a typeset expression
    '\u{2715}', // multiplication x: a close mark
];

/// The typefaces the app draws with and the licenses that ask for a credit, as the About says
/// them: (what, its license).
pub static CREDITS: [(&str, &str); 2] = [
    ("EB Garamond (The EB Garamond Project Authors)", "SIL Open Font License 1.1"),
    ("AzCalc Math (derived from DejaVu Sans)", "Bitstream Vera License"),
];

/// Credits the typefaces in the About of the app's `kit` ([`CREDITS`]).
pub fn credit(kit: &azul::prelude::RefAny) {
    for (what, license) in &CREDITS {
        azul_appkit::ui::add_font_credit(kit, what, license);
    }
}

/// Registers the face on the app's `config`, before the app runs: every window then draws a text
/// whose stack names [`FAMILY`] with it.
pub fn register(config: &mut AppConfig) {
    config.add_font(FAMILY, FACE.to_vec());
}

#[cfg(test)]
#[path = "math_face_test.rs"]
mod math_face_test;
