//! The small pieces the workspace pages are built from: a card, a heading, a state dot, a button
//! that runs an `Act`, a field that keeps its text in the drafts. One look for every section, so a
//! page says in a few calls what it shows.
//!
//! Every word comes from the resources (`say` turns the core crate's `Words` into the text of the
//! window's language). Every id starts with `workspace-`.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, TextAreaOnFocusLostCallbackType, TextAreaOnTextInputCallbackType, TextInputOnFocusLostCallbackType,
        TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    dom::{ClipboardContent, VirtualKeyCode},
    option::OptionString,
    prelude::*,
    str::String as AzString,
    vec::StyledTextRunVec,
    widgets::{Button, ButtonType, OnTextInputReturn, TextArea, TextAreaState, TextInput, TextInputKind, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{checks::Level, words::Words};

use crate::{
    ws::{Field, Ws},
    ws_actions::{self, Act, PathKind},
    ws_lines::{Kind, Line},
};

/// The colour of a level: green, amber, red.
#[must_use]
pub(crate) const fn level_colour(level: Level) -> &'static str {
    match level {
        Level::Ok => "#2e9e4f",
        Level::Warn => "#d9a400",
        Level::Fail => "#d03a3a",
    }
}

/// The words of a level, for a screen reader and a tooltip.
#[must_use]
pub(crate) const fn level_words(level: Level) -> &'static str {
    match level {
        Level::Ok => "azworkspace-level-ok",
        Level::Warn => "azworkspace-level-warn",
        Level::Fail => "azworkspace-level-fail",
    }
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// `words` in the language of the window: its key with its arguments (a number stays a number, so
/// that a plural is chosen, and a key of this app is said, too: a worker has no language).
#[must_use]
pub(crate) fn say(words: &Words) -> String {
    let args: Vec<(&str, Arg)> = words
        .args
        .iter()
        .map(|(name, value)| {
            let arg = if value.starts_with("azworkspace-") && azul_appkit::l10n::is_key(value) {
                Arg::word(value, value)
            } else {
                value.parse::<i64>().map_or_else(|_| Arg::from(value.as_str()), Arg::from)
            };
            (name.as_str(), arg)
        })
        .collect();
    t_args(&words.key, &args)
}

/// How long ago, in words: seconds, minutes, hours or days, the one that reads best.
#[must_use]
pub(crate) fn ago_seconds(seconds: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    if seconds < 5 {
        t("azworkspace-ago-now")
    } else if seconds < 90 {
        t_args("azworkspace-ago-seconds", &[("count", Arg::from(seconds))])
    } else if seconds < 90 * MINUTE {
        t_args("azworkspace-ago-minutes", &[("count", Arg::from(seconds / MINUTE))])
    } else if seconds < 36 * HOUR {
        t_args("azworkspace-ago-hours", &[("count", Arg::from(seconds / HOUR))])
    } else {
        t_args("azworkspace-ago-days", &[("count", Arg::from(seconds / DAY))])
    }
}

/// The round mark of a level.
#[must_use]
pub(crate) fn dot(level: Level) -> Dom {
    Dom::create_div().with_css(format!(
        "width: 10px; height: 10px; min-width: 10px; border-radius: 5px; background: {};",
        level_colour(level)
    ))
}

/// The round mark of a step that has not run.
#[must_use]
pub(crate) fn grey_dot() -> Dom {
    Dom::create_div().with_css("width: 10px; height: 10px; min-width: 10px; border-radius: 5px; background: #9a9a9a;")
}

/// A page: a column that scrolls, with room round it.
#[must_use]
pub(crate) fn frame_page(id: &str, children: Vec<Dom>) -> Dom {
    pieces::column(
        "flex-grow: 1; min-height: 0px; min-width: 0px; overflow-y: auto; padding: 12px 16px 24px 16px; gap: 14px; box-sizing: border-box;",
        children,
    )
    .with_id(s(id))
}

/// A heading of a part of a page.
#[must_use]
pub(crate) fn heading(text: &str) -> Dom {
    pieces::block("font-weight: bold; font-size: 15px;", pieces::text(text))
}

/// A heading with a small (?) after it that says `help`: what nobody needs to go on
/// (`azul_appkit::help`).
#[must_use]
pub(crate) fn heading_help(text: &str, help: &str) -> Dom {
    azul_appkit::help::with_help(heading(text), help)
}

