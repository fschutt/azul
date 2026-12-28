//! The picture of a tooltip: its rounded corners, its rule and its text.

use azul_core::geom::LogicalRect;

use super::*;
use crate::placement::FloatingPlacement;

const CHIP: ColorU = ColorU::rgb(40, 50, 60);
const RULE: ColorU = ColorU::rgb(200, 10, 10);
const SCREEN: LogicalSize = LogicalSize { width: 800.0, height: 600.0 };

fn picture(text: &str, dpi: f32, screen: LogicalSize) -> AzulPixmap {
    let tip = TooltipView {
        text: text.into(),
        placement: FloatingPlacement::tooltip(LogicalRect::zero()),
        look: TooltipLook {
            background: CHIP,
            text: ColorU::rgb(255, 255, 255),
            border: RULE,
            border_width: 1.0,
            radius: 4.0,
            font_size: 12.0,
            padding_x: 8.0,
            padding_y: 4.0,
            shadow: true,
        },
        opacity: 1.0,
    };
    let fonts = FontManager::new(rust_fontconfig::FcFontCache::build()).expect("the fonts");
    render_tooltip(&fonts, &tip, dpi, screen).expect("a picture")
}

fn pixel(picture: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * picture.width() + x) * 4) as usize;
    let data = picture.data();
    [data[at], data[at + 1], data[at + 2], data[at + 3]]
}

/// The columns of the chip's inside that hold a pixel of the text.
fn inked_columns(picture: &AzulPixmap) -> usize {
    (3..picture.width() - 3)
        .filter(|&x| {
            (3..picture.height() - 3).any(|y| pixel(picture, x, y)[1] > 150)
        })
        .count()
}

#[test]
fn the_edge_is_a_rule_with_round_corners_and_the_middle_stays() {
    // (With a text: without a line the chip is its padding, and its round corners meet in the middle of each side.)
    for (dpi, inside) in [(1.0_f32, 5), (2.0, 10)] {
        let picture = picture("Save", dpi, SCREEN);
        let (width, height) = (picture.width(), picture.height());
        assert_eq!(pixel(&picture, 0, 0)[3], 0, "the corner is not part of it");
        assert_eq!(pixel(&picture, width / 2, 0), [RULE.r, RULE.g, RULE.b, 255], "the rule");
        assert_eq!(pixel(&picture, 0, height / 2), [RULE.r, RULE.g, RULE.b, 255]);
        assert_eq!(pixel(&picture, inside, height / 2), [CHIP.r, CHIP.g, CHIP.b, 255]);
        // Premultiplied: no channel is brighter than the pixel is there.
        for px in picture.data().chunks_exact(4) {
            assert!(px[..3].iter().all(|channel| *channel <= px[3]), "{px:?}");
        }
    }
}

/// The letters are letters: thin strokes with the chip between them. The tip was drawn with the first
/// font the system named, each letter a filled box, 12 of 13 columns bright.
#[test]
fn a_tooltip_has_letters_and_is_as_wide_as_they_are() {
    let (none, short, long) =
        (picture("", 1.0, SCREEN), picture("Save", 1.0, SCREEN), picture("Save the whole file", 1.0, SCREEN));
    assert_eq!(inked_columns(&none), 0);
    let inked = inked_columns(&short);
    assert!(inked > 4, "{inked} columns with ink");
    assert!(
        short.width() < long.width() && long.width() < 250,
        "as wide as its text: {} and {}",
        short.width(),
        long.width()
    );
    // In the rows between the top and the bottom of the letters, less than half of the pixels are
    // bright. Filled boxes instead of letters would cover about 12 of 13 pixels. The whole height
    // counts, because one row alone can cross the bar of every "e" in "Save the whole file".
    let (from, to) = (long.width() / 16, long.width() - long.width() / 16);
    let inked_rows: Vec<usize> = (3..long.height() - 3)
        .map(|y| (from..to).filter(|&x| pixel(&long, x, y)[1] > 150).count())
        .filter(|&bright| bright > 0)
        .collect();
    let bright: usize = inked_rows.iter().sum();
    let pixels = inked_rows.len() * (to - from) as usize;
    assert!(bright * 2 < pixels, "{bright} of {pixels} pixels between the top and the bottom of the text are bright");
}

#[test]
fn a_long_tooltip_wraps_and_a_low_screen_cuts_it() {
    let text = "Select a file to move it to another folder of this drive ".repeat(8);
    let (line, whole) = (picture("Select", 1.0, SCREEN), picture(&text, 1.0, SCREEN));
    assert!(whole.height() > 3 * line.height(), "{} against {}", whole.height(), line.height());
    #[allow(clippy::cast_precision_loss)] // a tooltip's pixels
    let width = whole.width() as f32;
    assert!(width <= tooltip_text_width(SCREEN.width, 8.0) + 17.0, "{width}");
    let low = picture(&text, 1.0, LogicalSize::new(800.0, 40.0));
    assert_eq!(low.height(), 40);
}

#[test]
fn a_line_break_of_the_text_is_one_of_the_tooltip() {
    let (one, two) = (picture("Open", 1.0, SCREEN), picture("Open\nSave", 1.0, SCREEN));
    assert!(two.height() > one.height() + 8, "{} and {}", two.height(), one.height());
}
