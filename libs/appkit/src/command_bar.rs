//! The one search and command bar of every app (feature `azul`). The rules are in `command_bar_rules`.
//!
//! The bar is row 3 of the Home tab. It is a field with a glyph at its left.
//!
//! - Search is the default. Typing searches the document. The app highlights the matches.
//!   The bar shows `3 / 12` and two buttons for the previous and the next match.
//!   Enter finds the next match. Shift and Enter find the previous one.
//! - A `/` as the first character switches to command mode. The glyph becomes a slash.
//!   A popup lists the matching commands: icon, `/name`, argument hint, title and keys.
//!   Up, Down, Home and End move the highlight. Tab completes the name.
//!   Enter or a tap runs the command. A command with arguments takes the rest of the line (`/goto B3`).
//! - Escape clears the bar, which closes the popup and ends a search, and returns to search. A second Escape gives the keyboard back
//!   to the view. Two presses leave the bar. A press outside the popup closes it and keeps the text.
//! - Ctrl and F (Cmd and F on a Mac) focus the bar from anywhere in the window.
//!   It is the only shortcut. [`attach_shortcut`] registers it once, on the root of the frame.
//!   The app shows the bar first ([`BarHost::reveal`]): the Home tab comes forward and a folded band opens.
//!
//! The popup is a `<transient-window>`. It opens below the bar ([`Dock::Band`]) or above it ([`Dock::Foot`]).
//! The field keeps the keyboard. The popup is never taller than the room left above the keyboard.
//!
//! An app keeps a [`BarState`] in its state and registers its commands as a static table of [`Command`].
//! It implements [`BarHost`] for its state.
//! Commands run through the app's own action path: [`BarHost::run`] gets the `action` number of the table.
//!
//! ```ignore
//! impl BarHost for AppState {
//!     fn bar(&self) -> &BarState { &self.bar }
//!     fn bar_mut(&mut self) -> &mut BarState { &mut self.bar }
//!     fn commands(&self) -> &'static [Command] { &COMMANDS }
//!     fn scope(&self) -> &'static str { "app-bar-scope" } // "Search this folder"
//!     fn phone(&self) -> bool { self.phone }
//!     fn search(&mut self, _: &mut CallbackInfo, _: &RefAny, needle: &str) -> SearchStatus { self.find(needle) }
//!     fn step(&mut self, _: &mut CallbackInfo, _: &RefAny, forward: bool) -> SearchStatus { self.find_next(forward) }
//!     fn run(&mut self, i: &mut CallbackInfo, app: &RefAny, c: &Command, args: &str) -> Reply { self.act(i, app, c.action, args) }
//! }
//! // in the layout: command_bar::<AppState>(&app, &state, window_width)
//! // on the root of the frame: attach_shortcut::<AppState>(root, &app)
//! ```

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, TimerCallbackInfo,
        TimerCallbackReturn,
    },
    component::ComponentEventFilter,
    css::WindowBackgroundMaterial,
    dom::{
        AccessibilityInfo, AccessibilityRole, AccessibilityState, DomId, DomNodeId, FocusTarget, NodeData, NodeType,
        ScrollIntoViewOptions, VirtualKeyCode,
    },
    misc::{TransientAnchor, TransientDismiss},
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::AccessibilityStateVec,
    widgets::{Button, ButtonType, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
    window::TransientWindowConfig,
};

pub use crate::command_bar_rules::{
    Args, BarLimits, BarState, Capped, Command, Ctx, Effect, Hit, Key, Mode, Registry, ResultRow, Results, SearchStatus, ACTION_HELP,
    ACTION_SHORTCUTS, RESULT_ROWS,
};
use crate::{
    command_bar_rules::{popup_height, popup_room, popup_width, PopupKey, ROW_PX_DESKTOP, ROW_PX_PHONE},
    edit_line::bare_style,
    edit_line_rules::{search_css, search_metrics, BAND_ICON_COLUMN_PX, BAND_ICON_GAP_PX, LABEL_CSS},
    l10n::{is_key, t_args, t_label, translate, Arg},
    shortcuts::display_keys,
};

/// The DOM id of the bar's root.
pub const BAR_ID: &str = "__azbar";
/// The DOM id of the bar's field. Scenarios click it and type into it.
pub const INPUT_ID: &str = "__azbar_input";
/// The DOM id of the popup's list.
pub const LIST_ID: &str = "__azbar_list";
/// The prefix of the DOM ids of the popup's rows (`__azbar_row_0`).
pub const ROW_ID_PREFIX: &str = "__azbar_row_";

/// The room kept between the popup and the edge of the window or the keyboard, px.
const EDGE_PX: f32 = 8.0;
/// The time between those tries, ms. The focus a callback gives starts the field's editing session only after the callback.
const TICK_MS: u64 = 30;

/// Where the bar stands, which decides on which side of it the popup opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dock {
    /// In the band at the top of the window: the popup opens below the bar.
    Band,
    /// At the foot of the window: the popup opens above the bar.
    Foot,
}

/// What a command's run says back to the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The command ran. The bar clears and the popup closes.
    Done,
    /// The argument is wrong. The text stays and the sentence shows under the bar. A key of the resources or plain words.
    BadArgument(String),
}

