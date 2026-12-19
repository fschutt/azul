//! The typography of a document and its drawer. The Home tab's Typography group holds the four alignments, the line spacing and "More",
//! which opens the drawer "Typography" (at the right of a desktop, at the bottom of a phone) with the rare options, one per row: the
//! columns, the side notes, the line breaking, the hyphenation and the indent of a paragraph's first line. Every option is set on the
//! text of the whole document as CSS ([`Typography::css`]): the engine lays out the columns, breaks the lines of a whole paragraph
//! together, hyphenates and indents.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, CheckBoxOnToggleCallbackType, NumberInputOnValueChangeCallbackType,
        PreviewOnEventCallbackType, RefAny, SegmentedOnChangeCallbackType, Update,
    },
    dom::Dom,
    widgets::{
        CheckBox, CheckBoxState, NumberInput, NumberInputState, Preview, PreviewEvent, PreviewEventKind, Segmented, SegmentedState,
    },
};
use azul_appkit::{
    drawer::option_row,
    l10n::{label, labels},
};

use crate::{app::AppState, ids};

/// The line spacings the group's drop-down offers, as factors of the font size.
pub(crate) static LINE_SPACINGS: [f32; 4] = [1.0, 1.15, 1.5, 2.0];
/// The widest first-line indent, mm.
pub(crate) const INDENT_MAX_MM: f32 = 30.0;

/// The typography of the document's text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Typography {
    /// Columns of text, 1 to 3.
    pub columns: u8,
    /// A column at the right of the text is kept free for side notes.
    pub side_notes: bool,
    /// The lines of a whole paragraph are broken together (even spacing) instead of line by line.
    pub whole_paragraph: bool,
    pub hyphenation: bool,
    /// The indent of a paragraph's first line, mm (0: none).
    pub first_indent_mm: f32,
    /// The line spacing, an index of [`LINE_SPACINGS`].
    pub spacing: usize,
}

impl Default for Typography {
    fn default() -> Self {
        Self { columns: 1, side_notes: false, whole_paragraph: false, hyphenation: false, first_indent_mm: 0.0, spacing: 1 }
    }
}

impl Typography {
    /// The CSS the document's text gets for these options (appended to the paper's face).
    #[must_use]
    pub(crate) fn css(&self) -> String {
        let mut css = format!(
            " line-height: {}; hyphens: {}; text-wrap: {};",
            LINE_SPACINGS[self.spacing.min(LINE_SPACINGS.len() - 1)],
            if self.hyphenation { "auto" } else { "manual" },
            if self.whole_paragraph { "pretty" } else { "wrap" },
        );
        if self.first_indent_mm > 0.0 {
            css.push_str(&format!(" text-indent: {:.1}mm;", self.first_indent_mm.min(INDENT_MAX_MM)));
        }
        if self.columns > 1 {
            css.push_str(&format!(" column-count: {}; column-gap: 8mm;", self.columns.min(3)));
        }
        if self.side_notes {
            // the room of the notes: a fourth of the measure at the right of the text
            css.push_str(" padding-right: 25%; box-sizing: border-box;");
        }
        css
    }
}

/// What a control of the drawer changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Columns,
    SideNotes,
    LineBreaking,
    Hyphenation,
    Indent,
    Spacing,
}

struct OptionRef {
    app: RefAny,
    which: Setting,
}

fn data(app: &RefAny, which: Setting) -> RefAny {
    RefAny::new(OptionRef { app: app.clone(), which })
}

/// Sets option `which` of `t` from a control's `value` (an index, a 0 or 1, or mm).
pub(crate) fn set(t: &mut Typography, which: Setting, value: f32) {
    match which {
        Setting::Columns => t.columns = (value.round().clamp(0.0, 2.0) as u8) + 1,
        Setting::SideNotes => t.side_notes = value > 0.5,
        Setting::LineBreaking => t.whole_paragraph = value > 0.5,
        Setting::Hyphenation => t.hyphenation = value > 0.5,
        Setting::Indent => t.first_indent_mm = if value.is_finite() { value.clamp(0.0, INDENT_MAX_MM) } else { 0.0 },
        Setting::Spacing => t.spacing = (value.max(0.0) as usize).min(LINE_SPACINGS.len() - 1),
    }
}

/// The labels of the line spacing drop-down.
#[must_use]
pub(crate) fn spacing_labels() -> Vec<String> {
    LINE_SPACINGS.iter().map(|f| format!("{f}")).collect()
}

