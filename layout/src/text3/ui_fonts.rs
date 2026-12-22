//! The UI fonts azul bundles: EB Garamond, 400 and 700, upright and italic, for the flora theme, so that it looks the same on a
//! machine without the font.
//!
//! - Static cuts of the website's variable font (SIL OFL 1.1, the licence is beside them), made by
//!   `scripts/make_ebgaramond_ui_fonts.py`. Static, because azul reads a WOFF2's advance widths as zero, and a variable font would
//!   need an instance for each weight. 112 KB with brotli, unpacked once per process.
//! - In the FALLBACK tier of every `FontManager`: an EB Garamond that is installed wins, because it has true small caps.
//! - Latin-1 and the typographic extras ([`eb_garamond_ranges`]); another character falls back through the `font-family` list.
//! - Only what azul's own themes need stands here, because every byte is in libazul. An app registers its typeface with
//!   `AppConfig::add_font`.

use std::sync::OnceLock;

use rust_fontconfig::UnicodeRange;

/// The family flora's chrome is set in.
pub const EB_GARAMOND: &str = "EB Garamond";

/// Flora's hand, as a family list: `--font-serif` / `--font-caps`,
/// `'EB Garamond', Georgia, 'Times New Roman', serif`. The bundled face
/// first, so it holds on every machine; a character outside its slice falls
/// back per glyph through the rest.
pub static FLORA_HAND: &[&str] = &[EB_GARAMOND, "Georgia", "Times New Roman", "serif"];

/// The families the app theme whose structural theme is `theme` (`flora`
/// for `flora:green`; `None` outside every theme) sets the `system:` font
/// role `role` in, where that theme has a hand of its own - else `None`, and
/// the role takes the platform's face (`SystemFontType::get_fallback_chain`,
/// `system-ui` for the UI).
///
/// Flora writes every TEXT role in Garamond: running text (`--font-serif`)
/// and the chrome - the user's ruling for flora on the desktop, and what
/// flora.css's own UI hand (`--font-ui: 'Grenze', 'EB Garamond', Georgia,
/// serif`) renders as wherever Grenze is not installed, which is every
/// desktop: azul bundles Garamond, not Grenze. So `system:ui`, `system:serif`,
/// `system:title`, `system:menu` and `system:small` (and their bold
/// spellings) are [`FLORA_HAND`]; monospace keeps the platform's code face.
/// Every other theme (flat, native) keeps the platform's faces.
#[must_use]
pub fn theme_font_families(
    theme: Option<&str>,
    role: azul_css::system::SystemFontType,
) -> Option<&'static [&'static str]> {
    use azul_css::system::SystemFontType as Role;
    match (theme?, role) {
        ("flora", Role::Monospace | Role::MonospaceBold | Role::MonospaceItalic) => None,
        ("flora", _) => Some(FLORA_HAND),
        _ => None,
    }
}

/// The families the structural app theme `theme` sets the generic CSS family
/// `generic` in, where the theme has a hand of its own for it - else `None`,
/// and the generic stays a generic (the platform's, through the font cache).
///
/// A UA's default serif is the UA's to choose (a browser's "serif font"
/// setting), and flora's is its reading hand: under flora `serif` - what an
/// article, a book page or a mail names, and the family of text that names
/// none - is [`FLORA_HAND`] (which ends in `serif` itself, for the characters
/// the hand lacks). `sans-serif`, `monospace` and the rest stay what they are.
#[must_use]
pub fn theme_generic_families(theme: Option<&str>, generic: &str) -> Option<&'static [&'static str]> {
    match theme? {
        "flora" if generic.eq_ignore_ascii_case("serif") => Some(FLORA_HAND),
        _ => None,
    }
}

static EB_GARAMOND_REGULAR_BR: &[u8] =
    include_bytes!("../../assets/fonts/ui/EBGaramond-Regular.ttf.br");
static EB_GARAMOND_BOLD_BR: &[u8] = include_bytes!("../../assets/fonts/ui/EBGaramond-Bold.ttf.br");
static EB_GARAMOND_ITALIC_BR: &[u8] =
    include_bytes!("../../assets/fonts/ui/EBGaramond-Italic.ttf.br");
static EB_GARAMOND_BOLD_ITALIC_BR: &[u8] =
    include_bytes!("../../assets/fonts/ui/EBGaramond-BoldItalic.ttf.br");

/// `packed`, brotli-decompressed; empty if it does not decompress (the face
/// is then skipped - a font path never panics over a bundled file).
fn decompress(packed: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if brotli_decompressor::BrotliDecompress(&mut &packed[..], &mut out).is_err() {
        out.clear();
    }
    out
}