/// What an app gives the bar: its state, its commands and what they run. The app implements this for the state struct it keeps in the
/// window's data.
pub trait BarHost: 'static {
    /// The bar's state.
    fn bar(&self) -> &BarState;
    /// The bar's state, to change it.
    fn bar_mut(&mut self) -> &mut BarState;
    /// The commands of the app, a static table.
    fn commands(&self) -> &'static [Command];
    /// What the bar searches, as the placeholder says it: a key of the resources or plain words (`Search Inbox`).
    fn scope(&self) -> &'static str;
    /// Whether the window is a phone's: bigger rows, no keys in the popup, and the keyboard closes after a command.
    fn phone(&self) -> bool;
    /// Where the bar stands. The Home band by default.
    fn dock(&self) -> Dock {
        Dock::Band
    }
    /// The text typed in search mode changed: the app searches its document and highlights the matches. An empty needle ends the search.
    fn search(&mut self, info: &mut CallbackInfo, app: &RefAny, needle: &str) -> SearchStatus;
    /// Enter and Shift and Enter in search mode, and the buttons beside the field: the next or the previous match.
    fn step(&mut self, info: &mut CallbackInfo, app: &RefAny, forward: bool) -> SearchStatus;
    /// A command runs. `command.action` is the app's own number. `args` is the text after the name, or the choice.
    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Command, args: &str) -> Reply;
    /// Ctrl and F were pressed: show the bar. The Home tab comes forward and a folded band opens. Returns whether anything changed, so
    /// that the window is built again before the bar takes the keyboard.
    fn reveal(&mut self, _info: &mut CallbackInfo, _app: &RefAny) -> bool {
        false
    }
    /// `/shortcuts` was run: show the page of the keys. Returns whether the app has one.
    fn show_shortcuts(&mut self, _info: &mut CallbackInfo, _app: &RefAny) -> bool {
        false
    }
    /// Whether the app has a page of keys. Without one `/shortcuts` is not listed, and on a phone it never is: it has no keys to name.
    fn has_shortcuts(&self) -> bool {
        false
    }
    /// Why the command cannot run now (a key of the resources or plain words), or `None`. The command stays listed, dimmed, with the reason.
    fn unavailable(&self, _command: &Command) -> Option<String> {
        None
    }
    /// What the search found as the app knows it now. A search that streams its results (a folder search) answers here, so that the
    /// count follows them. `None` shows what the last [`BarHost::search`] or [`BarHost::step`] returned.
    fn live_status(&self) -> Option<SearchStatus> {
        None
    }
    /// A line to show instead of "No command /xyz" for a name that is none. A key of the resources or plain words, or `None`.
    /// AzDrive tells a path or a program here to use `/go` or `/sh`.
    fn unknown_hint(&self, _typed: &str) -> Option<String> {
        None
    }
    /// What the search found, listed for the results popover under the bar: the best `limit` rows and how many there are. `None`
    /// (the default) shows no popover: the app shows its results in its own view, as it did before, and the count and the two step
    /// buttons stand beside the field. An app that answers here shows its page below the popover and keeps its own view for
    /// [`BarHost::show_all`].
    fn results(&self, _limit: usize) -> Option<Results> {
        None
    }
    /// Enter or a tap on row `row` of the results popover: the app goes to that result. The search ends, and the app clears the bar
    /// (`put_text` with an empty text), or the kit does it when the app leaves the text.
    fn open_result(&mut self, _info: &mut CallbackInfo, _app: &RefAny, _row: usize) {}
    /// The last row of the results popover, or Shift and Enter: the app opens its own view of all the results. It answers
    /// [`BarHost::results`] with `None` from then on, until the search ends.
    fn show_all(&mut self, _info: &mut CallbackInfo, _app: &RefAny) {}
}

// ==== The words ====

/// A key of the resources said in a callback, or plain words as they are.
fn say_in(info: &CallbackInfo, text: &str) -> String {
    if is_key(text) {
        translate(info, text, &[])
    } else {
        text.to_string()
    }
}

/// The commands with their words and reasons, said by `say`.
fn context<S: BarHost>(host: &S, say: &dyn Fn(&str) -> String) -> Ctx<'static> {
    let registry = Registry::new(host.commands(), host.has_shortcuts() && !host.phone(), host.bar().limits().max_commands);
    let mut titles = Vec::with_capacity(registry.count());
    let mut reasons = Vec::with_capacity(registry.count());
    for index in 0..registry.count() {
        let command = registry.get(index);
        titles.push(command.map_or_else(String::new, |c| if c.title.is_empty() { c.name.to_string() } else { say(c.title) }));
        reasons.push(command.and_then(|c| host.unavailable(c)).map(|reason| say(&reason)));
    }
    Ctx { registry, titles, reasons }
}

/// [`context`] in a callback.
fn context_in<S: BarHost>(info: &CallbackInfo, host: &S) -> Ctx<'static> {
    context(host, &|text: &str| say_in(info, text))
}

// ==== The DOM ====

