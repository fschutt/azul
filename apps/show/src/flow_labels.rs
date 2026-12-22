//! The small labels of the flow view, in plain words: the settings of a slide (its section, its layout, its background ...) on one line over
//! the title, and the shapes and text boxes that stand free on the slide.
//!
//! - A setting is a muted icon and a word. A click goes to where it is changed: the name of a section is typed in the row over the text, the
//!   others open their tab.
//! - A text box and a shape with words show the words: a few on a label, more as a card in the width of the text.
//! - Shapes without words say nothing to a reader: several in a row are one label with their number, and a click shows them on the slide.

use azul::{
    callbacks::RefAny,
    dom::Dom,
    str::String as AzString,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces::clickable,
};

use crate::{
    app::{command, Command, START_TAB},
    commands::on_command,
    flow::truthy,
    ids,
    l10n::word,
    md_dialect::{background_from, layout_from_name, transition_from, BackgroundValue},
    md_text::read_directive_value,
    model::{Background, Color, Element, ElementKind},
    render::css_color,
};

/// The most letters a label shows on one line; a longer text, or one of several lines, is a card.
pub(crate) const LABEL_CHARS: usize = 40;

/// The most letters of a text a card shows.
const CARD_CHARS: usize = 600;

/// How a block of the document is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// As it is.
    Own,
    /// The label of this many shapes, the block's own and the ones hidden after it.
    Shapes(usize),
    /// Counted in the label before it.
    Hidden,
}

/// How each block is drawn. `free` says for each whether it is a shape or a text box that stands free, and then whether it has words. Shapes
/// without words that stand in a row, with nothing but such labels between them, are one label from two on.
#[must_use]
pub(crate) fn looks(free: &[Option<bool>]) -> Vec<Look> {
    let mut out = vec![Look::Own; free.len()];
    let mut start = 0;
    while start < free.len() {
        let len = free[start..].iter().take_while(|f| f.is_some()).count();
        let shapes: Vec<usize> = (start..start + len).filter(|&i| free[i] == Some(false)).collect();
        if let [first, rest @ ..] = shapes.as_slice() {
            if !rest.is_empty() {
                out[*first] = Look::Shapes(shapes.len());
                for &i in rest {
                    out[i] = Look::Hidden;
                }
            }
        }
        start += len.max(1);
    }
    out
}

/// `dom` and everything in it as one thing the caret goes past: no letter of it is text of the document.
#[must_use]
pub(crate) fn unselectable(mut dom: Dom) -> Dom {
    let children: Vec<Dom> = dom.children.as_ref().iter().cloned().map(unselectable).collect();
    dom.children = children.into();
    dom.with_css("user-select: none;")
}

/// The words of a free text box or shape; `None` for one without any.
#[must_use]
pub(crate) fn words_of(element: &Element) -> Option<String> {
    let text = element.body()?.text();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// `text` as a card shows it: at most [`CARD_CHARS`] letters.
#[must_use]
pub(crate) fn card_text(text: &str) -> String {
    match text.char_indices().nth(CARD_CHARS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_string(),
    }
}

/// Whether `text` fits on a label.
#[must_use]
pub(crate) fn fits_a_label(text: &str) -> bool {
    !text.contains('\n') && text.chars().count() <= LABEL_CHARS
}

/// What the label of a setting says: its icon, its words, the colours it shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Setting {
    pub icon: &'static str,
    pub text: String,
    pub colors: Vec<Color>,
}

/// The words for the setting `key` with `value`, in the window's language. One the app does not know says what was written.
#[must_use]
pub(crate) fn setting(key: &str, value: &str) -> Setting {
    let plain = |icon, text| Setting { icon, text, colors: Vec::new() };
    match key {
        "section" => plain("segment", read_directive_value(value)),
        "hidden" if truthy(value) => plain("visibility_off", t("azshow-flow-hidden")),
        "transition" => plain("animation", word("transition", transition_from(value).kind.label())),
        "layout" => match layout_from_name(value) {
            Some(layout) => plain("dashboard", word("layout", layout.label())),
            None => plain("dashboard", value.to_string()),
        },
        "background" => {
            let colors = match background_from(value) {
                Some(BackgroundValue::Ground(Background::Solid { color })) => vec![color],
                Some(BackgroundValue::Ground(Background::Gradient { from, to })) => vec![from, to],
                _ => Vec::new(),
            };
            Setting { icon: "format_color_fill", text: t("azshow-flow-background"), colors }
        }
        _ => plain("settings", format!("{key}: {value}")),
    }
}

