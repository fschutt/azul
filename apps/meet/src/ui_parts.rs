//! The parts AzMeet's own look is made of: the colours of the stage, a person's colour, the round buttons with their tips, the
//! pills, the menus over the stage. The stage is dark in every theme and both modes, so its colours are its own; what stands
//! outside it (the start page, the lobby, the side panels) takes the system's.

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, str::String as AzString, widgets::TextInput};
use azul_appkit::{
    edit_line::{bare_style, plain_toggle, LABEL_CSS},
    l10n::t,
    shortcuts::spoken_keys_with,
};
use azul_pim::initials::initials;

use crate::{call_layout::Rect, keys};

/// The ground of a call.
pub(crate) const STAGE: &str = "#111214";
/// The ink on it, and the quieter one.
pub(crate) const INK: &str = "#eceef0";
pub(crate) const QUIET: &str = "#b4b8bd";
/// The bar's plate, a button on it, the button under the pointer.
const PLATE: &str = "#1d1f22";
const BUTTON: &str = "#33363b";
const BUTTON_HOVER: &str = "#44484e";
/// A switch that is on, and its ink.
const LIT: &str = "#a8c9ff";
const LIT_INK: &str = "#0c2a57";
/// A device that is off, and its ink.
const OFF: &str = "#f6cfc9";
const OFF_INK: &str = "#6b1710";
/// Leave.
pub(crate) const RED: &str = "#d2402f";
/// "Look here": no device, no permission, a hand that is up.
pub(crate) const AMBER: &str = "#f3bb3d";
pub(crate) const AMBER_INK: &str = "#3a2800";
/// The ring of who speaks.
pub(crate) const VOICE: &str = "#7fb0ff";
/// A menu over the stage.
const MENU: &str = "#26292d";

/// The typeface of a call: its stage, its panels and menus, its lobby.
pub(crate) const CALL_FACE: &str = "font-family: sans-serif;";

/// What a part is painted on, and so its inks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ground {
    /// The quieter ink: a note, a time, a sign that is not for now.
    pub quiet: &'static str,
    pub accent: &'static str,
    /// The ink on the accent.
    pub on_accent: &'static str,
    /// A line, the edge of a button.
    pub line: &'static str,
    /// A field, and a button under the pointer.
    pub field: &'static str,
    pub ink: &'static str,
    /// The scrollbar of a list, where the theme's own does not fit.
    pub bars: &'static str,
}

/// The pages: the system's colours.
pub(crate) static PAGE_GROUND: Ground = Ground {
    quiet: "system:secondary-text",
    accent: "system:accent",
    on_accent: "system:accent-text",
    line: "system:separator",
    field: "system:control-background",
    ink: "system:text",
    bars: "",
};

/// A panel, a card and a menu of a call: dark in every theme and mode, as the stage is.
pub(crate) static STAGE_GROUND: Ground = Ground {
    quiet: QUIET,
    accent: LIT,
    on_accent: LIT_INK,
    line: "#43474d",
    field: "#33363b",
    ink: INK,
    bars: "scrollbar-color: #5c6167 #1f2226; -azul-scrollbar-button: #1f2226;",
};

impl Ground {
    /// The style of a note.
    pub(crate) fn note(&self) -> String {
        format!("font-size: 0.8125rem; color: {};", self.quiet)
    }

    /// The style of a heading over a list.
    pub(crate) fn heading(&self) -> String {
        format!("font-size: 0.8125rem; font-weight: bold; color: {}; margin: 10px 0px 4px 0px;", self.quiet)
    }
}

/// The colours of one person: the middle and the edge of their tile, their round picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tint {
    pub middle: &'static str,
    pub edge: &'static str,
    pub face: &'static str,
}

const fn tint(middle: &'static str, edge: &'static str, face: &'static str) -> Tint {
    Tint { middle, edge, face }
}

static TINTS: [Tint; 8] = [
    tint("#2f6965", "#112b2a", "#4a9c95"),
    tint("#6b4a69", "#2b1c2a", "#a8779f"),
    tint("#7b5544", "#33211a", "#bd866a"),
    tint("#596c41", "#242c19", "#87a263"),
    tint("#465a80", "#1b2338", "#7490c2"),
    tint("#756237", "#30280f", "#b8974f"),
    tint("#7b4859", "#331d25", "#c1788c"),
    tint("#4d626c", "#1e282d", "#8099a4"),
];

