//! The picture of a tooltip, for the shells that draw it themselves (X11, Wayland): the text on the
//! chip of its [`TooltipLook`].

use azul_core::geom::LogicalSize;
use azul_css::props::basic::ColorU;

use super::{render_wrapped_text_to_pixmap, AzulPixmap};
use crate::{
    placement::tooltip_text_width,
    tooltip::{TooltipLook, TooltipView},
};

/// `tip` at `dpi_factor` device pixels per logical px, its text wrapped at the tooltip's width (less
/// on a `screen` too narrow for it) and never taller than the screen. Premultiplied, and transparent
/// outside the rounded corners. `None` without a font to draw it with.
#[must_use]
pub fn render_tooltip(
    fonts: &rust_fontconfig::FcFontCache,
    tip: &TooltipView,
    dpi_factor: f32,
    screen: LogicalSize,
) -> Option<AzulPixmap> {
    let look = &tip.look;
    let text_size = LogicalSize::new(
        tooltip_text_width(screen.width, look.padding_x),
        (screen.height - look.padding_y - look.padding_y).max(1.0),
    );
    let mut picture = render_wrapped_text_to_pixmap(
        fonts,
        tip.text.as_str(),
        look.font_size,
        look.text,
        look.background,
        (look.padding_x, look.padding_y),
        dpi_factor,
        text_size,
    )?;
    draw_edge(&mut picture, look, dpi_factor);
    Some(picture)
}

/// Draw the rule along the edge and take the corners off.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)] // a tooltip's pixels
fn draw_edge(picture: &mut AzulPixmap, look: &TooltipLook, dpi_factor: f32) {
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let (w, h) = (width as f32, height as f32);
    let radius = (look.radius * dpi_factor).clamp(0.0, w.min(h) / 2.0);
    let rule = (look.border_width * dpi_factor).max(0.0);
    if radius <= 0.0 && rule <= 0.0 {
        return;
    }
    let depth = radius.max(rule).ceil() as usize + 1;
    let ColorU { r, g, b, .. } = look.border;
    let border = [f32::from(r), f32::from(g), f32::from(b)];
    let pixels = picture.data_mut();
    for y in 0..height {
        let inner_row = y >= depth && y + depth < height;
        for x in 0..width {
            if inner_row && x >= depth && x + depth < width {
                continue;
            }
            // How far the pixel's middle is outside the rounded box (negative inside).
            let qx = (x as f32 + 0.5 - w / 2.0).abs() - (w / 2.0 - radius);
            let qy = (y as f32 + 0.5 - h / 2.0).abs() - (h / 2.0 - radius);
            let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let covered = (0.5 - outside).clamp(0.0, 1.0);
            let on_rule = (outside + rule + 0.5).clamp(0.0, 1.0) * rule.min(1.0);
            let at = (y * width + x) * 4;
            for (channel, border) in border.iter().enumerate() {
                let chip = f32::from(pixels[at + channel]);
                pixels[at + channel] = (((border - chip) * on_rule + chip) * covered).round() as u8;
            }
            pixels[at + 3] = (255.0 * covered).round() as u8;
        }
    }
}

#[cfg(test)]
#[path = "tooltip_test.rs"]
mod tooltip_test;