/// One bundled face: its family, its TrueType bytes, and whether it is the
/// bold cut and whether it is the italic cut (whose cmap is a little smaller:
/// [`eb_garamond_italic_ranges`]).
///
/// The cut is declared here and not read from the bytes: a font manager
/// registers every bundled face, and a parse of a whole face is what it would
/// pay for each of them in each manager. A test pins the declaration to what a
/// parse of the bytes gives.
#[derive(Debug)]
pub struct BundledUiFace {
    /// The family the face registers under ([`EB_GARAMOND`]).
    pub family: &'static str,
    /// The TrueType bytes, decompressed (empty if the bundle is damaged).
    pub bytes: Vec<u8>,
    /// The bold cut (weight 700; the others are 400).
    pub bold: bool,
    /// The italic cut.
    pub italic: bool,
}

impl BundledUiFace {
    /// The codepoints the face covers: what it is registered with, so a
    /// character it lacks falls back to the next family.
    #[must_use]
    pub fn ranges(&self) -> Vec<UnicodeRange> {
        if self.italic {
            eb_garamond_italic_ranges()
        } else {
            eb_garamond_ranges()
        }
    }
}

/// Every bundled face, decompressed on first use and kept for the process:
/// EB Garamond 400 and 700, upright and italic.
#[must_use]
pub fn bundled_ui_fonts() -> &'static [BundledUiFace] {
    // KEPT: the bundled faces decompressed once, a pure function of the embedded bytes.
    static FACES: OnceLock<Vec<BundledUiFace>> = OnceLock::new();
    FACES.get_or_init(|| {
        let face = |packed: &[u8], bold: bool, italic: bool| BundledUiFace {
            family: EB_GARAMOND,
            bytes: decompress(packed),
            bold,
            italic,
        };
        alloc::vec![
            face(EB_GARAMOND_REGULAR_BR, false, false),
            face(EB_GARAMOND_BOLD_BR, true, false),
            face(EB_GARAMOND_ITALIC_BR, false, true),
            face(EB_GARAMOND_BOLD_ITALIC_BR, true, true),
        ]
    })
}

/// The codepoints the bundled italic EB Garamond covers: the upright's
/// ([`eb_garamond_ranges`]) but the superscript one, two and three (U+00B9,
/// U+00B2, U+00B3), which the website's italic slice does not carry.
#[must_use]
pub fn eb_garamond_italic_ranges() -> Vec<UnicodeRange> {
    eb_garamond_ranges()
        .into_iter()
        .flat_map(|r| {
            if r.start == 0x00A0 && r.end == 0x00FF {
                alloc::vec![
                    UnicodeRange { start: 0x00A0, end: 0x00B1 },
                    UnicodeRange { start: 0x00B4, end: 0x00B8 },
                    UnicodeRange { start: 0x00BA, end: 0x00FF },
                ]
            } else {
                alloc::vec![r]
            }
        })
        .collect()
}

