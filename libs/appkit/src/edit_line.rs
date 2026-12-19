//! The edit line (feature `azul`): a line of text that reads like text and edits like a field.
//!
//! The standard input field is a box. A band that is about one thing (the address of the selection, the formula of a cell, the name of a
//! document) wants the thing itself on the page, with a small pencil beside it that says it can be changed. This is that line:
//!
//! - the text has no box, no border and no background, in one of three sizes ([`EditLineSize`]);
//! - a tap on the text puts the caret in it, as in any field; a tap on the pencil does the same;
//! - the owner of the line hears every change and every key through the field's own callbacks, so Enter can commit, Escape can cancel and
//!   leaving the line can commit;
//! - the field has the accessible name the owner gives, the pencil is named "Edit".
//!
//! The line keeps no state: the owner builds it again from its own.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, RefAny, TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType,
        TextInputOnVirtualKeyDownCallbackType, Update,
    },
    css::{
        Css, CssDeclaration, CssPropertyWithConditions, DynamicSelector, EventFilter, FocusEventFilter, HoverEventFilter,
        LogicalPosition, PseudoStateType,
    },
    dom::{
        AccessibilityInfo, AccessibilityRole, AccessibilityState, AttributeNameValue, AttributeType, Dom, DomId, DomNodeId, FocusTarget,
        NodeType, TabIndex,
    },
    option::OptionString,
    str::String as AzString,
    vec::{AccessibilityStateVec, CssPropertyWithConditionsVec, DomVec},
    widgets::TextInput,
};

pub use crate::edit_line_rules::{container_css, metrics, EditLineSize, Metrics, LABEL_CSS};
use crate::edit_line_rules::{
    cross_arm_background,
    search_css, search_metrics, BAND_CELL_PX, BAND_FACE_PX, BAND_GLYPH_PX, BAND_ICON_COLUMN_PX, BAND_ICON_GAP_PX, BAND_QUADRANT_GAP_PX,
    BAND_SIDE_PX, CROSS_ARM_PX, HEADING_WEIGHT, TITLE_LINE_HEIGHT_PERCENT,
};
use crate::l10n::{label, t_args, t_label, Arg};

/// A part style of a text field from inline CSS, the same in light and dark: each declaration is added again as its own dark twin, so the
/// theme adds no face of its own.
#[must_use]
pub fn bare_style(css: &str) -> CssPropertyWithConditionsVec {
    let parsed = Css::parse_inline(css);
    let mut out = Vec::new();
    for rule in parsed.rules.as_ref() {
        for declaration in rule.declarations.as_ref() {
            if let CssDeclaration::Static(property) = declaration {
                out.push(CssPropertyWithConditions::simple(property.clone()));
                out.push(CssPropertyWithConditions::dark_mode(property.clone()));
            }
        }
    }
    out.into()
}

/// [`bare_style`], and the declarations of `hint_css` for the hint of an empty field (its placeholder) only: the hint stands in the
/// ink the field is not typed in.
#[must_use]
pub fn bare_style_with_hint(css: &str, hint_css: &str) -> CssPropertyWithConditionsVec {
    let mut out = bare_style(css).as_slice().to_vec();
    let parsed = Css::parse_inline(hint_css);
    for rule in parsed.rules.as_ref() {
        for declaration in rule.declarations.as_ref() {
            if let CssDeclaration::Static(property) = declaration {
                out.push(CssPropertyWithConditions::with_condition(
                    property.clone(),
                    DynamicSelector::PseudoState(PseudoStateType::Placeholder),
                ));
            }
        }
    }
    out.into()
}

/// What the pencil needs: the DOM id of the field it puts the caret in.
struct FocusRef {
    id: String,
}

/// The pencil was tapped: the field takes the keyboard.
extern "C" fn on_pencil(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(id) = data.downcast_ref::<FocusRef>().map(|r| r.id.clone()) else {
        return Update::DoNothing;
    };
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(id.as_str()));
    if node.into_raw() != 0 {
        info.set_focus(FocusTarget::Id(DomNodeId { dom, node }));
    }
    Update::DoNothing
}