/// The colours of the person called `name`: the same on every device.
#[must_use]
pub(crate) fn tint_of(name: &str) -> Tint {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    TINTS[(hash >> 8) as usize % TINTS.len()]
}

/// The place of a box: absolute, in px.
#[must_use]
pub(crate) fn at(r: Rect) -> String {
    format!(
        "position: absolute; left: {:.1}px; top: {:.1}px; width: {:.1}px; height: {:.1}px; box-sizing: border-box;",
        r.x, r.y, r.w, r.h
    )
}

/// The round picture of `name`: their initials on their colour, `px` across.
#[must_use]
pub(crate) fn face(name: &str, px: f32) -> Dom {
    Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0; width: {px:.0}px; \
                 height: {px:.0}px; border-radius: {:.0}px; background: {}; color: #ffffff; font-size: {:.0}px;",
                px / 2.0,
                tint_of(name).face,
                px * 0.42
            )
            .as_str(),
        )
        .with_child(Dom::create_span_with_text(initials(name).as_str()).with_css("line-height: 1; white-space: nowrap;"))
}

/// A glyph of the icon font.
#[must_use]
pub(crate) fn glyph(name: &str, px: u32, css: &str) -> Dom {
    let icon = name;
    Dom::create_icon(icon).with_css(format!("font-size: {px}px; flex-shrink: 0; --azul-text-scale-max: 1.2; {css}").as_str())
}

/// How a button of the call stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Plain,
    /// A switch that is on.
    Lit,
    /// A device that is off.
    Off,
    /// Leave.
    Leave,
    /// No plate of its own until the pointer is on it.
    Bare,
}

/// A button of the call.
pub(crate) struct Key<'a> {
    pub id: AzString,
    pub icon: &'a str,
    /// What a click does: the tip and the name a screen reader reads.
    pub name: String,
    /// Its shortcut.
    pub command: Option<keys::Command>,
    pub look: Look,
    /// Whether it is on, for a button that is a switch.
    pub on: Option<bool>,
    /// A mark at its corner: "!" for a device that is missing or refused, a count of unread messages.
    pub mark: Option<String>,
    pub w: f32,
    pub h: f32,
    /// Its tip opens above it (the bar at the bottom), else under it.
    pub tip_above: bool,
}

impl Key<'_> {
    /// The tip: the name and the shortcut.
    fn tip(&self) -> String {
        match self.command.map(keys::keys_of).filter(|k| !k.is_empty()) {
            Some(keys) => {
                let spoken = spoken_keys_with(keys, cfg!(target_os = "macos"), &|part: &str| key_name(part));
                format!("{} ({spoken})", self.name)
            }
            None => self.name.clone(),
        }
    }

    /// The button, running `callback` on `data`.
    pub(crate) fn dom(self, data: &RefAny, callback: ButtonOnClickCallbackType) -> Dom {
        let (ground, hover, ink) = match self.look {
            Look::Plain => (BUTTON, BUTTON_HOVER, INK),
            Look::Lit => (LIT, "#c2d9ff", LIT_INK),
            Look::Off => (OFF, "#fbe2de", OFF_INK),
            Look::Leave => (RED, "#e25a49", "#ffffff"),
            Look::Bare => ("transparent", BUTTON_HOVER, INK),
        };
        let css = format!(
            "position: relative; display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0; \
             width: {:.0}px; height: {:.0}px; padding: 0px; margin: 0px; border: none; border-radius: {:.0}px; box-sizing: border-box; \
             background: {ground}; color: {ink}; :hover {{ background: {hover}; }} \
             :focus-visible {{ outline: 2px solid {VOICE}; }}",
            self.w,
            self.h,
            self.h / 2.0
        );
        let px = if self.look == Look::Leave { 26 } else { 23 };
        let mut children = vec![glyph(self.icon, px, "")];
        if let Some(mark) = &self.mark {
            children.push(mark_dom(mark));
        }
        with_tip(
            plain_toggle(&css, AzString::from(self.name.as_str()), self.on, data.clone(), callback, children).with_id(self.id.clone()),
            &self.tip(),
            self.tip_above,
        )
    }
}