/// The tab of the ribbon where the setting `key` is changed (an index into the tabs).
#[must_use]
pub(crate) fn tab_of(key: &str) -> usize {
    match key {
        "background" | "transition" => 3,
        "hidden" => 4,
        _ => START_TAB,
    }
}

/// The muted icon and the words of a label without a box.
fn muted(icon: &str, text: &str) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-shrink: 0; color: system:secondary-text;")
        .with_child(Dom::create_icon(icon).with_css("font-size: 15px; flex-shrink: 0; color: system:secondary-text;"))
        .with_child(
            Dom::create_p_with_text(text)
                .with_css("margin: 0px 0px 0px 5px; font-size: 12px; line-height: 20px; white-space: nowrap; color: system:secondary-text;"),
        )
}

/// The label of a setting of slide `slide`. `app` is `None` where nothing can be chosen (a file that is still opening).
#[must_use]
pub(crate) fn setting_label(app: Option<&RefAny>, slide: usize, key: &str, value: &str) -> Dom {
    let said = setting(key, value);
    let mut label = muted(said.icon, &said.text);
    for color in &said.colors {
        label.add_child(Dom::create_div().with_css(format!(
            "width: 14px; height: 14px; margin-left: 5px; border-radius: 3px; border: 1px solid system:separator; box-sizing: border-box; \
             flex-shrink: 0; background: {};",
            css_color(*color)
        )));
    }
    match app {
        Some(app) => {
            clickable(label.with_css("cursor: pointer;"), &said.text, command(app, Command::SlideSetting(slide, key.to_string())), on_command)
        }
        None => label,
    }
}

/// The label of the line that starts the second column.
#[must_use]
pub(crate) fn column_label() -> Dom {
    muted("view_column", &t("azshow-flow-column"))
}

/// The box of a label, with the ring of a chosen one: the ring is a pixel wider and the room in it a pixel less, so nothing moves.
fn boxed(css: &str, selected: bool) -> Dom {
    let edge = if selected {
        "border: 2px solid system:accent; padding: 2px 8px 2px 6px;"
    } else {
        "border: 1px solid system:separator; padding: 3px 9px 3px 7px;"
    };
    Dom::create_div().with_css(format!(
        "display: flex; flex-direction: row; flex-shrink: 1; flex-grow: 0; max-width: 100%; box-sizing: border-box; border-radius: 10px; \
         background: system:under-page-background; {edge} {css}"
    ))
}

fn sign(icon: &str, top: u32) -> Dom {
    Dom::create_icon(icon).with_css(format!("font-size: 15px; margin-top: {top}px; color: system:accent; flex-shrink: 0;"))
}

/// The label of `count` shapes without words, `first` the first of them: a click shows them on the slide.
#[must_use]
pub(crate) fn shapes_label(app: Option<&RefAny>, first: &Element, count: usize, selected: bool) -> Dom {
    let text = t_args("azshow-flow-shapes", &[("count", Arg::from(count))]);
    let label = boxed("align-items: center;", selected)
        .with_id(AzString::from(ids::bubble(first.id)))
        .with_child(sign("category", 0))
        .with_child(
            Dom::create_p_with_text(text.as_str()).with_css("margin: 0px 0px 0px 6px; font-size: 12px; line-height: 16px; white-space: nowrap;"),
        );
    match app {
        Some(app) => clickable(label.with_css("cursor: pointer;"), &text, command(app, Command::ShowSlideOf(first.id)), on_command),
        None => label,
    }
}

/// The words of a free text box or shape, as a label or a card (the box alone: the caller makes it a control).
#[must_use]
pub(crate) fn words_box(element: &Element, text: &str, selected: bool) -> Dom {
    let icon = match &element.kind {
        ElementKind::Shape { shape, .. } => shape.icon(),
        _ => "text_fields",
    };
    let id = AzString::from(ids::bubble(element.id));
    if fits_a_label(text) {
        return boxed("align-items: center;", selected).with_id(id).with_child(sign(icon, 0)).with_child(
            Dom::create_p_with_text(text).with_css("margin: 0px 0px 0px 6px; font-size: 12px; line-height: 16px; white-space: nowrap;"),
        );
    }
    let mut lines = Dom::create_div().with_css("display: flex; flex-direction: column; flex: 1 1 0px; min-width: 0px; margin-left: 8px;");
    for line in card_text(text).lines() {
        lines.add_child(Dom::create_p_with_text(line).with_css("margin: 0px; font-size: 15px; line-height: 22px; min-height: 22px;"));
    }
    boxed("align-items: flex-start; width: 100%;", selected).with_id(id).with_child(sign(icon, 4)).with_child(lines)
}

#[cfg(test)]
#[path = "flow_labels_test.rs"]
mod flow_labels_test;