/// The line, as the owner describes it.
pub struct EditLine {
    id: String,
    text: String,
    name: String,
    placeholder: Option<String>,
    size: EditLineSize,
    monospace: bool,
    accent: bool,
    weight: u32,
    pencil: bool,
    note: Option<String>,
    measure: Option<Measure>,
    autofocus: bool,
    on_text: Option<(RefAny, TextInputOnTextInputCallbackType)>,
    on_key: Option<(RefAny, TextInputOnVirtualKeyDownCallbackType)>,
    on_focus_lost: Option<(RefAny, TextInputOnFocusLostCallbackType)>,
    leading: Vec<Dom>,
}

impl EditLine {
    /// A line with the DOM `id` of its field, showing `text`, named `name` for a screen reader (a key of the resources or words).
    #[must_use]
    pub fn create(id: &str, text: &str, name: &str) -> Self {
        Self {
            id: id.to_string(),
            text: text.to_string(),
            name: name.to_string(),
            placeholder: None,
            size: EditLineSize::Medium,
            monospace: false,
            accent: false,
            weight: 600,
            pencil: true,
            note: None,
            measure: None,
            autofocus: false,
            on_text: None,
            on_key: None,
            on_focus_lost: None,
            leading: Vec::new(),
        }
    }

    /// Buttons in front of the field, in the pencil's place (a line with them has no pencil): AzSheets' ✓ and ✗ while a cell is edited.
    #[must_use]
    pub fn with_leading(mut self, buttons: Vec<Dom>) -> Self {
        self.leading = buttons;
        self
    }

    /// The size of the line.
    #[must_use]
    pub fn with_size(mut self, size: EditLineSize) -> Self {
        self.size = size;
        self
    }

    /// Whether the text is set in a fixed-width face (an address, a formula).
    #[must_use]
    pub fn with_monospace(mut self, on: bool) -> Self {
        self.monospace = on;
        self
    }

    /// Whether the text takes the accent color (a caption that belongs to the thing below it) instead of the text color.
    #[must_use]
    pub fn with_accent(mut self, on: bool) -> Self {
        self.accent = on;
        self
    }

    /// The weight of the text, 100 to 900.
    #[must_use]
    pub fn with_weight(mut self, weight: u32) -> Self {
        self.weight = weight.clamp(100, 900);
        self
    }

    /// What an empty line says, a key of the resources or words.
    #[must_use]
    pub fn with_placeholder(mut self, text: &str) -> Self {
        self.placeholder = Some(text.to_string());
        self
    }

    /// The line takes the keyboard when it appears (a line that was asked for: its caret is in it at once).
    #[must_use]
    pub fn with_autofocus(mut self, on: bool) -> Self {
        self.autofocus = on;
        self
    }

    /// Whether the pencil stands beside the text (it does by default).
    #[must_use]
    pub fn with_pencil(mut self, on: bool) -> Self {
        self.pencil = on;
        self
    }

    /// A few words the person only reads, at the end of the line in the secondary ink (the sums of the selected cells beside their address).
    /// A line with no room left cuts them with an ellipsis; an empty note is no note.
    #[must_use]
    pub fn with_note(mut self, text: &str) -> Self {
        self.note = (!text.is_empty()).then(|| text.to_string());
        self
    }