/// The bar: the field with its mode glyph, the count and the buttons of a search, and the popup of the commands.
///
/// `window_width` is the width of the window in px (`LayoutCallbackInfo::get_window_width`): the popup is as wide as a phone's window less
/// its margins, and at most 520 px elsewhere.
#[must_use]
pub fn command_bar<S: BarHost>(app: &RefAny, host: &S, window_width: f32) -> Dom {
    let bar = host.bar();
    let phone = host.phone();
    let command_mode = bar.mode() == Mode::Command;
    let needle = bar.needle();
    // a search shows its results as a popover under the bar when the app offers one: the count and the step buttons are for an app
    // that shows them in its own view
    let found = if bar.results_wanted() { host.results(RESULT_ROWS) } else { None };
    let searching = !command_mode && !needle.is_empty() && found.is_none();
    let scope = t_label(host.scope());
    // a phone's line is too short for the hint about commands: it shows what the search covers
    let placeholder = if phone { scope.clone() } else { t_args("kit-bar-placeholder", &[("scope", Arg::from(scope.as_str()))]) };
    let height = if phone { 40.0 } else { 30.0 };

    let glyph = if command_mode {
        Dom::create_div()
            .with_css(format!("display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 0; flex-shrink: 0; width: {BAND_ICON_COLUMN_PX}px; margin-right: {BAND_ICON_GAP_PX}px;"))
            .with_child(Dom::create_span_with_text(AzString::from("/")).with_css(
                "font-family: monospace; font-size: 18px; font-weight: 700; color: system:accent;",
            ))
    } else {
        crate::edit_line::search_glyph()
    };
    // a line of italic text on the band with no box round it: the magnifier at its start says what it is
    let field = TextInput::create()
        .with_text(AzString::from(bar.text()))
        .with_placeholder(AzString::from(placeholder))
        .with_accessibility_name(AzString::from(t_label("kit-bar-field")))
        .with_container_style(bare_style(&search_css(search_metrics(phone))))
        .with_label_style(bare_style(LABEL_CSS))
        .with_on_text_input(app.clone(), on_text::<S> as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_key::<S> as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_id(AzString::from(INPUT_ID))
        .with_css("flex-grow: 1; min-width: 0px;");

    let mut row = Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px; min-height: {height}px; box-sizing: border-box; border-bottom: 1px solid system:secondary-text;"
        ))
        .with_child(glyph)
        .with_child(field);
    let status = host.live_status().unwrap_or_else(|| bar.search_status());
    if searching {
        row.add_child(count_label(status));
        row.add_child(step_button::<S>(app, false));
        row.add_child(step_button::<S>(app, true));
    }

    let ctx = if bar.popup_open() { Some(context(host, &|text: &str| t_label(text))) } else { None };
    let expanded = if bar.popup_open() || found.is_some() { AccessibilityState::Expanded } else { AccessibilityState::Collapsed };
    let announce = announcement(bar, status, ctx.as_ref(), found.as_ref());
    Dom::create_div()
        .with_id(AzString::from(BAR_ID))
        .with_css("position: relative; display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
        .with_accessibility_info(AccessibilityInfo {
            states: AccessibilityStateVec::from_vec(vec![expanded]),
            ..AccessibilityInfo::named(AzString::from(t_label("kit-bar-field")), AccessibilityRole::ComboBox)
        })
        .with_child(row)
        .with_child(live_region(&announce))
        .with_child(popup::<S>(app, host, ctx.as_ref(), found.as_ref(), window_width))
}

/// The count at the right of a search: `3 / 12`, or that nothing was found.
fn count_label(status: SearchStatus) -> Dom {
    let text = if status.total == 0 { t_label("kit-bar-no-matches") } else { status.label(true) };
    Dom::create_span_with_text(AzString::from(text)).with_css(
        "flex-grow: 0; flex-shrink: 0; margin: 0px 6px; font-size: 12px; white-space: nowrap; color: system:secondary-text;",
    )
}

/// What a screen reader is told when the bar changes: the mode, the number of commands, the match shown.
fn announcement(bar: &BarState, status: SearchStatus, ctx: Option<&Ctx<'_>>, found: Option<&Results>) -> String {
    if let Some(found) = found {
        return if found.total == 0 {
            t_label(if found.searching { "kit-bar-searching" } else { "kit-bar-no-matches" })
        } else {
            t_args("kit-bar-announce-results", &[("count", Arg::from(i64::try_from(found.total).unwrap_or(i64::MAX)))])
        };
    }
    match (bar.mode(), ctx) {
        (Mode::Command, Some(_)) => {
            let n = bar.hits().len();
            if n == 0 {
                t_args("kit-bar-no-command", &[("name", Arg::from(bar.typed().trim()))])
            } else {
                t_args("kit-bar-announce-commands", &[("count", Arg::from(i64::try_from(n).unwrap_or(i64::MAX)))])
            }
        }
        (Mode::Command, None) => String::new(),
        (Mode::Search, _) if bar.needle().is_empty() => String::new(),
        (Mode::Search, _) => {
            if status.total == 0 {
                t_label("kit-bar-no-matches")
            } else {
                status.label(true)
            }
        }
    }
}

/// The node a screen reader hears changes of. It is on the page and too small to see.
fn live_region(text: &str) -> Dom {
    Dom::create_span_with_text(AzString::from(text))
        .with_css("display: block; height: 1px; width: 1px; overflow: hidden; font-size: 1px; color: transparent;")
        .with_accessibility_info(AccessibilityInfo {
            is_live_region: true,
            ..AccessibilityInfo::named(AzString::from(text), AccessibilityRole::StaticText)
        })
}

/// The button for the previous or the next match.
fn step_button<S: BarHost>(app: &RefAny, forward: bool) -> Dom {
    let (icon, name) = if forward { ("keyboard_arrow_down", "kit-bar-next") } else { ("keyboard_arrow_up", "kit-bar-previous") };
    Button::with_type(AzString::from(""), ButtonType::Link)
        .with_icon(AzString::from(icon))
        .with_on_click(RefAny::new(StepRef { app: app.clone(), forward }), on_step_button::<S> as ButtonOnClickCallbackType)
        .dom()
        .with_accessibility_name(AzString::from(t_label(name)))
        .with_css("flex-grow: 0; flex-shrink: 0;")
}

/// What a step button needs: the app and the direction.
struct StepRef {
    app: RefAny,
    forward: bool,
}

