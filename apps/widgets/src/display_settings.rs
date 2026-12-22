//! The "Display settings" section: what the user's own settings (the system's text size, bold text,
//! increased contrast, reduced motion, reduced transparency, differentiate without color) do to a
//! page, and nothing else.
//!
//! No line of this file reads a setting. The text grows because the engine multiplies every font
//! size by the user's scale; the borders and the text are read at higher contrast because the
//! painters ask the contrast setting; the frosted panel is opaque because the transparency effects
//! are off. The only code that answers a setting is a media query: the lines of the "What this
//! window reads" list ("Active system accessibility settings") are hidden until the setting that names them is on, and the glyphs of the
//! status chips appear with `differentiate-without-color`.
//!
//! The same file runs on a desktop, an emulator and a Simulator (the system's settings change under
//! it; `set_system_accessibility` of the E2E ops says them without touching the system).

use azul::{prelude::*, str::String as AzString, widgets::*};

use crate::{captioned, keep, section, words::Words};

/// The language the window speaks: two Fluent keys of the DOM (translated into the system's language by
/// the layout pass, and again in place when the system's language changes), and the tag the page was built
/// for (the readout; reading it declares that `layout()` depends on the language).
fn language_block(locale: &str) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px;")
        .with_child(
            Dom::create_span_with_text(AzString::tr("language-greeting"))
                .with_css("font-size: 16px; font-weight: bold; color: system:text;"),
        )
        .with_child(
            Dom::create_span_with_text(AzString::tr("language-explanation"))
                .with_css("font-size: 13px; color: system:secondary-text;"),
        )
        .with_child(
            Dom::create_span_with_text(format!("language of this window: {locale}"))
                .with_css("font-size: 12px; color: system:tertiary-text;"),
        )
}

/// The section's state. Lives in `Showcase::display`: the sample box of the "Edges, rings and rules" row is an ordinary
/// check box, so its value is kept where every other check box of the page keeps its own (the page is rebuilt from the
/// host's state at every layout, and a box built from a literal would snap back).
#[derive(Debug, Clone, Copy)]
pub(crate) struct DisplayDemo {
    /// Whether the sample box is ticked.
    box_checked: bool,
}

impl Default for DisplayDemo {
    fn default() -> Self {
        Self { box_checked: true }
    }
}

/// A line that is there only while `query` (the inside of `@media (..)`) holds. Every feature names its value
/// (`prefers-reduced-motion: reduce`, not the bare `(prefers-reduced-motion)`): a media query the parser does not
/// understand has no condition, and a block without a condition applies always.
fn read_by(query: &str, words: &str) -> Dom {
    Dom::create_span_with_text(words).with_css(format!(
        "display: none; font-size: 13px; color: system:text; margin-bottom: 2px; \
         @media ({query}) {{ display: block; }}"
    ))
}

/// The settings this window reads, one line each while it is on.
fn what_this_window_reads(w: &Words) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; min-height: 18px;")
        .with_child(
            Dom::create_span_with_text(w.say("display-reads-none")).with_css(
                "font-size: 13px; color: system:secondary-text; margin-bottom: 2px; \
                 @media (min-text-scale: 1.01) { display: none; } \
                 @media (prefers-bold-text: bold) { display: none; } \
                 @media (prefers-contrast: more) { display: none; } \
                 @media (prefers-reduced-motion: reduce) { display: none; } \
                 @media (prefers-reduced-transparency: reduce) { display: none; } \
                 @media (differentiate-without-color: active) { display: none; }",
            ),
        )
        .with_child(read_by("min-text-scale: 1.01", &w.say("display-reads-text-larger")))
        .with_child(read_by("min-text-scale: 1.3", &w.say("display-reads-text-1-3")))
        .with_child(read_by("min-text-scale: 2", &w.say("display-reads-text-2")))
        .with_child(read_by("prefers-bold-text: bold", &w.say("display-reads-bold")))
        .with_child(read_by("prefers-contrast: more", &w.say("display-reads-contrast")))
        .with_child(read_by("forced-colors: active", &w.say("display-reads-forced-colors")))
        .with_child(read_by("prefers-reduced-motion: reduce", &w.say("display-reads-motion")))
        .with_child(read_by("prefers-reduced-transparency: reduce", &w.say("display-reads-transparency")))
        .with_child(read_by("differentiate-without-color: active", &w.say("display-reads-differentiate")))
        .with_child(read_by("screen-reader: active", &w.say("display-reads-screen-reader")))
}