    /// A measure behind the text, one space after it, in the size of the line (`220W` behind `1:1pp`). The field then takes the width of
    /// its text, not the rest of the line.
    #[must_use]
    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = Some(measure);
        self
    }

    /// The owner hears every change of the text.
    #[must_use]
    pub fn with_on_text(mut self, data: RefAny, callback: TextInputOnTextInputCallbackType) -> Self {
        self.on_text = Some((data, callback));
        self
    }

    /// The owner hears every key (Enter commits, Escape cancels).
    #[must_use]
    pub fn with_on_key(mut self, data: RefAny, callback: TextInputOnVirtualKeyDownCallbackType) -> Self {
        self.on_key = Some((data, callback));
        self
    }

    /// The owner hears the line lose the keyboard (leaving the line commits).
    #[must_use]
    pub fn with_on_focus_lost(mut self, data: RefAny, callback: TextInputOnFocusLostCallbackType) -> Self {
        self.on_focus_lost = Some((data, callback));
        self
    }

    /// The line as DOM: the field and the pencil in a row. `phone` picks the sizes of a phone.
    #[must_use]
    pub fn dom(self, phone: bool) -> Dom {
        let m = metrics(self.size, phone);
        let mut input = TextInput::create()
            .with_text(AzString::from(self.text.as_str()))
            .with_accessibility_name(label(&self.name))
            .with_container_style(bare_style(&container_css(m, self.monospace, self.accent, self.weight)))
            .with_label_style(bare_style(LABEL_CSS));
        if let Some(placeholder) = &self.placeholder {
            input = input.with_placeholder(label(placeholder));
        }
        if let Some((data, callback)) = self.on_text {
            input = input.with_on_text_input(data, callback);
        }
        if let Some((data, callback)) = self.on_key {
            input = input.with_on_virtual_key_down(data, callback);
        }
        if let Some((data, callback)) = self.on_focus_lost {
            input = input.with_on_focus_lost(data, callback);
        }
        // a line with a measure behind its text: the field is as wide as its text, so the measure follows it after one space
        let grow = if self.measure.is_some() { "flex-grow: 0; flex-shrink: 1;" } else { "flex-grow: 1;" };
        let mut field = input
            .dom()
            .with_id(AzString::from(self.id.as_str()))
            .with_css(format!("{grow} min-width: 0px;"));
        if self.autofocus {
            field = field.with_attribute(AttributeType::Autofocus);
        }
        let mut line = Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px;");
        // the owner's buttons stand in front of the text where it gives some, else the pencil: a glance says the text can be changed
        if !self.leading.is_empty() {
            for button in self.leading {
                line.add_child(button);
            }
        } else if self.pencil {
            // the pencil is for the pointer: the field itself is a stop of the keyboard, and the pencil's name says which line it is for
            let name = AzString::from(t_args("kit-edit-line-edit-named", &[("name", Arg::from(t_label(&self.name).as_str()))]));
            line.add_child(
                bare_icon_button(
                    "edit",
                    name,
                    RefAny::new(FocusRef { id: self.id }),
                    on_pencil as ButtonOnClickCallbackType,
                    None,
                    None,
                    m.pencil_px,
                    &format!("flex-grow: 0; flex-shrink: 0; margin-right: {BAND_ICON_GAP_PX}px; min-width: {BAND_ICON_COLUMN_PX}px; min-height: {}px;", m.min_height_px),
                )
                .with_tab_index(TabIndex::NoKeyboardFocus),
            );
        }
        line.add_child(field);
        if let Some(measure) = self.measure {
            line.add_child(measure.dom(m.font_px));
        }
        if let Some(note) = &self.note {
            line.add_child(Dom::create_p_with_text(AzString::from(note.as_str())).with_css(note_css(m.font_px)));
        }
        line
    }
}

/// A measure behind the text of a line, `220W` behind `1:1pp`: a few words in the secondary ink, in the size of the line. Its text node
/// carries a marker, so the owner rewrites it in place while the person types (`CallbackInfo::change_node_text`); a click opens what the
/// owner has to say about it (the word count).
pub struct Measure {
    text: String,
    marker: String,
    name: String,
    on_click: Option<(RefAny, ButtonOnClickCallbackType)>,
}

impl Measure {
    /// A measure showing `text`, with `marker` on its text node, named `name` for a screen reader (a key of the resources or words).
    #[must_use]
    pub fn create(text: &str, marker: &str, name: &str) -> Self {
        Self { text: text.to_string(), marker: marker.to_string(), name: name.to_string(), on_click: None }
    }