/// The popup: a `<transient-window>` that holds the list while it is open.
fn popup<S: BarHost>(app: &RefAny, host: &S, ctx: Option<&Ctx<'_>>, found: Option<&Results>, window_width: f32) -> Dom {
    let bar = host.bar();
    let anchor = match host.dock() {
        Dock::Band => TransientAnchor::Bottom,
        Dock::Foot => TransientAnchor::Top,
    };
    let base = if ctx.is_some() || found.is_some() { TransientWindowConfig::opened() } else { TransientWindowConfig::closed() };
    // The window is as wide as the bar and the panel is narrower. The panel paints its own background and its rounded corners.
    // The rest of the window is clear, so the page shows beside the panel.
    let config = base
        .with_anchor(anchor)
        .with_dismiss(TransientDismiss::OutsideOnly)
        .with_material(WindowBackgroundMaterial::Transparent);
    let mut node = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(config))).with_callback(
        EventFilter::Component(ComponentEventFilter::Dismissed),
        app.clone(),
        on_dismissed::<S>,
    );
    if let Some(ctx) = ctx {
        node.add_child(list::<S>(app, host, ctx, window_width, bar));
    } else if let Some(found) = found {
        node.add_child(results_list::<S>(app, host, found, window_width, bar));
    }
    node
}

/// The list of what the search found: a row for each of the best results, and the row that opens them all.
fn results_list<S: BarHost>(app: &RefAny, host: &S, found: &Results, window_width: f32, bar: &BarState) -> Dom {
    let phone = host.phone();
    let row_px = if phone { ROW_PX_PHONE } else { ROW_PX_DESKTOP };
    let listed = found.rows.len();
    let more = listed > 0;
    let height = popup_height(listed + usize::from(more) + usize::from(listed == 0), row_px, bar.room_px());
    let mut panel = Dom::create_div()
        .with_id(AzString::from(LIST_ID))
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_list_key::<S>)
        .with_css(format!(
            "display: flex; flex-direction: column; width: {}px; max-width: 100%; max-height: {height}px; overflow-y: auto; \
             box-sizing: border-box; padding: 4px 0px; background: system:window-background; color: system:text; \
             border: 1px solid system:separator; border-radius: 8px;",
            popup_width(window_width, phone)
        ))
        .with_accessibility_info(AccessibilityInfo::named(AzString::from(t_label("kit-bar-results")), AccessibilityRole::List));
    for (i, found_row) in found.rows.iter().enumerate() {
        panel.add_child(result_row::<S>(app, i, found_row, i == bar.result_row(), phone));
    }
    if more {
        let count = i64::try_from(found.total).unwrap_or(i64::MAX);
        let text = t_args("kit-bar-show-all", &[("count", Arg::from(count))]);
        let all = ResultRow { icon: String::from("list"), name: text, detail: String::new() };
        panel.add_child(result_row::<S>(app, listed, &all, listed == bar.result_row(), phone));
    }
    if listed == 0 {
        panel.add_child(line(&t_label(if found.searching { "kit-bar-searching" } else { "kit-bar-no-matches" }), false, row_px));
    }
    panel
}

/// One row of the results: the icon, the name, and where it is.
fn result_row<S: BarHost>(app: &RefAny, i: usize, row: &ResultRow, selected: bool, phone: bool) -> Dom {
    let row_px = if phone { ROW_PX_PHONE } else { ROW_PX_DESKTOP };
    let colors = if selected { "background: system:selection-background; color: system:selection-text;" } else { "" };
    let font = if phone { 16 } else { 13 };
    let states = vec![if selected {
        AccessibilityState::Selected
    } else {
        AccessibilityState::Unselected
    }];
    let described = if row.detail.is_empty() { row.name.clone() } else { format!("{}, {}", row.name, row.detail) };
    let mut dom = Dom::create_div()
        .with_id(AzString::from(format!("{ROW_ID_PREFIX}{i}")))
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; min-height: {row_px}px; padding: 0px 12px; \
             box-sizing: border-box; cursor: default; font-size: {font}px; {colors}"
        ))
        .with_accessibility_info(AccessibilityInfo {
            states: AccessibilityStateVec::from_vec(states),
            ..AccessibilityInfo::named(AzString::from(described), AccessibilityRole::ListItem)
        })
        .with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(RowRef { app: app.clone(), row: i }),
            on_result_row::<S>,
        )
        .with_child(
            Dom::create_icon(AzString::from(row.icon.as_str()))
                .with_css("flex-grow: 0; flex-shrink: 0; font-size: 18px; margin-right: 10px;"),
        )
        .with_child(
            Dom::create_span_with_text(AzString::from(row.name.as_str()))
                .with_css("flex-grow: 0; flex-shrink: 1; min-width: 0px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;"),
        );
    if !row.detail.is_empty() {
        dom.add_child(Dom::create_span_with_text(AzString::from(row.detail.as_str())).with_css(
            "flex-grow: 1; flex-shrink: 1; min-width: 0px; margin-left: 12px; opacity: 0.7; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;",
        ));
    }
    dom
}

/// The list of rows, the line for an unknown name and the line for a bad argument.
fn list<S: BarHost>(app: &RefAny, host: &S, ctx: &Ctx<'_>, window_width: f32, bar: &BarState) -> Dom {
    let phone = host.phone();
    let row_px = if phone { ROW_PX_PHONE } else { ROW_PX_DESKTOP };
    let rows = bar.hits().len().max(usize::from(bar.unknown().is_some()));
    let height = popup_height(rows + usize::from(bar.message().is_some()), row_px, bar.room_px());
    let mut panel = Dom::create_div()
        .with_id(AzString::from(LIST_ID))
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_list_key::<S>)
        .with_css(format!(
            "display: flex; flex-direction: column; width: {}px; max-width: 100%; max-height: {height}px; overflow-y: auto; \
             box-sizing: border-box; padding: 4px 0px; background: system:window-background; color: system:text; \
             border: 1px solid system:separator; border-radius: 8px;",
            popup_width(window_width, phone)
        ))
        .with_accessibility_info(AccessibilityInfo::named(AzString::from(t_label("kit-bar-commands")), AccessibilityRole::List));
    for (i, hit) in bar.hits().iter().enumerate() {
        if let Some(command) = ctx.registry.get(hit.index) {
            panel.add_child(row::<S>(app, i, hit, command, ctx, i == bar.highlight(), phone));
        }
    }
    if let Some(name) = bar.unknown() {
        let text = match host.unknown_hint(name) {
            Some(hint) => t_label(&hint),
            None => t_args("kit-bar-no-command", &[("name", Arg::from(name))]),
        };
        panel.add_child(line(&text, false, row_px));
    }
    if let Some(message) = bar.message() {
        panel.add_child(line(&t_label(message), true, row_px));
    }
    panel
}