/// A key's name in the window's language: German has `Strg` and `Umschalt`.
fn key_name(part: &str) -> String {
    match part {
        "Ctrl" => t("azmeet-key-ctrl"),
        "Shift" => t("azmeet-key-shift"),
        _ => part.to_string(),
    }
}

/// The mark at a button's upper right corner.
fn mark_dom(mark: &str) -> Dom {
    Dom::create_div()
        .with_css(
            format!(
                "position: absolute; right: -3px; top: -5px; min-width: 18px; height: 18px; padding: 0px 4px; box-sizing: border-box; \
                 border-radius: 9px; display: flex; flex-direction: row; align-items: center; justify-content: center; \
                 background: {AMBER}; color: {AMBER_INK}; font-size: 12px; font-weight: bold;"
            )
            .as_str(),
        )
        .with_child(Dom::create_span_with_text(mark).with_css("line-height: 1; white-space: nowrap;"))
}

// ---- tips ----

/// What a tip says, and whether it opens above its button.
struct Tip {
    words: AzString,
    above: bool,
}

/// The height a tip above a button needs, with its distance.
const TIP_ABOVE: f32 = 36.0;

/// `dom` says `words` while the pointer rests on it.
#[must_use]
pub(crate) fn with_tip(dom: Dom, words: &str, above: bool) -> Dom {
    if words.is_empty() {
        return dom;
    }
    let tip = Tip { words: AzString::from(words), above };
    dom.with_callback(EventFilter::Hover(HoverEventFilter::MouseEnter), RefAny::new(tip), show_tip)
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseLeave), RefAny::new(()), hide_tip)
}

extern "C" fn show_tip(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((words, above)) = data.downcast_ref::<Tip>().map(|tip| (tip.words.clone(), tip.above)) else {
        return Update::DoNothing;
    };
    match info.get_hit_node_rect().into_option() {
        Some(r) => {
            let y = if above { r.origin.y - TIP_ABOVE } else { r.origin.y + r.size.height + 6.0 };
            info.show_tooltip_at(words, LogicalPosition { x: r.origin.x, y });
        }
        None => info.show_tooltip(words),
    }
    Update::DoNothing
}

extern "C" fn hide_tip(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.hide_tooltip();
    Update::DoNothing
}

// ---- plates and menus over the stage ----

/// The plate of the bar and of the group beside it, `r` its box.
#[must_use]
pub(crate) fn plate_css(r: Rect) -> String {
    format!(
        "{} display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 8px; border-radius: {:.0}px; \
         background: {PLATE};",
        at(r),
        r.h / 2.0
    )
}

/// The ground of a panel and of a card in a call.
pub(crate) const PANEL: &str = "#1f2226";

/// The plate of a menu.
pub(crate) const MENU_CSS: &str = "display: flex; flex-direction: column; box-sizing: border-box; padding: 8px 0px; border-radius: \
     16px; background: #26292d; color: #eceef0; box-shadow: 0px 8px 28px rgba(0, 0, 0, 0.5); overflow-y: auto; scrollbar-color: #5c6167 #26292d; \
     -azul-scrollbar-button: #26292d;";

/// A title in a menu.
#[must_use]
pub(crate) fn menu_title(words: &str) -> Dom {
    Dom::create_span_with_text(words)
        .with_css(format!("font-size: 0.75rem; color: {QUIET}; padding: 8px 18px 4px 18px; flex-shrink: 0;").as_str())
}

/// A line that parts a menu.
#[must_use]
pub(crate) fn menu_line() -> Dom {
    Dom::create_div().with_css("height: 1px; flex-shrink: 0; margin: 6px 0px; background: #3b3f45;")
}