    /// A click runs `callback` with `data`.
    #[must_use]
    pub fn with_on_click(mut self, data: RefAny, callback: ButtonOnClickCallbackType) -> Self {
        self.on_click = Some((data, callback));
        self
    }

    /// The measure as DOM, for a line whose text is `text_px` tall.
    fn dom(self, text_px: u32) -> Dom {
        let words = Dom::create_p()
            .with_css("margin: 0px; padding: 0px; white-space: nowrap;")
            .with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(AzString::from(self.text.as_str()))
                    .with_marker(OptionString::Some(AzString::from(self.marker.as_str()))),
            );
        let css = measure_css(text_px);
        match self.on_click {
            Some((data, callback)) => plain_key(&css, label(&self.name), data, callback, vec![words]),
            None => Dom::create_div().with_css(css).with_child(words),
        }
    }
}

/// The style of a measure: one space after the text it follows, the line's size, the secondary ink, never cut.
#[must_use]
pub(crate) fn measure_css(text_px: u32) -> String {
    format!(
        "flex-grow: 0; flex-shrink: 0; margin: 0px 0px 0px {}px; padding: 0px; background: transparent; border: none; \
         font-size: {text_px}px; color: system:secondary-text; white-space: nowrap;",
        (text_px / 4).max(3)
    )
}

/// The style of the note at the end of a line: the secondary ink, a little smaller than the line's text, one line cut with an ellipsis,
/// with room to its left from the text it follows.
#[must_use]
pub(crate) fn note_css(text_px: u32) -> String {
    let size = (text_px * 4 / 5).max(13);
    format!(
        "flex-grow: 0; flex-shrink: 1; min-width: 0px; margin: 0px 0px 0px 10px; padding: 0px; overflow: hidden; white-space: nowrap; \
         text-overflow: ellipsis; font-size: {size}px; color: system:secondary-text;"
    )
}

/// Empties the text of the field with the DOM `id` (a search line after a command ran: the field keeps its own text, the owner's state does
/// not reach it).
pub fn clear_field(info: &mut CallbackInfo, id: &str) {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(id));
    if node.into_raw() != 0 {
        TextInput::set_text_in(*info, DomNodeId { dom, node }, AzString::from(""));
    }
}

/// A search line: a magnifier and a line of italic text on the band, no box around it (the hint says what to type, in Calmet UI
/// Italic). The owner hears the text and the keys (Enter finds the next match). One line for every app that searches its document.
#[must_use]
pub fn search_line(
    id: &str,
    text: &str,
    placeholder: &str,
    name: &str,
    on_text: (RefAny, TextInputOnTextInputCallbackType),
    on_key: (RefAny, TextInputOnVirtualKeyDownCallbackType),
) -> Dom {
    let m = search_metrics(false);
    let field = TextInput::create()
        .with_text(AzString::from(text))
        .with_placeholder(label(placeholder))
        .with_accessibility_name(label(name))
        .with_container_style(bare_style(&search_css(m)))
        .with_label_style(bare_style(LABEL_CSS))
        .with_on_text_input(on_text.0, on_text.1)
        .with_on_virtual_key_down(on_key.0, on_key.1)
        .dom()
        .with_id(AzString::from(id))
        .with_css("flex-grow: 1; min-width: 0px;");
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px; box-sizing: border-box; border-bottom: 1px solid system:secondary-text;")
        .with_child(search_glyph())
        .with_child(field)
}

/// The magnifier in front of a search line, in the middle of the band's icon column.
#[must_use]
pub fn search_glyph() -> Dom {
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 0; flex-shrink: 0; \
             width: {BAND_ICON_COLUMN_PX}px; margin-right: {BAND_ICON_GAP_PX}px;"
        ))
        .with_child(Dom::create_icon(AzString::from("search")).with_css("font-size: 18px; color: system:secondary-text;"))
}

/// The width of the search field at the right end of a toolbar, in px.
pub const TOOLBAR_SEARCH_PX: u32 = 280;