/// A line of the popup that is no command: the unknown name, a bad argument.
fn line(text: &str, problem: bool, row_px: f32) -> Dom {
    let color = if problem { "system:danger" } else { "system:secondary-text" };
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; min-height: {row_px}px; padding: 0px 12px; font-size: 13px; color: {color};"
        ))
        .with_child(Dom::create_span_with_text(AzString::from(text)))
}

/// One row: the icon, `/name` with its hint, the title and the keys.
fn row<S: BarHost>(app: &RefAny, i: usize, hit: &Hit, command: &Command, ctx: &Ctx<'_>, selected: bool, phone: bool) -> Dom {
    let row_px = if phone { ROW_PX_PHONE } else { ROW_PX_DESKTOP };
    let reason = ctx.reason(hit.index);
    let name = match (hit.choice, command.args) {
        (Some(c), Args::Choice(choices)) => format!("/{} {}", command.name, choices.get(c).copied().unwrap_or("")),
        _ => format!("/{}", command.name),
    };
    let hint = if hit.choice.is_none() { command.args.hint() } else { "" };
    let title = ctx.title(hit.index);
    let keys = if phone || command.keys.is_empty() { String::new() } else { display_keys(command.keys, cfg!(target_os = "macos")) };
    let subtitle = reason.unwrap_or(title);
    let colors = if selected { "background: system:selection-background; color: system:selection-text;" } else { "" };
    let dim = if reason.is_some() { "opacity: 0.55;" } else { "" };
    let font = if phone { 16 } else { 13 };

    let icon = if command.icon.is_empty() {
        Dom::create_div().with_css("flex-grow: 0; flex-shrink: 0; width: 18px; margin-right: 10px;")
    } else {
        Dom::create_icon(AzString::from(command.icon)).with_css("flex-grow: 0; flex-shrink: 0; font-size: 18px; margin-right: 10px;")
    };
    let mut states = vec![if selected {
        AccessibilityState::Selected
    } else {
        AccessibilityState::Unselected
    }];
    if reason.is_some() {
        states.push(AccessibilityState::Unavailable);
    }
    let described = if keys.is_empty() { title.to_string() } else { format!("{title}, {keys}") };
    let mut dom = Dom::create_div()
        .with_id(AzString::from(format!("{ROW_ID_PREFIX}{i}")))
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; min-height: {row_px}px; padding: 0px 12px; \
             box-sizing: border-box; cursor: default; font-size: {font}px; {colors} {dim}"
        ))
        .with_accessibility_info(AccessibilityInfo {
            states: AccessibilityStateVec::from_vec(states),
            ..AccessibilityInfo::named(AzString::from(described), AccessibilityRole::ListItem)
        })
        .with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(RowRef { app: app.clone(), row: i }),
            on_row::<S>,
        )
        .with_child(icon)
        .with_child(Dom::create_span_with_text(AzString::from(name)).with_css(
            "flex-grow: 0; flex-shrink: 0; font-family: monospace; font-weight: 600; white-space: nowrap;",
        ));
    if !hint.is_empty() {
        dom.add_child(
            Dom::create_span_with_text(AzString::from(hint))
                .with_css("flex-grow: 0; flex-shrink: 0; margin-left: 6px; opacity: 0.7; white-space: nowrap;"),
        );
    }
    dom.add_child(Dom::create_span_with_text(AzString::from(subtitle)).with_css(
        "flex-grow: 1; flex-shrink: 1; min-width: 0px; margin-left: 12px; opacity: 0.75; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;",
    ));
    if !keys.is_empty() {
        // The keys: a key symbol with an icon (command, option, an arrow) is an icon of the icon
        // font. The characters are in no face an app bundles, and a text that holds one makes the
        // layout wait for the system's fonts.
        dom.add_child(
            Dom::create_key_hint(AzString::from(keys))
                .with_css("flex-grow: 0; flex-shrink: 0; margin-left: 12px; opacity: 0.7; white-space: nowrap;"),
        );
    }
    dom
}

/// What a row needs: the app and its place in the list.
struct RowRef {
    app: RefAny,
    row: usize,
}

// ==== The window's keys ====

/// Registers Ctrl and F (Cmd and F on a Mac) on `root`, the root of the frame: the one place an app wires the shortcut. The bar takes the
/// keyboard from anywhere in the window.
#[must_use]
pub fn attach_shortcut<S: BarHost>(root: Dom, app: &RefAny) -> Dom {
    root.with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_window_key::<S>)
}

/// The keys of the one shortcut, as the shortcut tables of the apps write them. The kit handles them: an app lists them and binds nothing.
pub const SHORTCUT_KEYS: &str = "Mod+F";

/// Whether the key and the modifiers are the shortcut that focuses the bar.
#[must_use]
pub fn is_focus_shortcut(code: VirtualKeyCode, primary: bool, alt: bool, shift: bool) -> bool {
    code == VirtualKeyCode::F && primary && !alt && !shift
}

extern "C" fn on_window_key<S: BarHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(code) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let m = info.get_key_modifiers();
    if !is_focus_shortcut(code, m.primary_down(), m.alt, m.shift) {
        return Update::DoNothing;
    }
    info.stop_propagation();
    info.prevent_default();
    with_state::<S>(&mut data, &mut info, |info, app, s| focus_bar(s, info, app))
}