/// What the world sees is asked of public DNS servers, and the page says of which.
#[must_use]
pub(crate) fn asked_dns() -> Dom {
    let servers = azworkspace_core::dns::MicroDns::default().servers.join(", ");
    muted(&t_args("azworkspace-dns-asked", &[("servers", Arg::from(servers))])).with_id("workspace-dns-asked")
}

/// A line of small, quiet words.
#[must_use]
pub(crate) fn muted(text: &str) -> Dom {
    pieces::block("font-size: 12px; opacity: 0.75;", pieces::text(text))
}

/// A line of the normal size.
#[must_use]
pub(crate) fn plain(text: &str) -> Dom {
    pieces::block("font-size: 13px;", pieces::text(text))
}

/// A card: a bordered box round `children`, one under the other.
#[must_use]
pub(crate) fn card(id: &str, children: Vec<Dom>) -> Dom {
    pieces::column(
        "gap: 8px; padding: 12px; border: 1px solid system:separator; border-radius: 8px; background: system:control-background; flex-shrink: 0; min-width: 0px; @theme(flora) { border-radius: 3px; background: system:window-background; }",
        children,
    )
    .with_id(s(id))
}

/// The class of a control that has its label above it ([`labelled`]).
const LABELLED: &str = "workspace-labelled";

/// Where the controls of a row stand.
fn level_of(children: &[Dom]) -> &'static str {
    if children.iter().any(|child| child.root.has_class(s(LABELLED))) { "flex-end" } else { "center" }
}

/// A row of controls side by side, wrapping where the room ends. Beside a field with its label above it everything stands at the foot of the row,
/// level with the line to type into; else in the middle.
#[must_use]
pub(crate) fn controls(children: Vec<Dom>) -> Dom {
    let level = level_of(&children);
    Dom::create_div()
        .with_css(format!("display: flex; flex-direction: row; flex-wrap: wrap; align-items: {level}; gap: 8px;"))
        .with_children(DomVec::from_vec(children))
}

/// The mark of a line that is open: what was only begun has a grey one.
#[must_use]
pub(crate) fn line_dot(line: &Line) -> Dom {
    match line.kind() {
        Kind::Begun => grey_dot(),
        Kind::Fine | Kind::Fault => named_dot(line.level),
    }
}

/// The mark of a level with its name for a screen reader.
fn named_dot(level: Level) -> Dom {
    dot(level).with_accessibility_assign(azul::dom::AccessibilityInfo::named(s(&t(level_words(level))), azul::dom::AccessibilityRole::Graphic))
}

/// One line: a level's dot, what it says, and what stands at its end.
#[must_use]
pub(crate) fn line_row(id: &str, level: Level, source: &str, text: &str, end: Vec<Dom>) -> Dom {
    marked_row(id, named_dot(level), source, text, end)
}

/// One line with its mark, what it says, and what stands at its end.
#[must_use]
pub(crate) fn marked_row(id: &str, mark: Dom, source: &str, text: &str, end: Vec<Dom>) -> Dom {
    let mut words = vec![];
    if !source.is_empty() {
        words.push(pieces::block("font-weight: bold; font-size: 13px;", pieces::text(source)));
    }
    words.push(plain(text));
    let mut children = vec![
        mark,
        pieces::column("flex-grow: 1; min-width: 0px; gap: 2px;", words),
    ];
    children.extend(end);
    pieces::flex_row(
        "gap: 10px; padding: 8px 10px; border: 1px solid system:separator; border-radius: 6px; min-width: 0px; @theme(flora) { border-radius: 3px; background: system:window-background; }",
        children,
    )
    .with_id(s(id))
}

/// What runs when a button is pressed.
struct ActRef {
    app: RefAny,
    act: Act,
}

fn act_ref(app: &RefAny, act: Act) -> RefAny {
    RefAny::new(ActRef { app: app.clone(), act })
}

/// A button was pressed: its `Act` runs.
extern "C" fn on_act(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<ActRef>().map(|r| (r.app.clone(), r.act.clone())) else {
        return Update::DoNothing;
    };
    ws_actions::run(&mut app, &mut info, act)
}

/// A button with the words `label` (a key of the resources) that runs `act`.
#[must_use]
pub(crate) fn button(app: &RefAny, label: &str, id: &str, act: Act) -> Dom {
    plain_button(app, label, id, act, ButtonType::Default, None, None)
}