/// The style of the box around a toolbar search: a fixed width at the right end of the row on a desktop, the width of its row on a phone.
#[must_use]
pub(crate) fn toolbar_search_css(phone: bool) -> String {
    let width = if phone {
        "flex-grow: 1; min-width: 0px;".to_string()
    } else {
        format!("flex-grow: 0; flex-shrink: 0; width: {TOOLBAR_SEARCH_PX}px; margin-left: auto;")
    };
    format!("display: flex; flex-direction: row; align-items: center; {width}")
}

/// The search field of an app that has no band: the kit's search line at a fixed width, for the right end of the top toolbar. On a phone
/// it takes the width of its row.
#[must_use]
pub fn toolbar_search(
    id: &str,
    text: &str,
    placeholder: &str,
    name: &str,
    on_text: (RefAny, TextInputOnTextInputCallbackType),
    on_key: (RefAny, TextInputOnVirtualKeyDownCallbackType),
    phone: bool,
) -> Dom {
    Dom::create_div()
        .with_css(toolbar_search_css(phone))
        .with_child(search_line(id, text, placeholder, name, on_text, on_key))
}

/// A small line of words that says where the person is (the page of a document, the slide of a deck, the address of a selection): the
/// accent color, the small size of the edit line, no box and no pencil. It is text, not a field.
#[must_use]
pub fn where_line(text: &str, phone: bool) -> Dom {
    let m = metrics(EditLineSize::Small, phone);
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; flex-grow: 0; min-height: {}px; min-width: 0px; padding: 0px 2px; \
             overflow: hidden; white-space: nowrap;",
            m.min_height_px
        ))
        .with_child(Dom::create_p_with_text(AzString::from(text)).with_css(format!(
            "margin: 0px; font-size: {}px; font-weight: {HEADING_WEIGHT}; color: system:accent; white-space: nowrap; overflow: hidden; \
             text-overflow: ellipsis;",
            m.font_px
        )))
}

/// The big line of a band that only shows what it is about (a document's title): the size and the weight of [`EditLineSize::Big`], no box,
/// no pencil. It is text, not a field.
#[must_use]
pub fn headline(text: &str, phone: bool) -> Dom {
    let m = metrics(EditLineSize::Big, phone);
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; flex-grow: 0; min-height: {}px; min-width: 0px; padding: 0px 2px; \
             overflow: hidden;",
            m.min_height_px
        ))
        .with_child(Dom::create_p_with_text(AzString::from(text)).with_css(format!(
            "margin: 0px; font-size: {}px; font-weight: {HEADING_WEIGHT}; color: system:text; white-space: nowrap; overflow: hidden; \
             text-overflow: ellipsis;",
            m.font_px
        )))
}

/// The title of a compact band: the size and the weight of [`EditLineSize::Big`], no box, no pencil. It wraps like text in a text area and
/// ends in an ellipsis after `lines` lines (`line-clamp`; a word that is longer than the line breaks anywhere). It is text, not a field.
#[must_use]
pub fn wrapped_headline(text: &str, lines: u32) -> Dom {
    let m = metrics(EditLineSize::Big, false);
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 0; min-width: 0px; padding: 0px 2px; overflow: hidden;")
        .with_child(Dom::create_p_with_text(AzString::from(text)).with_css(wrapped_headline_css(m.font_px, lines)))
}

/// The style of the text of [`wrapped_headline`].
#[must_use]
fn wrapped_headline_css(font_px: u32, lines: u32) -> String {
    format!(
        "margin: 0px; min-width: 0px; font-size: {font_px}px; line-height: {TITLE_LINE_HEIGHT_PERCENT}%; font-weight: {HEADING_WEIGHT}; \
         color: system:text; white-space: normal; overflow-wrap: anywhere; line-clamp: {lines}; overflow: hidden;"
    )
}