/// The bar takes the keyboard: the app shows it first (the Home tab, an open band), then the field is focused as soon as it is on the page.
/// An app calls this from its own "search" button too.
pub fn focus_bar<S: BarHost>(s: &mut S, info: &mut CallbackInfo, app: &RefAny) -> Update {
    let changed = s.reveal(info, app);
    if !changed && focus_input(info) {
        if s.phone() {
            info.request_soft_keyboard(true);
        }
        s.bar_mut().want_caret();
        start_ticks::<S>(info, app);
        return Update::RefreshDom;
    }
    s.bar_mut().want_focus();
    start_ticks::<S>(info, app);
    Update::RefreshDom
}

/// Runs the work the window does a moment after a rebuild: the keyboard to the field, the caret behind the text.
fn start_ticks<S: BarHost>(info: &mut CallbackInfo, app: &RefAny) {
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_tick::<S>, get_time).with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS))),
    );
}

extern "C" fn on_tick<S: BarHost>(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut info = info.callback_info;
    let Some(mut guard) = data.downcast_mut::<S>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let phone = guard.phone();
    let bar = guard.bar_mut();
    if bar.take_reopen() {
        // the window has seen the popup closed: the line the command said is shown in a popup again
        return if bar.focus_wanted() || bar.caret_due() {
            TimerCallbackReturn::continue_and_refresh_dom()
        } else {
            TimerCallbackReturn::terminate_and_refresh_dom()
        };
    }
    if bar.focus_wanted() {
        if focus_input(&mut info) {
            bar.focus_given();
            if phone {
                info.request_soft_keyboard(true);
            }
            // the field's editing session starts after this callback: the caret moves on the next tick
            return TimerCallbackReturn::continue_unchanged();
        }
        return if bar.focus_tick() { TimerCallbackReturn::continue_unchanged() } else { TimerCallbackReturn::terminate_unchanged() };
    }
    if bar.caret_due() {
        caret_to_end(&mut info);
        bar.caret_done();
    }
    TimerCallbackReturn::terminate_unchanged()
}

// ==== The field's callbacks ====

/// Runs `f` on the app's state with the app handle.
fn with_state<S: BarHost>(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut CallbackInfo, &RefAny, &mut S) -> Update,
) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<S>() else {
        return Update::DoNothing;
    };
    f(info, &app, &mut guard)
}