/// The main button of a page or a sheet.
#[must_use]
pub(crate) fn primary(app: &RefAny, label: &str, id: &str, act: Act) -> Dom {
    plain_button(app, label, id, act, ButtonType::Primary, None, None)
}

/// The button that does what cannot be undone (delete, remove): red.
#[must_use]
pub(crate) fn danger(app: &RefAny, label: &str, id: &str, act: Act) -> Dom {
    plain_button(app, label, id, act, ButtonType::Danger, None, None)
}

/// The main button with words that are already made (they hold a name: "Add the lines at Cloudflare").
#[must_use]
pub(crate) fn primary_text(app: &RefAny, text: &str, id: &str, act: Act) -> Dom {
    text_button(app, text, id, act, ButtonType::Primary)
}

/// A button with words that are already made (a label the core crate gives).
#[must_use]
pub(crate) fn button_text(app: &RefAny, text: &str, id: &str, act: Act) -> Dom {
    text_button(app, text, id, act, ButtonType::Default)
}

/// The red button with a finished text instead of a localization key, for example "Ends all programs of deploy".
#[must_use]
pub(crate) fn danger_text(app: &RefAny, text: &str, id: &str, act: Act) -> Dom {
    text_button(app, text, id, act, ButtonType::Danger)
}

fn text_button(app: &RefAny, text: &str, id: &str, act: Act, kind: ButtonType) -> Dom {
    let mut button = Button::create(s(text)).with_button_type(kind);
    if let Some(words) = refusal(app, &act) {
        button = button.with_disabled(s(&say(&words)));
    }
    button.with_on_click(act_ref(app, act), on_act as ButtonOnClickCallbackType).dom().with_id(s(id))
}

/// Why the person who acts may not press a button that does `act`, whatever the page says: the action would be refused
/// ([`crate::ws_rights`]).
fn refusal(app: &RefAny, act: &Act) -> Option<Words> {
    let mut app = app.clone();
    let window = app.downcast_ref::<crate::Manager>()?;
    crate::ws_rights::refused(&window.ws, act)
}

/// A button that cannot be pressed now: `reason` (a key) says why.
#[must_use]
pub(crate) fn idle_button(app: &RefAny, label: &str, id: &str, act: Act, reason: &str) -> Dom {
    plain_button(app, label, id, act, ButtonType::Default, None, Some(reason))
}

/// A button with an icon of azul's set before its words.
#[must_use]
pub(crate) fn icon_button(app: &RefAny, label: &str, icon: &str, id: &str, act: Act) -> Dom {
    plain_button(app, label, id, act, ButtonType::Default, Some(icon), None)
}

fn plain_button(app: &RefAny, label: &str, id: &str, act: Act, kind: ButtonType, icon: Option<&str>, idle: Option<&str>) -> Dom {
    let refused = refusal(app, &act);
    let mut button = Button::create(s(&t(label)))
        .with_button_type(kind)
        .with_on_click(act_ref(app, act), on_act as ButtonOnClickCallbackType);
    if let Some(icon) = icon {
        button = button.with_icon(s(icon));
    }
    if let Some(words) = refused {
        button = button.with_disabled(s(&say(&words)));
    } else if let Some(reason) = idle {
        button = button.with_disabled(s(&t(reason)));
    }
    button.dom().with_id(s(id))
}

/// A box that runs `act` when it is pressed (a tile, a row). It is a plain box for somebody who may not do it.
#[must_use]
pub(crate) fn pressable(app: &RefAny, dom: Dom, name: &str, act: Act) -> Dom {
    if refusal(app, &act).is_some() {
        return dom;
    }
    pieces::clickable(dom, name, act_ref(app, act), on_act as azul::callbacks::CallbackType)
}

/// A big row to press: an icon, a few words and the arrow that says it leads somewhere. For the few things a page asks or offers first.
#[must_use]
pub(crate) fn choice(app: &RefAny, icon: &str, text: &str, id: &str, act: Act) -> Dom {
    pressable(app, choice_box(icon, text), text, act).with_id(s(id))
}