/// The band of the first tab, the same in every document app: the text column on the left (the lines of text, then the search line) with
/// the quadrant of four buttons at its side on a phone. The tab strip gives the band its height.
#[must_use]
pub fn home_band(id: &str, rows: Vec<Dom>, side: Option<Dom>, search: Dom) -> Dom {
    let mut texts = Dom::create_div()
        .with_css("display: flex; flex-direction: column; justify-content: center; flex-grow: 0; min-width: 0px;");
    for row in rows {
        texts.add_child(row);
    }
    let third = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 0; min-width: 0px;")
        .with_child(search);
    let column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; justify-content: center; flex-grow: 1; min-width: 0px;")
        .with_child(texts)
        .with_child(third);
    // the column, then the quadrant when there is one (`with_children` sets the children, it does not append)
    let mut parts = vec![column];
    parts.extend(side);
    Dom::create_div()
        .with_id(AzString::from(id))
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px; padding: 0px {BAND_SIDE_PX}px; \
             box-sizing: border-box;"
        ))
        .with_children(DomVec::from_vec(parts))
}

/// An icon button with no face of its own: the glyph in `glyph_px`, no frame, no fill and no underline at rest (the tile of a category under
/// the pointer), `css` for its size and place. It is a plain button node, so the theme adds no face of its own to it. A screen reader hears
/// `name` and, for a button that is a toggle (`toggled` is `Some`), whether it is on: a `Some(true)` one also takes the accent color. A button
/// that is no toggle (the pencil, a cross that closes, Indent) has `None` and is announced with no state. A button with a `reason` is dimmed, runs
/// no command and is unavailable: the reason shows while the pointer rests on it, when it is clicked and when it takes the keyboard focus,
/// and a screen reader reads it as the description.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn bare_icon_button(
    icon: &str,
    name: AzString,
    data: RefAny,
    callback: ButtonOnClickCallbackType,
    toggled: Option<bool>,
    reason: Option<AzString>,
    glyph_px: u32,
    css: &str,
) -> Dom {
    let dom = raw_button()
        .with_css(bare_icon_css(toggled == Some(true), reason.is_some(), css))
        .with_accessibility_info(button_info(name, toggled, reason.as_ref()))
        .with_child(Dom::create_icon(icon).with_css(format!("font-size: {glyph_px}px;")));
    match reason {
        Some(reason) => with_reason(dom, reason),
        None => dom.with_callback(EventFilter::Hover(HoverEventFilter::Click), data, callback),
    }
}

/// What a screen reader is told of a button: its `name`, its role, whether it is on (`toggled`, when it is one that can be) and, when it is
/// unavailable, that it is and why (`reason`, the description).
#[must_use]
pub(crate) fn button_info(name: AzString, toggled: Option<bool>, reason: Option<&AzString>) -> AccessibilityInfo {
    let mut states = Vec::new();
    match toggled {
        Some(true) => states.push(AccessibilityState::CheckedTrue),
        Some(false) => states.push(AccessibilityState::CheckedFalse),
        None => {}
    }
    if reason.is_some() {
        states.push(AccessibilityState::Unavailable);
    }
    AccessibilityInfo {
        states: AccessibilityStateVec::from_vec(states),
        description: reason.map_or(OptionString::None, |why| OptionString::Some(why.clone())),
        ..AccessibilityInfo::named(name, AccessibilityRole::PushButton)
    }
}

/// Why a button that is unavailable cannot run.
struct Reason(AzString);

/// The pointer rests on an unavailable button, or it was clicked: the reason shows near the pointer.
extern "C" fn show_reason(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(reason) = data.downcast_ref::<Reason>().map(|r| r.0.clone()) {
        info.show_tooltip(reason);
    }
    Update::DoNothing
}

/// An unavailable button took the keyboard focus: the reason shows under the button (a pointer may be anywhere then).
extern "C" fn show_reason_on_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(reason) = data.downcast_ref::<Reason>().map(|r| r.0.clone()) {
        match info.get_hit_node_rect().into_option() {
            Some(rect) => info.show_tooltip_at(reason, LogicalPosition { x: rect.origin.x, y: rect.origin.y + rect.size.height }),
            None => info.show_tooltip(reason),
        }
    }
    Update::DoNothing
}