extern "C" fn on_text<S: BarHost>(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_state::<S>(&mut data, &mut info, |info, app, s| text_changed(s, info, app, &text));
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// The field reported new text: the bar ranks the commands again, or the app searches again.
fn text_changed<S: BarHost>(s: &mut S, info: &mut CallbackInfo, app: &RefAny, text: &str) -> Update {
    let before = s.bar().mode();
    let ctx = context_in(info, s);
    let (replacement, caps) = s.bar_mut().set_text(text, &ctx);
    report(s.bar_mut(), &caps);
    if let Some(cut) = replacement {
        set_input_text(info, &cut);
    }
    match s.bar().mode() {
        Mode::Search => {
            let needle = s.bar().needle().to_string();
            let status = s.search(info, app, &needle);
            s.bar_mut().set_search_status(status);
            sync_results(s);
            measure_room(info, s);
        }
        Mode::Command => {
            if before == Mode::Search {
                // a command line is no search: the highlights of the last one go
                let status = s.search(info, app, "");
                s.bar_mut().set_search_status(status);
            }
            measure_room(info, s);
        }
    }
    Update::RefreshDom
}

/// The bar learns what the app lists for the results popover now: how many rows, how many found, and whether it offers one. The popover
/// is built from the app's own answer; the keys need the numbers.
fn sync_results<S: BarHost>(s: &mut S) {
    let (listed, total, offered) = s.results(RESULT_ROWS).map_or((0, 0, false), |r| (r.rows.len(), r.total, true));
    s.bar_mut().set_results(listed, total, offered);
}

/// Prints one line per cap that was hit for the first time.
fn report(bar: &mut BarState, caps: &[Capped]) {
    for cap in caps {
        if bar.first_report(*cap) {
            eprintln!("[azul-appkit] command bar: {}", bar.report_line(*cap));
        }
    }
}

/// Measures the room between the bar and the edge of the window or the keyboard, for the next build of the popup. The popup takes at most
/// half the window ([`popup_room`]).
fn measure_room<S: BarHost>(info: &CallbackInfo, s: &mut S) {
    let Some(node) = node_of(info, INPUT_ID) else {
        return;
    };
    let Some(rect) = info.get_node_rect(node).into_option() else {
        return;
    };
    let window = info.get_current_window_state().size.dimensions;
    let keyboard = info.get_keyboard_inset();
    let room = match s.dock() {
        Dock::Band => window.height - keyboard - (rect.origin.y + rect.size.height),
        Dock::Foot => rect.origin.y,
    };
    s.bar_mut().set_room_px(popup_room(window.height, room - EDGE_PX));
}

extern "C" fn on_key<S: BarHost>(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let code = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let m = info.get_key_modifiers();
    let key = code.and_then(|code| key_of(code, m.shift)).filter(|_| !m.ctrl && !m.alt && !m.meta);
    let update = match key {
        Some(key) => with_state::<S>(&mut data, &mut info, |info, app, s| pressed(s, info, app, key)),
        None => Update::DoNothing,
    };
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// The bar's key of a virtual key, with Shift as it was held.
#[must_use]
pub fn key_of(code: VirtualKeyCode, shift: bool) -> Option<Key> {
    Some(match code {
        VirtualKeyCode::Up => Key::Up,
        VirtualKeyCode::Down => Key::Down,
        VirtualKeyCode::Home => Key::Home,
        VirtualKeyCode::End => Key::End,
        VirtualKeyCode::PageUp => Key::PageUp,
        VirtualKeyCode::PageDown => Key::PageDown,
        // Shift and Tab moves the focus back, as everywhere
        VirtualKeyCode::Tab if !shift => Key::Tab,
        VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter => {
            if shift {
                Key::ShiftEnter
            } else {
                Key::Enter
            }
        }
        VirtualKeyCode::Escape => Key::Escape,
        _ => return None,
    })
}

/// A key in the field: the bar decides, the window carries it out.
fn pressed<S: BarHost>(s: &mut S, info: &mut CallbackInfo, app: &RefAny, key: Key) -> Update {
    let ctx = context_in(info, s);
    sync_results(s);
    // the window may have been resized, or the keyboard may have come or gone, since the text last changed: the room is measured on
    // every key while a popup shows
    if s.bar().popup_open() || s.bar().results_open() {
        measure_room(info, s);
    }
    let effect = s.bar_mut().press(key, &ctx);
    if effect == Effect::Pass {
        return Update::DoNothing;
    }
    info.stop_propagation();
    // Escape cleared the bar: the engine takes the keyboard from the field with the popup and its own Escape lets go of the focus, so
    // the field asks for it again. The next Escape gives the keyboard to the view.
    let keeps_keyboard = key == Key::Escape && matches!(effect, Effect::Redraw | Effect::Clear);
    let update = apply(s, info, app, effect, &ctx);
    if keeps_keyboard {
        s.bar_mut().want_focus();
        start_ticks::<S>(info, app);
    }
    update
}

/// Carries out what a key or a tap on a row asked for.
fn apply<S: BarHost>(s: &mut S, info: &mut CallbackInfo, app: &RefAny, effect: Effect, ctx: &Ctx<'_>) -> Update {
    match effect {
        Effect::Pass | Effect::Nothing => Update::DoNothing,
        Effect::Redraw => {
            let row = if s.bar().results_open() { s.bar().result_row() } else { s.bar().highlight() };
            reveal_row(info, row);
            Update::RefreshDom
        }
        Effect::Complete(text) => {
            set_input_text(info, &text);
            s.bar_mut().want_caret();
            start_ticks::<S>(info, app);
            Update::RefreshDom
        }
        Effect::Clear => {
            set_input_text(info, "");
            let status = s.search(info, app, "");
            s.bar_mut().set_search_status(status);
            Update::RefreshDom
        }
        Effect::Step { forward } => {
            let status = s.step(info, app, forward);
            s.bar_mut().set_search_status(status);
            Update::RefreshDom
        }
        Effect::Run { index, args } => run_command(s, info, app, ctx, index, &args),
        Effect::Blur => {
            info.clear_focus();
            Update::RefreshDom
        }
        Effect::OpenResult { row } => {
            s.open_result(info, app, row);
            s.bar_mut().reset(ctx);
            set_input_text(info, "");
            if s.phone() {
                info.clear_focus();
            }
            Update::RefreshDom
        }
        Effect::ShowAll => {
            s.show_all(info, app);
            sync_results(s);
            // the results popover took the keyboard from the field on its way out: the field asks for it again
            s.bar_mut().want_focus();
            start_ticks::<S>(info, app);
            Update::RefreshDom
        }
    }
}

/// A command was chosen: the kit answers `/help` and `/shortcuts`, the app the rest.
fn run_command<S: BarHost>(s: &mut S, info: &mut CallbackInfo, app: &RefAny, ctx: &Ctx<'_>, index: usize, args: &str) -> Update {
    let Some(command) = ctx.registry.get(index) else {
        return Update::DoNothing;
    };
    match command.action {
        ACTION_HELP => {
            // the list of every command: a bare slash
            s.bar_mut().set_text("/", ctx);
            set_input_text(info, "/");
            measure_room(info, s);
            s.bar_mut().want_caret();
            start_ticks::<S>(info, app);
            Update::RefreshDom
        }
        ACTION_SHORTCUTS => {
            if s.show_shortcuts(info, app) {
                finish_run(s, info, ctx, index, command, "");
            }
            Update::RefreshDom
        }
        _ => {
            println!("AZAPP_COMMAND {}", command.name);
            match s.run(info, app, command, args) {
                Reply::Done => {
                    finish_run(s, info, ctx, index, command, args);
                    Update::RefreshDom
                }
                Reply::BadArgument(message) => {
                    s.bar_mut().say(message);
                    Update::RefreshDom
                }
            }
        }
    }
}

/// A command ran: it counts, the bar clears and the popup closes. On a phone the keyboard closes.
fn finish_run<S: BarHost>(s: &mut S, info: &mut CallbackInfo, ctx: &Ctx<'_>, index: usize, command: &Command, args: &str) {
    let line = BarState::line_of(command, args);
    s.bar_mut().ran(ctx, index, &line);
    s.bar_mut().reset(ctx);
    set_input_text(info, "");
    if s.phone() {
        info.clear_focus();
    }
}

extern "C" fn on_row<S: BarHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, row)) = data.downcast_ref::<RowRef>().map(|r| (r.app.clone(), r.row)) else {
        return Update::DoNothing;
    };
    info.stop_propagation();
    with_state::<S>(&mut app, &mut info, |info, app, s| {
        let ctx = context_in(info, s);
        s.bar_mut().highlight_row(row);
        let effect = s.bar_mut().press(Key::Enter, &ctx);
        apply(s, info, app, effect, &ctx)
    })
}