/// The codepoints the bundled EB Garamond covers (its cmap): printable
/// ASCII, Latin-1, the few Latin Extended letters and combining marks the
/// website's slice keeps, and the typographic punctuation.
#[must_use]
pub fn eb_garamond_ranges() -> Vec<UnicodeRange> {
    const RANGES: &[(u32, u32)] = &[
        (0x0020, 0x007E),
        (0x00A0, 0x00FF),
        (0x0102, 0x0102),
        (0x0131, 0x0131),
        (0x0152, 0x0153),
        (0x02BB, 0x02BC),
        (0x02C6, 0x02C6),
        (0x02DA, 0x02DA),
        (0x02DC, 0x02DC),
        (0x0300, 0x0301),
        (0x0303, 0x0304),
        (0x0308, 0x0309),
        (0x0323, 0x0323),
        (0x0329, 0x0329),
        (0x2002, 0x2002),
        (0x2009, 0x2009),
        (0x200B, 0x200B),
        (0x2013, 0x2014),
        (0x2018, 0x201A),
        (0x201C, 0x201E),
        (0x2022, 0x2022),
        (0x2026, 0x2026),
        (0x2032, 0x2033),
        (0x2039, 0x203A),
        (0x2044, 0x2044),
        (0x20AC, 0x20AC),
        (0x2122, 0x2122),
        (0x2191, 0x2191),
        (0x2193, 0x2193),
        (0x2212, 0x2212),
        (0x2215, 0x2215),
    ];
    RANGES
        .iter()
        .map(|&(start, end)| UnicodeRange { start, end })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flora_sets_every_text_role_in_garamond_and_keeps_the_code_face() {
        use azul_css::system::SystemFontType as Role;
        for role in [
            Role::Ui,
            Role::UiBold,
            Role::Title,
            Role::TitleBold,
            Role::Menu,
            Role::Small,
            Role::Serif,
            Role::SerifBold,
        ] {
            assert_eq!(theme_font_families(Some("flora"), role), Some(FLORA_HAND), "{role:?}");
            assert_eq!(theme_font_families(Some("flat"), role), None, "flat: {role:?}");
            assert_eq!(theme_font_families(None, role), None, "no theme: {role:?}");
        }
        for role in [Role::Monospace, Role::MonospaceBold, Role::MonospaceItalic] {
            assert_eq!(theme_font_families(Some("flora"), role), None, "{role:?}");
        }
        assert_eq!(FLORA_HAND.first(), Some(&EB_GARAMOND), "the bundled face first");
        assert_eq!(FLORA_HAND.last(), Some(&"serif"), "a serif to the end, as flora.css");
    }

    #[test]
    fn floras_serif_is_its_hand_and_every_other_generic_stays() {
        assert_eq!(theme_generic_families(Some("flora"), "serif"), Some(FLORA_HAND));
        assert_eq!(theme_generic_families(Some("flora"), "SERIF"), Some(FLORA_HAND));
        for generic in ["sans-serif", "monospace", "cursive", "fantasy", "system-ui"] {
            assert_eq!(theme_generic_families(Some("flora"), generic), None, "{generic}");
        }
        assert_eq!(theme_generic_families(Some("flat"), "serif"), None);
        assert_eq!(theme_generic_families(None, "serif"), None);
    }

    #[test]
    fn every_garamond_face_decompresses_to_truetype() {
        let faces = bundled_ui_fonts();
        assert_eq!(faces.len(), 4);
        for face in faces {
            assert_eq!(face.family, EB_GARAMOND);
            assert_eq!(face.bytes.get(..4), Some(&[0, 1, 0, 0][..]), "a TrueType (glyf) face");
        }
    }

    /// Running text has emphasis: the bundle is the regular and the bold,
    /// each upright and italic, so an italic run in flora's hand is a real
    /// italic and not the upright face.
    #[test]
    fn the_garamond_faces_are_the_regular_and_the_bold_upright_and_italic() {
        use rust_fontconfig::{FcWeight, PatternMatch};
        let styles: Vec<_> = bundled_ui_fonts()
            .iter()
            .map(|face| {
                let faces =
                    rust_fontconfig::FcParseFontBytes(&face.bytes, face.family).expect("parses");
                let (pattern, _) = faces.into_iter().next().expect("one face");
                (pattern.weight, pattern.italic == PatternMatch::True, face.italic)
            })
            .collect();
        assert_eq!(
            styles,
            [
                (FcWeight::Normal, false, false),
                (FcWeight::Bold, false, false),
                (FcWeight::Normal, true, true),
                (FcWeight::Bold, true, true),
            ]
        );
    }

    /// Running text has emphasis: under flora the `system:` text roles are
    /// Garamond, so an italic run needs an italic Garamond - the upright face
    /// would set the emphasis upright (azul draws no synthetic oblique).
    #[test]
    fn the_garamond_bundle_has_an_italic_regular_and_bold() {
        let italic_weights: Vec<_> = bundled_ui_fonts()
            .iter()
            .filter_map(|face| {
                let faces =
                    rust_fontconfig::FcParseFontBytes(&face.bytes, face.family).expect("parses");
                let (pattern, _) = faces.into_iter().next().expect("one face");
                (pattern.italic == rust_fontconfig::PatternMatch::True).then_some(pattern.weight)
            })
            .collect();
        assert_eq!(
            italic_weights,
            [rust_fontconfig::FcWeight::Normal, rust_fontconfig::FcWeight::Bold]
        );
    }

    #[test]
    fn the_italic_ranges_leave_out_the_superscript_figures_the_italic_lacks() {
        let covers = |ranges: &[UnicodeRange], c: u32| ranges.iter().any(|r| r.start <= c && c <= r.end);
        let upright = eb_garamond_ranges();
        let italic = eb_garamond_italic_ranges();
        for c in [0x00B2_u32, 0x00B3, 0x00B9] {
            assert!(covers(&upright, c) && !covers(&italic, c), "U+{c:04X}");
        }
        for c in (0x0020_u32..0x2216).filter(|c| ![0x00B2, 0x00B3, 0x00B9].contains(c)) {
            assert_eq!(covers(&upright, c), covers(&italic, c), "U+{c:04X}");
        }
    }
}
