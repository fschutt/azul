//! The named styles of a document: the six chips of the Home tab's Styles group (Text, H1, H2, H3, Quote, Code, two rows of three, the
//! style of the caret's paragraph lit) and the drawer of all styles their seventh item opens, at the right of a desktop and at the
//! bottom of a phone (azul's `Preview`): one style per 40 px row, each row set in its own style at no more than 20 px. A chip or a row
//! gives the caret's paragraph its style (`ribbon::apply_style`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, PreviewOnEventCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{Preview, PreviewEvent, PreviewEventKind},
};
use azul_appkit::{edit_line::plain_toggle, l10n::label};

use crate::{
    app::{command, AppState, Command},
    commands::on_command,
    ids,
    ribbon::STYLES,
};

/// The chips of the Styles group, in the order of [`STYLES`]: the short name each shows.
pub(crate) static CHIPS: [&str; 6] = [
    "azwriter-chip-text",
    "azwriter-chip-h1",
    "azwriter-chip-h2",
    "azwriter-chip-h3",
    "azwriter-chip-quote",
    "azwriter-chip-code",
];

/// A chip is this wide and this tall, px.
pub(crate) const CHIP_W: u32 = 44;
pub(crate) const CHIP_H: u32 = 28;
/// A row of the drawer is this tall, px; its sample never larger than [`ROW_MAX_PX`].
pub(crate) const ROW_PX: u32 = 40;
pub(crate) const ROW_MAX_PX: f32 = 20.0;

/// What a chip or a row carries to its callback.
struct StyleRef {
    app: RefAny,
    index: usize,
}

/// The style of a chip: no tile; the lit one in the accent with a 2 px accent line under it, the others in the secondary ink that the
/// pointer turns into the text's.
#[must_use]
pub(crate) fn chip_css(lit: bool) -> String {
    let (ink, line) = if lit { ("system:accent", "system:accent") } else { ("system:secondary-text", "transparent") };
    format!(
        "display: flex; align-items: center; justify-content: center; box-sizing: border-box; width: {CHIP_W}px; height: {CHIP_H}px; \
         min-width: {CHIP_W}px; flex-shrink: 0; margin: 0px; padding: 0px; background: transparent; border: none; \
         border-bottom: 2px solid {line}; border-radius: 0px; color: {ink}; font-size: 13px; :hover {{ color: system:text; }}"
    )
}

fn chip(app: &RefAny, index: usize, lit: bool) -> Dom {
    let name = label(CHIPS[index]);
    plain_toggle(
        &chip_css(lit),
        label(STYLES[index].0),
        Some(lit),
        RefAny::new(StyleRef { app: app.clone(), index }),
        on_style as ButtonOnClickCallbackType,
        vec![Dom::create_span_with_text(name)],
    )
}

/// The seventh item: "All styles", the glyph that opens the drawer.
fn all_styles(app: &RefAny) -> Dom {
    plain_toggle(
        &format!("{} color: system:secondary-text;", chip_css(false)),
        label("azwriter-all-styles"),
        None,
        command(app, Command::StylesPane),
        on_command as ButtonOnClickCallbackType,
        vec![Dom::create_icon(AzString::from("expand_more")).with_css("font-size: 18px;")],
    )
}

/// The body of the Styles group: two rows of three chips, the caret's style (`lit`) marked, and "All styles" beside them.
#[must_use]
pub(crate) fn chips(app: &RefAny, lit: usize) -> Dom {
    let mut grid = Dom::create_div().with_css("display: flex; flex-direction: column; justify-content: center;");
    for first in [0, 3] {
        let mut line = Dom::create_div().with_css("display: flex; flex-direction: row; align-items: center;");
        for index in first..first + 3 {
            line.add_child(chip(app, index, index == lit));
        }
        grid.add_child(line);
    }
    Dom::create_div()
        .with_id(ids::STYLE_CHIPS)
        .with_css("display: flex; flex-direction: row; align-items: center; margin: 0px 4px;")
        .with_child(grid)
        .with_child(all_styles(app))
}

/// The CSS of a row's sample: the style's own, its size held to [`ROW_MAX_PX`].
#[must_use]
pub(crate) fn sample_css(css: &str) -> String {
    let mut out = String::new();
    for decl in css.split(';').map(str::trim).filter(|d| !d.is_empty()) {
        if let Some(px) = decl.strip_prefix("font-size:").and_then(|v| v.trim().strip_suffix("px")).and_then(|v| v.trim().parse::<f32>().ok()) {
            out.push_str(&format!("font-size: {}px; ", px.min(ROW_MAX_PX)));
        } else {
            out.push_str(decl);
            out.push_str("; ");
        }
    }
    out
}

/// The drawer of all styles, while it is open.
#[must_use]
pub(crate) fn pane(st: &AppState, app: &RefAny) -> Option<Preview> {
    if !st.styles_open {
        return None;
    }
    let lit = st.doc().map_or(0, |doc| crate::ribbon::current_style(&doc.editor));
    let close = azul_appkit::drawer::close_button("azwriter-close", app.clone(), on_close as ButtonOnClickCallbackType, st.phone);
    let mut content = Dom::create_div().with_css("display: flex; flex-direction: column; padding: 4px 0px 12px 0px;");
    for (index, (key, css)) in STYLES.iter().enumerate() {
        let sample = Dom::create_span_with_text(label(key)).with_css(format!("{} {}", crate::paginate::PAPER_TEXT_CSS, sample_css(css)));
        let ground = if index == lit { "background: system:selection-background-inactive;" } else { "" };
        content.add_child(plain_toggle(
            &format!(
                "display: flex; flex-direction: row; align-items: center; box-sizing: border-box; height: {ROW_PX}px; min-height: {ROW_PX}px; \
                 padding: 0px 16px; margin: 0px; border: none; border-radius: 0px; background: transparent; color: system:text; \
                 border-bottom: 1px solid system:separator; {ground} :hover {{ background: rgba(127, 127, 127, 0.14); }}"
            ),
            label(key),
            Some(index == lit),
            RefAny::new(StyleRef { app: app.clone(), index }),
            on_style as ButtonOnClickCallbackType,
            vec![sample],
        ));
    }
    Some(
        Preview::create(Dom::create_div(), content)
            .with_title(label("azwriter-all-styles"))
            .with_header_end(close)
            .with_dom_id(ids::STYLES_PANE)
            .with_size(st.styles_size)
            .with_open(true)
            .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType),
    )
}

extern "C" fn on_style(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((app, index)) = data.downcast_ref::<StyleRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    crate::ribbon::apply_style(app, &mut info, index)
}

extern "C" fn on_close(mut data: RefAny, _info: CallbackInfo) -> Update {
    match data.downcast_mut::<AppState>() {
        Some(mut st) => {
            st.styles_open = false;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

/// The drawer was dragged or let go: its size is kept; its foot row "Collapse" closes it as its cross does.
extern "C" fn on_preview(mut data: RefAny, _info: CallbackInfo, event: PreviewEvent) -> Update {
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if event.kind == PreviewEventKind::Collapsed {
        st.styles_open = false;
        return Update::RefreshDom;
    }
    st.styles_size = event.size;
    Update::DoNothing
}

#[cfg(test)]
#[path = "ui_styles_test.rs"]
mod ui_styles_test;