/// The pointer or the keyboard focus left the unavailable button.
extern "C" fn hide_reason(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.hide_tooltip();
    Update::DoNothing
}

/// `dom` says `reason` on hover, on a click and on the keyboard focus, and takes it away when the pointer or the focus leaves.
#[must_use]
fn with_reason(dom: Dom, reason: AzString) -> Dom {
    dom.with_callback(EventFilter::Hover(HoverEventFilter::MouseEnter), RefAny::new(Reason(reason.clone())), show_reason)
        .with_callback(EventFilter::Hover(HoverEventFilter::Click), RefAny::new(Reason(reason.clone())), show_reason)
        .with_callback(EventFilter::Focus(FocusEventFilter::FocusReceived), RefAny::new(Reason(reason)), show_reason_on_focus)
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseLeave), RefAny::new(()), hide_reason)
        .with_callback(EventFilter::Focus(FocusEventFilter::FocusLost), RefAny::new(()), hide_reason)
}

/// A button node that stays what it is: the window turns a raw button into the theme's button (its face, edge, lip and cast shadow), unless
/// the node says `data-azul-widget="none"`, and this one does. Its style is the style given to it, all of it.
#[must_use]
fn raw_button() -> Dom {
    Dom::create_node(NodeType::Button).with_attribute(AttributeType::Data(AttributeNameValue {
        attr_name: AzString::from("data-azul-widget"),
        value: AzString::from("none"),
    }))
}

/// A plain button node: no face of the theme, `css` is all its style and `children` its content (an icon, words, a swatch). It runs `callback`
/// with `data` on a click, a screen reader hears `name`.
#[must_use]
pub fn plain_key(css: &str, name: AzString, data: RefAny, callback: ButtonOnClickCallbackType, children: Vec<Dom>) -> Dom {
    plain_toggle(css, name, None, data, callback, children)
}

/// [`plain_key`] that is one of a set (a color scheme, a type) or an on/off key: a screen reader is told whether it is `on` (`None`: it is
/// neither).
#[must_use]
pub fn plain_toggle(
    css: &str,
    name: AzString,
    on: Option<bool>,
    data: RefAny,
    callback: ButtonOnClickCallbackType,
    children: Vec<Dom>,
) -> Dom {
    let mut dom = raw_button()
        .with_css(format!("cursor: pointer; {css}"))
        .with_accessibility_info(button_info(name, on, None))
        .with_callback(EventFilter::Hover(HoverEventFilter::Click), data, callback);
    for child in children {
        dom.add_child(child);
    }
    dom
}

/// The style of [`bare_icon_button`]: the same in light and dark (the ink is the system's text, or its accent when lit; under the pointer and
/// with the keyboard on it the glyph takes the accent color), the layout of a centred glyph, and `css` after it.
#[must_use]
pub(crate) fn bare_icon_css(toggled: bool, disabled: bool, css: &str) -> String {
    let ink = if toggled { "system:accent" } else { "system:text" };
    let feel = if disabled {
        "opacity: 0.4; cursor: default;"
    } else {
        "cursor: pointer; :hover { color: system:accent; } :focus-visible { color: system:accent; } \
         :active { color: system:accent; opacity: 0.6; }"
    };
    format!(
        "display: flex; flex-direction: row; align-items: center; justify-content: center; padding: 0px; margin: 0px; \
         border: none; border-radius: 0px; background: transparent; color: {ink}; text-decoration: none; {css} {feel}"
    )
}