extern "C" fn on_result_row<S: BarHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, row)) = data.downcast_ref::<RowRef>().map(|r| (r.app.clone(), r.row)) else {
        return Update::DoNothing;
    };
    info.stop_propagation();
    with_state::<S>(&mut app, &mut info, |info, app, s| {
        let ctx = context_in(info, s);
        sync_results(s);
        s.bar_mut().highlight_result(row);
        let effect = s.bar_mut().press(Key::Enter, &ctx);
        apply(s, info, app, effect, &ctx)
    })
}

extern "C" fn on_step_button<S: BarHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, forward)) = data.downcast_ref::<StepRef>().map(|r| (r.app.clone(), r.forward)) else {
        return Update::DoNothing;
    };
    info.stop_propagation();
    with_state::<S>(&mut app, &mut info, |info, app, s| {
        let status = s.step(info, app, forward);
        s.bar_mut().set_search_status(status);
        Update::RefreshDom
    })
}

extern "C" fn on_dismissed<S: BarHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state::<S>(&mut data, &mut info, |info, app, s| {
        s.bar_mut().close_popup();
        // what the popup's window left for this window (a key that runs a command)
        let Some(effect) = s.bar_mut().take_deferred() else {
            return Update::RefreshDom;
        };
        let ctx = context_in(info, s);
        let update = apply(s, info, app, effect, &ctx);
        let said = s.bar().message().is_some();
        if said {
            // the command said something (a bad argument, a reason): the popup is closed now, so it comes back with the line
            s.bar_mut().reopen_later();
        }
        if !s.phone() {
            // the popup took the keyboard from the field on its way out
            s.bar_mut().want_focus();
        }
        if said || !s.phone() {
            start_ticks::<S>(info, app);
        }
        update
    })
}

/// The keys of a list reach the popup on a desktop: the shell hands a popup that leaves the focus on its field the keys that move in a
/// list (Up, Down, Home, End, Page Up, Page Down, Enter) and the field never hears them. This runs in the popup's window and moves the
/// highlight. A key that asks for more than that (Enter runs a command) is left for the main window and the popup is dismissed: the
/// main window hears `Dismissed` and carries it out.
extern "C" fn on_list_key<S: BarHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(code) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let m = info.get_key_modifiers();
    if m.ctrl || m.alt || m.meta {
        return Update::DoNothing;
    }
    let Some(key) = key_of(code, m.shift).filter(|k| !matches!(k, Key::Tab | Key::Escape)) else {
        return Update::DoNothing;
    };
    // the list is in the main window's document too: only the popup window's copy answers
    let list = info.get_hit_node();
    let Some(popup) = info.get_parent(list).into_option() else {
        return Update::DoNothing;
    };
    if info.get_parent(popup).into_option().is_some() {
        return Update::DoNothing;
    }
    info.prevent_default();
    with_state::<S>(&mut data, &mut info, |info, _app, s| {
        let ctx = context_in(info, s);
        sync_results(s);
        match s.bar_mut().list_key(key, &ctx) {
            PopupKey::Ignore => Update::DoNothing,
            PopupKey::Redraw => Update::RefreshDom,
            PopupKey::Dismiss => {
                // the engine closes the window as the user's own close and the main window hears `Dismissed` (`on_dismissed`). The state
                // keeps the popup open until then: a rebuild that found it closed would close it first, and no `Dismissed` would come.
                info.set_transient_window_open(popup, false);
                Update::DoNothing
            }
        }
    })
}

// ==== The field ====

/// The DOM node with this id, when it is on the page.
fn node_of(info: &CallbackInfo, id: &str) -> Option<DomNodeId> {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(id));
    (node.into_raw() != 0).then_some(DomNodeId { dom, node })
}

/// Puts `text` into the field. The field's own text outranks a rebuild until the app sets it.
fn set_input_text(info: &mut CallbackInfo, text: &str) {
    if let Some(node) = node_of(info, INPUT_ID) {
        TextInput::set_text_in(*info, node, AzString::from(text));
    }
}

/// The field takes the keyboard. `false` when it is not on the page.
fn focus_input(info: &mut CallbackInfo) -> bool {
    match node_of(info, INPUT_ID) {
        Some(node) => {
            info.set_focus(FocusTarget::Id(node));
            true
        }
        None => false,
    }
}

/// The app puts `text` into the bar (a saved search run again, a tab that comes back with its search). The field and the bar's state
/// take it. The app starts its own search: nothing is reported back.
pub fn put_text<S: BarHost>(info: &mut CallbackInfo, s: &mut S, text: &str) {
    let ctx = context_in(info, s);
    let (replacement, caps) = s.bar_mut().set_text(text, &ctx);
    report(s.bar_mut(), &caps);
    set_input_text(info, replacement.as_deref().unwrap_or(text));
    sync_results(s);
    if s.bar().mode() == Mode::Command || s.bar().results_open() {
        measure_room(info, s);
    }
}

/// The caret goes behind the text of the field.
fn caret_to_end(info: &mut CallbackInfo) {
    let Some(container) = node_of(info, INPUT_ID) else {
        return;
    };
    // the field's text leaf, where `TextInput::set_text_in` writes
    let leaf = info
        .get_first_child(container)
        .into_option()
        .and_then(|line| info.get_first_child(line).into_option())
        .unwrap_or(container);
    info.move_cursor_to_document_end(leaf, false);
}

/// The highlighted row scrolls into view of the popup.
fn reveal_row(info: &mut CallbackInfo, row: usize) {
    if let Some(node) = node_of(info, &format!("{ROW_ID_PREFIX}{row}")) {
        info.scroll_node_into_view(node, ScrollIntoViewOptions::default());
    }
}

#[cfg(test)]
#[path = "command_bar_test.rs"]
mod command_bar_test;