/// What a big row looks like ([`choice`]).
#[must_use]
pub(crate) fn choice_box(icon: &str, text: &str) -> Dom {
    let glyph = |name: &str, size: u32, opacity: &str| Dom::create_icon(s(name)).with_css(format!("font-size: {size}px; width: {size}px; flex-shrink: 0; opacity: {opacity};"));
    pieces::flex_row(
        "gap: 14px; align-items: center; padding: 14px 16px; min-height: 56px; min-width: 0px; box-sizing: border-box; border: 1px solid system:separator; border-radius: 10px; cursor: pointer;",
        vec![glyph(icon, 24, "0.85"), pieces::block("font-size: 15px; font-weight: bold; flex: 1 1 0px; min-width: 0px;", pieces::text(text)), glyph("chevron_right", 20, "0.5")],
    )
}

/// Puts `text` on the clipboard.
pub(crate) fn copy_text(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: s(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
}

/// Puts the secret `text` on the clipboard: the history of the clipboard does not keep it, and it is taken off after a minute.
pub(crate) fn copy_secret(info: &mut CallbackInfo, text: &str) {
    azul_appkit::secret_clipboard::clipboard_secret(info, text, "AZWORKSPACE_SECRET_CLEARED");
}

// ---- parts that open ----

/// A part of a page that a button opens and closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    /// What stands behind the large cards of the Overview: the counts and the technical points.
    Overview,
}

impl Part {
    /// The keys of the words of its button, shut and open.
    const fn words(self) -> (&'static str, &'static str) {
        match self {
            Part::Overview => ("azworkspace-show-details", "azworkspace-hide-details"),
        }
    }
}

/// The button of `part` with `beside` next to it, and `rows` under it while it is open.
pub(crate) fn unfolds(ws: &Ws, app: &RefAny, part: Part, id: &str, beside: Option<Dom>, rows: impl FnOnce() -> Vec<Dom>) -> Vec<Dom> {
    let is_open = ws.unfolded.contains(&part);
    let (open, close) = part.words();
    let press = button(app, if is_open { close } else { open }, id, Act::Unfold(part));
    let mut out = vec![controls(std::iter::once(press).chain(beside).collect())];
    if is_open {
        out.extend(rows());
    }
    out
}

// ---- fields ----

/// A field's callback data: the app and which draft it keeps.
struct FieldRef {
    app: RefAny,
    field: Field,
}

fn keep(data: &mut RefAny, text: &str) -> Update {
    let Some((mut app, field)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field.clone())) else {
        return Update::DoNothing;
    };
    ws_actions::keep_draft(&mut app, &field, text)
}

extern "C" fn on_input(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let update = keep(&mut data, state.get_text().as_str());
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

extern "C" fn on_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    let kept = keep(&mut data, state.get_text().as_str());
    let left = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field.clone()));
    match left {
        Some((mut app, field)) => ws_actions::left(&mut app, &mut info, &field),
        None => kept,
    }
}

/// Enter in a field runs the act the field was given (`ActRef` of the app) and keeps the text.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            info.stop_propagation();
            let taken = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field.clone()));
            match taken {
                Some((mut app, field)) => {
                    ws_actions::keep_draft(&mut app, &field, state.get_text().as_str());
                    ws_actions::enter_in(&mut app, &mut info, &field)
                }
                None => Update::DoNothing,
            }
        }
        _ => Update::DoNothing,
    };
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// A labelled field that keeps what is typed in the drafts as it is typed. `label` and
/// `placeholder` are keys of the resources.
#[must_use]
pub(crate) fn field(app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str, css: &str) -> Dom {
    labelled(label, input_of(TextInputKind::Text, app, which, value, label, placeholder, id), css)
}

/// A field for the path of a file or a folder, with the dialog of the system beside it. The button has the id of the field and `-browse`.
#[must_use]
pub(crate) fn path_field(app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str, pick: PathKind) -> Dom {
    let browse = button(app, "azworkspace-browse", &format!("{id}-browse"), Act::Browse(which.clone(), pick));
    pieces::flex_row("gap: 8px; align-items: flex-end; min-width: 0px;", vec![field(app, which, value, label, placeholder, id, "gap: 3px; flex-grow: 1; min-width: 0px;"), browse])
}

/// The same for a secret (a key that is pasted): the line shows bullets and copy and cut are refused. The button beside it shows the text,
/// to look for a typing error, until it is pressed again or the page or the sheet is left.
#[must_use]
pub(crate) fn secret_field(app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str, css: &str) -> Dom {
    secret_line(app, which, value, label, placeholder, id, css, Takes::OnPress)
}