/// The width and the height of the cell of one button of the band, in pixels, at the normal text size. A phone's cell is the touch area, 48
/// dp ([`BAND_CELL_PX`]: Material asks 48 dp, Apple 44 pt) and holds the button drawn 40 dp ([`BAND_FACE_PX`]), so the four stand apart.
/// A desktop's cell is the same: the touch area is 48 dp wherever the band is shown. The cell is a least size, not a size of its own: it
/// grows with the icon when the text is larger (a fixed box made the four buttons overlap at twice the text size).
#[must_use]
pub const fn band_button_px(_phone: bool) -> (u32, u32) {
    (BAND_CELL_PX, BAND_CELL_PX)
}

/// One icon button of the band: it runs `callback` with `data`, a screen reader hears `name`. A button with a `reason` is idle and says why;
/// `toggled` is `None` for a command that is no toggle, else whether it is on, and a `Some(true)` one is lit. The face is [`BAND_FACE_PX`] square at the least and stands in the middle of its cell of [`BAND_CELL_PX`]: the
/// margin above and below holds it there (a flex row whose height is only a least height keeps its item at the top); the engine's touch
/// hit-slop (`azul_layout::hit_slop`) grows the face back to the floor for the finger, so the touch area stays 48 dp.
#[must_use]
pub fn band_button(
    icon: &str,
    name: &str,
    data: RefAny,
    callback: ButtonOnClickCallbackType,
    toggled: Option<bool>,
    reason: Option<&str>,
    phone: bool,
) -> Dom {
    let rim = (BAND_CELL_PX - BAND_FACE_PX) / 2;
    let face = bare_icon_button(
        icon,
        label(name),
        data,
        callback,
        toggled,
        reason.map(label),
        BAND_GLYPH_PX,
        &format!("margin: {rim}px 0px; min-width: {BAND_FACE_PX}px; min-height: {BAND_FACE_PX}px;"),
    );
    Dom::create_div().with_css(band_button_css(phone)).with_child(face)
}

/// The style of the box around one button of the band: the least size of [`band_button_px`], no size of its own.
#[must_use]
fn band_button_css(phone: bool) -> String {
    let (w, h) = band_button_px(phone);
    format!(
        "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 0; flex-shrink: 0; \
         min-width: {w}px; min-height: {h}px;"
    )
}

/// Four buttons of the band in a grid of two by two: the quadrant beside the text of the band. The two columns are as wide as the widest
/// cell and the rows as tall as the tallest, so the buttons stand apart at every text size. A small thin gold cross stands at the centre
/// of the four (two lines of [`CROSS_ARM_PX`], one px thick): it says the four are one group, with no frame round any of them.
#[must_use]
pub fn button_grid(id: &str, cells: Vec<Dom>) -> Dom {
    let mut grid = Dom::create_div().with_id(AzString::from(button_grid_id(id))).with_css(button_grid_css());
    for cell in cells {
        grid.add_child(cell);
    }
    let half = CROSS_ARM_PX / 2;
    grid.add_child(Dom::create_div().with_css(format!(
        "position: absolute; left: 50%; top: 50%; width: {CROSS_ARM_PX}px; height: 1px; margin-left: -{half}px; margin-top: 0px; \
         background: {};",
        cross_arm_background("to right")
    )));
    grid.add_child(Dom::create_div().with_css(format!(
        "position: absolute; left: 50%; top: 50%; width: 1px; height: {CROSS_ARM_PX}px; margin-left: 0px; margin-top: -{half}px; \
         background: {};",
        cross_arm_background("to bottom")
    )));
    grid
}

/// The id of the grid of the band `id`: the band's id and `_buttons`.
#[must_use]
pub fn button_grid_id(band: &str) -> String {
    format!("{band}_buttons")
}

/// The style of the grid of [`button_grid`]: two columns, a gap of [`BAND_QUADRANT_GAP_PX`] to the text.
#[must_use]
fn button_grid_css() -> String {
    format!(
        "display: grid; grid-template-columns: auto auto; position: relative; flex-grow: 0; flex-shrink: 0; margin-left: {BAND_QUADRANT_GAP_PX}px;"
    )
}

#[cfg(test)]
#[path = "edit_line_test.rs"]
mod edit_line_test;