/// The data and the callback of the line spacing drop-down of the group.
pub(crate) fn spacing_choice(app: &RefAny) -> RefAny {
    data(app, Setting::Spacing)
}

/// A pick of the line spacing drop-down.
pub(crate) extern "C" fn on_spacing(mut data: RefAny, info: CallbackInfo, choice: usize) -> Update {
    change(&mut data, info, choice as f32)
}

/// The drawer, while it is open.
#[must_use]
pub(crate) fn pane(st: &AppState, app: &RefAny) -> Option<Preview> {
    if !st.typography_open {
        return None;
    }
    let t = st.typography;
    let phone = st.phone;
    let close = azul_appkit::drawer::close_button("azwriter-close", app.clone(), on_close as ButtonOnClickCallbackType, phone);
    let check = |which: Setting, on: bool| {
        CheckBox::create(on).with_on_toggle(data(app, which), on_check as CheckBoxOnToggleCallbackType).dom()
    };
    let content = Dom::create_div()
        .with_css("display: flex; flex-direction: column; padding: 4px 12px 12px 12px;")
        .with_child(option_row(
            "azwriter-typo-columns",
            Segmented::create(labels(&["1", "2", "3"]))
                .with_selected_index(usize::from(t.columns.clamp(1, 3) - 1))
                .with_on_change(data(app, Setting::Columns), on_segment as SegmentedOnChangeCallbackType)
                .dom(),
            phone,
        ))
        .with_child(option_row("azwriter-typo-side-notes", check(Setting::SideNotes, t.side_notes), phone))
        .with_child(option_row(
            "azwriter-typo-line-breaking",
            Segmented::create(labels(&["azwriter-typo-each-line", "azwriter-typo-whole-paragraph"]))
                .with_selected_index(usize::from(t.whole_paragraph))
                .with_on_change(data(app, Setting::LineBreaking), on_segment as SegmentedOnChangeCallbackType)
                .dom(),
            phone,
        ))
        .with_child(
            Dom::create_p_with_text(label("azwriter-typo-whole-paragraph-note"))
                .with_css("margin: 4px 0px 8px 0px; font-size: 13px; color: system:secondary-text;"),
        )
        .with_child(option_row("azwriter-typo-hyphenation", check(Setting::Hyphenation, t.hyphenation), phone))
        .with_child(option_row(
            "azwriter-typo-first-indent",
            NumberInput::create(t.first_indent_mm)
                .with_accessibility_name(label("azwriter-typo-first-indent"))
                .with_on_value_change(data(app, Setting::Indent), on_number as NumberInputOnValueChangeCallbackType)
                .dom(),
            phone,
        ));
    Some(
        Preview::create(Dom::create_div(), content)
            .with_title(label("azwriter-typography"))
            .with_header_end(close)
            .with_dom_id(ids::TYPOGRAPHY_PANE)
            .with_size(st.typography_size)
            .with_open(true)
            .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType),
    )
}

/// Option `which` of the drawer takes `value`; the document is laid out again.
fn change(data: &mut RefAny, _info: CallbackInfo, value: f32) -> Update {
    let Some((mut app, which)) = data.downcast_ref::<OptionRef>().map(|r| (r.app.clone(), r.which)) else {
        return Update::DoNothing;
    };
    match app.downcast_mut::<AppState>() {
        Some(mut st) => {
            set(&mut st.typography, which, value);
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

extern "C" fn on_check(mut data: RefAny, info: CallbackInfo, state: CheckBoxState) -> Update {
    change(&mut data, info, if state.checked { 1.0 } else { 0.0 })
}

extern "C" fn on_segment(mut data: RefAny, info: CallbackInfo, state: SegmentedState) -> Update {
    change(&mut data, info, state.selected_index as f32)
}

extern "C" fn on_number(mut data: RefAny, info: CallbackInfo, state: NumberInputState) -> Update {
    change(&mut data, info, state.number)
}

extern "C" fn on_close(mut data: RefAny, _info: CallbackInfo) -> Update {
    match data.downcast_mut::<AppState>() {
        Some(mut st) => {
            st.typography_open = false;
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
        st.typography_open = false;
        return Update::RefreshDom;
    }
    st.typography_size = event.size;
    Update::DoNothing
}

#[cfg(test)]
#[path = "ui_typography_test.rs"]
mod ui_typography_test;