/// The same, and it has the keyboard as soon as it is on the screen.
#[must_use]
pub(crate) fn first_secret_field(app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str, css: &str) -> Dom {
    secret_line(app, which, value, label, placeholder, id, css, Takes::AtOnce)
}

/// When a field takes the keyboard.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    OnPress,
    AtOnce,
}

#[allow(clippy::too_many_arguments)]
fn secret_line(app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str, css: &str, takes: Takes) -> Dom {
    let readable = app.clone().downcast_ref::<crate::Manager>().is_some_and(|m| m.ws.readable == which);
    let (kind, words, icon) = if readable { (TextInputKind::Text, "azworkspace-eye-hide", "visibility_off") } else { (TextInputKind::Password, "azworkspace-eye-show", "visibility") };
    let eye = icon_button(app, words, icon, &format!("{id}-eye"), Act::Reveal(which.clone()));
    let input = input_of(kind, app, which, value, label, placeholder, id);
    let input = match takes {
        Takes::OnPress => input,
        Takes::AtOnce => input.with_attribute(azul::dom::AttributeType::Autofocus),
    };
    labelled(label, pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![pieces::column("flex-grow: 1; min-width: 0px;", vec![input]), eye]), css)
}

/// The label over what it is about.
pub(crate) fn labelled(label: &str, held: Dom, css: &str) -> Dom {
    pieces::column(css, vec![pieces::block("font-size: 12px;", pieces::text(t(label))), held]).with_class(s(LABELLED))
}

/// The line to type into, without its label.
fn input_of(kind: TextInputKind, app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str) -> Dom {
    let target = RefAny::new(FieldRef { app: app.clone(), field: which });
    TextInput::create()
        .with_kind(kind)
        .with_text(s(value))
        .with_placeholder(s(&t(placeholder)))
        .with_accessibility_name(s(&t(label)))
        .with_on_text_input(target.clone(), on_input as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(target.clone(), on_key as TextInputOnVirtualKeyDownCallbackType)
        .with_on_focus_lost(target, on_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s(id))
}

extern "C" fn on_area_input(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let update = keep(&mut data, state.get_text().as_str());
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// What stands in the box when it is left: a text that came in whole (pasted, dropped) counts like a typed one.
extern "C" fn on_area_blur(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> Update {
    keep(&mut data, state.get_text().as_str())
}

/// A labelled box for a text of many lines (a pasted key) that keeps what is typed in the drafts.
#[must_use]
pub(crate) fn area(app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str) -> Dom {
    let target = RefAny::new(FieldRef { app: app.clone(), field: which });
    let input = TextArea::create()
        .with_text(s(value))
        .with_placeholder(s(&t(placeholder)))
        .with_accessibility_name(s(&t(label)))
        .with_on_text_input(target.clone(), on_area_input as TextAreaOnTextInputCallbackType)
        .with_on_focus_lost(target, on_area_blur as TextAreaOnFocusLostCallbackType)
        .dom()
        .with_id(s(id))
        .with_css("height: 140px; font-family: monospace; font-size: 12px;");
    // the box has the height of the text area: the buttons under it start where it ends
    let held = pieces::column("height: 140px; flex-shrink: 0; min-width: 0px;", vec![input]);
    pieces::column("gap: 3px; min-width: 0px; flex-shrink: 0;", vec![pieces::block("font-size: 12px;", pieces::text(t(label))), held])
}

/// A box of fixed-width characters for a value to read or copy (an address, a line of DNS).
#[must_use]
pub(crate) fn code(text: &str) -> Dom {
    pieces::block(
        "font-family: monospace; font-size: 12px; word-break: break-all; min-width: 0px; user-select: text;",
        pieces::text(text),
    )
}

/// A text of many lines to read and copy: fixed-width, in a box that scrolls.
#[must_use]
pub(crate) fn code_block(id: &str, text: &str) -> Dom {
    let lines: Vec<Dom> = text.lines().map(|line| pieces::block("white-space: pre; min-height: 15px;", pieces::text(line))).collect();
    pieces::column(
        "font-family: monospace; font-size: 12px; user-select: text; padding: 10px; border: 1px solid system:separator; border-radius: 6px; background: system:control-background; overflow: auto; max-height: 320px; min-width: 0px; @theme(flora) { border-radius: 3px; background: system:under-page-background; }",
        lines,
    )
    .with_id(s(id))
}

#[cfg(test)]
#[path = "ws_look_test.rs"]
mod ws_look_test;