/// A row of a menu: an icon, words, and a tick when it is the one chosen.
#[must_use]
pub(crate) fn menu_row(
    icon: &str,
    words: &str,
    chosen: Option<bool>,
    id: Option<AzString>,
    data: &RefAny,
    callback: ButtonOnClickCallbackType,
) -> Dom {
    let css = format!(
        "display: flex; flex-direction: row; align-items: center; gap: 14px; flex-shrink: 0; min-height: 42px; padding: 4px 18px; \
         margin: 0px; border: none; border-radius: 0px; box-sizing: border-box; background: {MENU}; color: {INK}; text-align: left; \
         :hover {{ background: #383c42; }} :focus-visible {{ background: #383c42; }}"
    );
    let mut children = vec![
        glyph(icon, 20, "width: 20px;"),
        Dom::create_span_with_text(words).with_css("font-size: 0.875rem; flex-grow: 1; min-width: 0px;"),
    ];
    if chosen == Some(true) {
        children.push(glyph("check", 18, &format!("color: {LIT};")));
    }
    let row = plain_toggle(&css, AzString::from(words), chosen, data.clone(), callback, children);
    match id {
        Some(id) => row.with_id(id),
        None => row,
    }
}

// ---- outside the stage ----

/// A round-ended button with words on `ground`: `strong` ones carry the accent.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub(crate) fn pill(
    ground: &Ground,
    id: AzString,
    icon: Option<&str>,
    words: &str,
    strong: bool,
    css: &str,
    data: &RefAny,
    callback: ButtonOnClickCallbackType,
) -> Dom {
    let Ground { accent, on_accent, line, field, .. } = ground;
    let look = if strong {
        format!("background: {accent}; color: {on_accent}; border: 1px solid {accent}; :hover {{ opacity: 0.9; }}")
    } else {
        format!("background: transparent; color: {accent}; border: 1px solid {line}; :hover {{ background: {field}; }}")
    };
    let css = format!(
        "display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 8px; flex-shrink: 0; height: 44px; \
         padding: 0px 22px; margin: 0px; border-radius: 22px; box-sizing: border-box; {look} :focus-visible {{ outline: 2px solid \
         {accent}; }} {css}"
    );
    let mut children = Vec::new();
    if let Some(icon) = icon {
        children.push(glyph(icon, 20, ""));
    }
    children.push(Dom::create_span_with_text(words).with_css("font-size: 0.9375rem; white-space: nowrap;"));
    plain_toggle(&css, AzString::from(words), None, data.clone(), callback, children).with_id(id)
}

/// A small [`pill`], for a row.
#[must_use]
pub(crate) fn small_pill(
    ground: &Ground,
    id: AzString,
    words: &str,
    strong: bool,
    data: &RefAny,
    callback: ButtonOnClickCallbackType,
) -> Dom {
    pill(ground, id, None, words, strong, "height: 34px; border-radius: 17px; padding: 0px 14px;", data, callback)
}

/// A text field with round ends on `ground`, `h` px high: the same in both themes.
#[must_use]
pub(crate) fn round_field(ground: &Ground, field: TextInput, h: u32) -> TextInput {
    // one line of 16 px, 1.2 em tall, in the middle: a field that is a flex box shows no hint
    let pad = h.saturating_sub(2 + 19) / 2;
    let css = format!(
        "position: relative; box-sizing: border-box; min-height: {h}px; padding: {pad}px 18px 0px 18px; margin: 0px; line-height: 1.2; \
         border: 1px solid {}; border-radius: {}px; background: {}; color: {}; font-size: 16px; cursor: text;",
        ground.line,
        h / 2,
        ground.field,
        ground.ink
    );
    field.with_container_style(bare_style(&css)).with_label_style(bare_style(LABEL_CSS))
}

/// A round button with an icon on `ground`, in `ink`.
#[must_use]
pub(crate) fn icon_button(
    ground: &Ground,
    ink: &str,
    id: AzString,
    icon: &str,
    name: &str,
    data: &RefAny,
    callback: ButtonOnClickCallbackType,
) -> Dom {
    let css = format!(
        "position: relative; display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0; width: 44px; \
         height: 44px; padding: 0px; margin: 0px; border: none; border-radius: 22px; background: transparent; color: {ink}; :hover {{ \
         background: {}; }} :focus-visible {{ outline: 2px solid {}; }}",
        ground.field, ground.accent
    );
    with_tip(
        plain_toggle(&css, AzString::from(name), None, data.clone(), callback, vec![glyph(icon, 22, "")]).with_id(id),
        name,
        false,
    )
}

#[cfg(test)]
#[path = "ui_parts_test.rs"]
mod ui_parts_test;