/// Text at four sizes, a box that is sized in px and one that is sized by its text.
fn text_samples() -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 6px;")
        .with_child(
            Dom::create_span_with_text("Heading, 24 px")
                .with_css("font-size: 24px; font-weight: bold; color: system:text;"),
        )
        .with_child(Dom::create_span_with_text("Body text, 16 px").with_css("font-size: 16px; color: system:text;"))
        .with_child(
            Dom::create_span_with_text("Secondary text, 13 px")
                .with_css("font-size: 13px; color: system:secondary-text;"),
        )
        .with_child(
            Dom::create_span_with_text("Small print, 11 px")
                .with_css("font-size: 11px; color: system:tertiary-text;"),
        )
        // sized in px: it does not grow, and the text inside is clipped by it only if it outgrows it
        .with_child(
            Dom::create_div()
                .with_css(
                    "width: 160px; height: 28px; border: 1px solid system:separator; \
                     border-radius: 4px; padding: 0 8px; display: flex; align-items: center;",
                )
                .with_child(
                    Dom::create_span_with_text("A box of 160 x 28 px")
                        .with_css("font-size: 12px; color: system:text;"),
                ),
        )
        // sized by its text: it grows with it
        .with_child(
            Dom::create_div()
                .with_css(
                    "min-height: 28px; height: auto; width: 160px; border: 1px solid system:separator; \
                     border-radius: 4px; padding: 4px 8px; display: flex; align-items: center;",
                )
                .with_child(
                    Dom::create_span_with_text("A box that follows its text")
                        .with_css("font-size: 12px; color: system:text;"),
                ),
        )
}

/// A frosted panel over a strip of colour: a translucent fill and a blur behind it.
fn frosted_panel() -> Dom {
    Dom::create_div()
        .with_css(
            "position: relative; height: 112px; border-radius: 8px; overflow: hidden; \
             background: linear-gradient(90deg, #d4402f, #f2b134 50%, #2f6fd4);",
        )
        .with_child(
            Dom::create_div()
                .with_css(
                    "position: absolute; left: 24px; right: 24px; top: 20px; bottom: 20px; \
                     border-radius: 8px; padding: 10px 14px; \
                     background: rgba(255, 255, 255, 0.40); backdrop-filter: blur(8px);",
                )
                .with_child(
                    Dom::create_span_with_text(
                        "A frosted panel: translucent over a blur. With the transparency effects \
                         off it is an opaque fill and no blur.",
                    )
                    .with_css("font-size: 14px; color: #14161a;"),
                ),
        )
}

/// Chrome whose edges are light: a card, a ring, a rule, a button, a check box.
fn controls(data: &RefAny, demo: &DisplayDemo, theme: UiTheme) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 14px; align-items: center;")
        .with_child(
            Dom::create_div()
                .with_css(
                    "padding: 8px 12px; border-radius: 6px; background: #f1f2f4; \
                     border: 1px solid #d6d9de; color: #3d4350; font-size: 13px;",
                )
                .with_child(Dom::create_span_with_text("A card with a light edge")),
        )
        .with_child(
            Dom::create_div()
                .with_css(
                    "padding: 8px 12px; border-radius: 6px; background: transparent; \
                     box-shadow: 0 0 0 2px #c9d3e6; color: #3d4350; font-size: 13px;",
                )
                .with_child(Dom::create_span_with_text("A ring")),
        )
        .with_child(Button::create("A button").with_theme(theme).dom())
        .with_child(
            CheckBox::create(demo.box_checked)
                .with_accessibility_name("A checked box")
                .with_on_toggle(data.clone(), on_sample_box)
                .with_theme(theme)
                .dom(),
        )
}

/// The sample box was toggled: the value is the host's, as for every check box of the page.
extern "C" fn on_sample_box(mut data: RefAny, _: CallbackInfo, state: CheckBoxState) -> Update {
    keep(&mut data, |s| s.display.box_checked = state.checked)
}

/// One status chip: a coloured fill, its word, and a glyph that comes with
/// `differentiate-without-color` (colour alone must not carry the meaning).
fn chip(word: &str, glyph: &str, fill: &str, ink: &str, edge_when_colourless: &str) -> Dom {
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; padding: 3px 10px; \
             border-radius: 10px; background: {fill}; color: {ink}; font-size: 13px; \
             border: 1px solid {fill}; \
             @media (differentiate-without-color: active) {{ border: 1px {edge_when_colourless} {ink}; }}"
        ))
        .with_child(Dom::create_span_with_text(format!("{glyph} ")).with_css(
            "display: none; @media (differentiate-without-color: active) { display: inline; }",
        ))
        .with_child(Dom::create_span_with_text(word))
}

fn status_chips() -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 10px;")
        .with_child(chip("Saved", "\u{2713}", "system:success", "system:success-text", "solid"))
        .with_child(chip("Failed", "\u{2715}", "system:danger", "system:danger-text", "dashed"))
        .with_child(chip("Pending", "\u{2026}", "system:warning", "system:warning-text", "dotted"))
}

/// The section's card.
pub(crate) fn display_settings_section(
    data: &RefAny,
    demo: &DisplayDemo,
    theme: UiTheme,
    readout: &str,
    locale: &str,
    w: &Words,
) -> Dom {
    section(
        "Display settings",
        vec![
            captioned(
                "The preferences of this window",
                Dom::create_span_with_text(readout)
                    .with_css("font-size: 12px; color: system:secondary-text;"),
            ),
            captioned(&w.say("caption-display-reads"), what_this_window_reads(w)),
            captioned(&w.say("caption-display-text"), text_samples()),
            captioned(&w.say("caption-display-transparency"), frosted_panel()),
            captioned(&w.say("caption-display-contrast"), controls(data, demo, theme)),
            captioned(&w.say("caption-display-chips"), status_chips()),
            captioned(&w.say("caption-display-language"), language_block(locale)),
        ],
    )
}
