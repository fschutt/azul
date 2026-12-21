//! The picture of a tooltip: its rounded corners, its rule and its text.

use azul_core::geom::LogicalRect;

use super::*;
use crate::placement::FloatingPlacement;

const CHIP: ColorU = ColorU::rgb(40, 50, 60);
const RULE: ColorU = ColorU::rgb(200, 10, 10);

fn look() -> TooltipLook {
    TooltipLook {
        background: CHIP,
        text: ColorU::rgb(255, 255, 255),
        border: RULE,
        border_width: 1.0,
        radius: 4.0,
        font_size: 12.0,
        padding_x: 8.0,
        padding_y: 4.0,
        shadow: true,
    }
}

fn pixel(picture: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * picture.width() + x) * 4) as usize;
    let data = picture.data();
    [data[at], data[at + 1], data[at + 2], data[at + 3]]
}

#[test]
fn the_edge_is_a_rule_with_round_corners_and_the_middle_stays() {
    for dpi in [1.0_f32, 2.0] {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (width, height) = ((60.0 * dpi) as u32, (24.0 * dpi) as u32);
        let mut picture = AzulPixmap::new(width, height).expect("a picture");
        picture.fill(CHIP.r, CHIP.g, CHIP.b, 255);
        draw_edge(&mut picture, &look(), dpi);
        assert_eq!(pixel(&picture, 0, 0), [0, 0, 0, 0], "the corner is not part of it");
        assert_eq!(pixel(&picture, width - 1, height - 1), [0, 0, 0, 0]);
        assert_eq!(pixel(&picture, width / 2, 0), [RULE.r, RULE.g, RULE.b, 255], "the rule");
        assert_eq!(pixel(&picture, 0, height / 2), [RULE.r, RULE.g, RULE.b, 255]);
        assert_eq!(pixel(&picture, width / 2, height / 2), [CHIP.r, CHIP.g, CHIP.b, 255]);
        // Premultiplied: no channel is brighter than the pixel is there.
        for px in picture.data().chunks_exact(4) {
            assert!(px[..3].iter().all(|channel| *channel <= px[3]), "{px:?}");
        }
    }
}

#[test]
fn without_a_font_there_is_no_picture() {
    let tip = TooltipView {
        text: "Saves the file".into(),
        placement: FloatingPlacement::tooltip(LogicalRect::zero()),
        look: look(),
        opacity: 1.0,
    };
    let fonts = rust_fontconfig::FcFontCache::default();
    assert!(render_tooltip(&fonts, &tip, 1.0, LogicalSize::new(800.0, 600.0)).is_none());
}
