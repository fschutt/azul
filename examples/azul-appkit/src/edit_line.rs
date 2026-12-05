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
        TextInputOnVirtualKeyDownCallbackType, TimerCallbackInfo, TimerCallbackReturn, Update,
    },
    css::{Css, CssDeclaration, CssPropertyWithConditions},
    dom::{Dom, DomId, DomNodeId, FocusTarget},
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::CssPropertyWithConditionsVec,
    widgets::{Button, ButtonType, TextInput},
};

pub use crate::edit_line_rules::{container_css, metrics, EditLineSize, Metrics, LABEL_CSS};
use crate::l10n::label;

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

/// What the pencil needs: the DOM id of the field it puts the caret in.
struct FocusRef {
    id: String,
}

/// How long a focus waits after the command that built the window again, in milliseconds. A focus before the new layout stands would go
/// to a node of the old one.
pub const FOCUS_DELAY_MS: u64 = 80;

/// The keyboard goes to the field with the DOM `id` now. `false`: there is no such field in the window.
pub fn focus_field(info: &mut CallbackInfo, id: &str) -> bool {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(id));
    if node.into_raw() == 0 {
        return false;
    }
    info.set_focus(FocusTarget::Id(DomNodeId { dom, node }));
    true
}

/// The keyboard goes to the field with the DOM `id` once the window is built again: a command that shows the field (it switches a tab to
/// it) asks for the focus here and returns `Update::RefreshDom`.
pub fn focus_field_later(info: &mut CallbackInfo, id: &str) {
    let wait = || Duration::System(SystemTimeDiff::from_millis(FOCUS_DELAY_MS));
    let timer = Timer::create(RefAny::new(FocusRef { id: id.to_string() }), on_focus_tick, info.get_system_time_fn())
        .with_delay(wait())
        .with_interval(wait());
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn on_focus_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    if let Some(id) = data.downcast_ref::<FocusRef>().map(|r| r.id.clone()) {
        focus_field(&mut info.callback_info, &id);
    }
    TimerCallbackReturn::terminate_unchanged()
}

/// The pencil was tapped: the field takes the keyboard.
extern "C" fn on_pencil(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(id) = data.downcast_ref::<FocusRef>().map(|r| r.id.clone()) {
        focus_field(&mut info, &id);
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
    on_text: Option<(RefAny, TextInputOnTextInputCallbackType)>,
    on_key: Option<(RefAny, TextInputOnVirtualKeyDownCallbackType)>,
    on_focus_lost: Option<(RefAny, TextInputOnFocusLostCallbackType)>,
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
            on_text: None,
            on_key: None,
            on_focus_lost: None,
        }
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

    /// Whether the pencil stands beside the text (it does by default).
    #[must_use]
    pub fn with_pencil(mut self, on: bool) -> Self {
        self.pencil = on;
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
        let field = input
            .dom()
            .with_id(AzString::from(self.id.as_str()))
            .with_css("flex-grow: 1; min-width: 0px;");
        let mut line = Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px;")
            .with_child(field);
        if self.pencil {
            line.add_child(
                Button::with_type(AzString::from(""), ButtonType::Link)
                    .with_icon(AzString::from("edit"))
                    .with_on_click(RefAny::new(FocusRef { id: self.id }), on_pencil as ButtonOnClickCallbackType)
                    .dom()
                    .with_accessibility_name(label("kit-edit-line-edit"))
                    .with_css(format!(
                        "flex-grow: 0; flex-shrink: 0; margin-left: 2px; font-size: {}px; min-height: {}px;",
                        m.pencil_px, m.min_height_px
                    )),
            );
        }
        line
    }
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

/// A search line: a magnifier and a field in the default look, for a document's find. The owner hears the text and the keys (Enter finds
/// the next match). One line for every app that searches its document.
#[must_use]
pub fn search_line(
    id: &str,
    text: &str,
    placeholder: &str,
    name: &str,
    on_text: (RefAny, TextInputOnTextInputCallbackType),
    on_key: (RefAny, TextInputOnVirtualKeyDownCallbackType),
) -> Dom {
    let field = TextInput::create()
        .with_text(AzString::from(text))
        .with_placeholder(label(placeholder))
        .with_accessibility_name(label(name))
        .with_on_text_input(on_text.0, on_text.1)
        .with_on_virtual_key_down(on_key.0, on_key.1)
        .dom()
        .with_id(AzString::from(id))
        .with_css("flex-grow: 1; min-width: 0px;");
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px;")
        .with_child(
            Dom::create_icon(AzString::from("search"))
                .with_css("flex-grow: 0; flex-shrink: 0; margin-right: 6px; font-size: 18px;"),
        )
        .with_child(field)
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
            "margin: 0px; font-size: {}px; font-weight: 600; color: system:accent; white-space: nowrap; overflow: hidden; \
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
            "margin: 0px; font-size: {}px; font-weight: 700; color: system:text; white-space: nowrap; overflow: hidden; \
             text-overflow: ellipsis;",
            m.font_px
        )))
}

/// The band of the first tab, the same in every document app: two rows of text on the left (where am I, then the thing to edit) with
/// the buttons of the band at their side, and the search line under them all. The tab strip gives the band its height.
#[must_use]
pub fn home_band(id: &str, rows: Vec<Dom>, side: Dom, search: Dom) -> Dom {
    let mut texts = Dom::create_div().with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;");
    for row in rows {
        texts.add_child(row);
    }
    let top = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 0; min-width: 0px;")
        .with_child(texts)
        .with_child(side);
    Dom::create_div()
        .with_id(AzString::from(id))
        .with_css(
            "display: flex; flex-direction: column; justify-content: center; flex-grow: 1; min-width: 0px; padding: 4px 12px; \
             box-sizing: border-box;",
        )
        .with_child(top)
        .with_child(search)
}

/// The width and the height of one button of the band, in pixels. Every button of the band has this size.
#[must_use]
pub const fn band_button_px(phone: bool) -> (u32, u32) {
    if phone {
        (44, 34)
    } else {
        (36, 28)
    }
}

/// One icon button of the band: it runs `callback` with `data`, a screen reader hears `name`. A button with a `reason` is idle and says why;
/// a `toggled` one is lit.
#[must_use]
pub fn band_button(
    icon: &str,
    name: &str,
    data: RefAny,
    callback: ButtonOnClickCallbackType,
    toggled: bool,
    reason: Option<&str>,
    phone: bool,
) -> Dom {
    let (w, h) = band_button_px(phone);
    let mut button = Button::create(AzString::from(""))
        .with_icon(AzString::from(icon))
        .with_toggled(toggled)
        .with_on_click(data, callback);
    if let Some(why) = reason {
        button = button.with_disabled(label(why));
    }
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 0; flex-shrink: 0; \
             width: {w}px; height: {h}px;"
        ))
        .with_child(button.dom().with_accessibility_name(label(name)).with_css("margin: 0px;"))
}

/// Four buttons of the band in a grid of two by two, the way the band shows them beside its two rows of text.
#[must_use]
pub fn button_grid(cells: Vec<Dom>, phone: bool) -> Dom {
    let (w, _) = band_button_px(phone);
    let mut grid = Dom::create_div().with_css(format!(
        "display: flex; flex-direction: row; flex-wrap: wrap; flex-grow: 0; flex-shrink: 0; width: {}px; margin-left: 6px;",
        2 * w
    ));
    for cell in cells {
        grid.add_child(cell);
    }
    grid
}

