//! The picture of a tooltip, for the shells that draw it themselves (X11, Wayland): the text on the
//! chip of its [`TooltipLook`].

use azul_core::{dom::Dom, geom::LogicalSize, styled_dom::StyledDom};
use azul_css::props::basic::{ColorU, FontRef};

use super::{paint_styled_dom, AzulPixmap, ComponentPreviewOptions};
use crate::{
    font_traits::FontManager,
    placement::tooltip_text_width,
    tooltip::{TooltipLook, TooltipView},
};

/// `tip` at `dpi_factor` device pixels per logical px, its text wrapped at the tooltip's width (less
/// on a `screen` too narrow for it) and never taller than the screen. Premultiplied, and transparent
/// outside the rounded corners.
///
/// It is a small page of its own, laid out and painted as every page is, with the fonts of the
/// window: the system's interface font, another one for a character that font lacks, right to left
/// where the text says so.
///
/// # Errors
///
/// The reason when the page cannot be laid out or painted.
pub fn render_tooltip(
    fonts: &FontManager<FontRef>,
    tip: &TooltipView,
    dpi_factor: f32,
    screen: LogicalSize,
) -> Result<AzulPixmap, String> {
    let chip = Dom::create_div()
        .with_css(&chip_css(&tip.look, screen))
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(tip.text.clone()));
    let page = StyledDom::create_from_dom(
        Dom::create_body()
            .with_css("margin: 0px; padding: 0px;")
            .with_child(chip),
    );
    let options = ComponentPreviewOptions {
        width: None,
        height: None,
        dpi_factor,
        background_color: ColorU::TRANSPARENT,
    };
    paint_styled_dom(&page, fonts, options, None)?
        .map(|(picture, _)| picture)
        .ok_or_else(|| String::from("the tooltip painted nothing"))
}

/// The chip: as wide as its text, up to the tooltip's width; the rule lies inside its padding.
fn chip_css(look: &TooltipLook, screen: LogicalSize) -> String {
    let rule = look.border_width.max(0.0);
    let (pad_x, pad_y) = ((look.padding_x - rule).max(0.0), (look.padding_y - rule).max(0.0));
    let widest = tooltip_text_width(screen.width, look.padding_x) + look.padding_x + look.padding_x;
    let mut css = format!(
        "display: inline-block; vertical-align: top; box-sizing: border-box; max-width: {widest}px; padding: {pad_y}px {pad_x}px; \
         border-radius: {}px; background: {}; color: {}; font-size: {}px; font-family: system:ui; \
         white-space: pre-line; overflow-wrap: anywhere;",
        look.radius,
        look.background.to_hash(),
        look.text.to_hash(),
        look.font_size,
    );
    if rule > 0.0 {
        css.push_str(&format!(" border: {rule}px solid {};", look.border.to_hash()));
    }
    if screen.height.is_finite() {
        css.push_str(&format!(" max-height: {}px; overflow: hidden;", screen.height.max(1.0)));
    }
    css
}

#[cfg(test)]
#[path = "tooltip_test.rs"]
mod tooltip_test;
