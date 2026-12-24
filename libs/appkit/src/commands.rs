//! What can be done with one thing, drawn from one list ([`crate::commands_rules::Commands`]): the main button with the "..." at the
//! end of a row or in the head of a card ([`bar`]), the context menu of the row ([`on`]), and on a phone the sheet from below
//! ([`sheet`]). And the two other things that rows of buttons were used for: one out of a few ([`choice`]) and on or off ([`switch`]).
//!
//! An app implements [`CommandHost`] for its state: where the open list is kept (a phone's sheet), whether the window is a phone's, who
//! may do what, and how a command runs. The callbacks here do the rest.
//!
//! - The "..." is a tab stop: Enter opens the menu, the arrows walk through it. The context menu opens with the right button, the menu
//!   key and a screen reader's action. On a phone the "..." and a long press open the sheet.
//! - A command that is held stays in the menu, grey, with its reason behind its words; a phone's sheet has the reason below them.
//! - A menu with one entry is a button, also at the end of a row. Only what takes something away stays behind the "..." even alone.
//! - The box of the list has the class `offers-ID` for each command: a scene asks for it, and chooses a command with [`choose`], which
//!   runs what the menu runs.
//!
//! ```ignore
//! let list = Commands::of(&id, &server.name).main(..).with(..).danger(..);
//! let row = flex_row("..", vec![name, commands::bar::<State>(app, &list, Place::Row)]);
//! commands::on::<State>(row, app, &list)
//! ```

use azul::{
    callbacks::{ActionSheetOnEventCallbackType, ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType, SegmentedOnChangeCallbackType, SwitchOnToggleCallbackType},
    dom::{DomId, DomNodeId, IdOrClass},
    menu::{Menu, MenuItem, MenuItemIcon, MenuItemState, MenuPopupPosition, StringMenuItem},
    option::{OptionMenuItemIcon, OptionRefAny},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem, Button, ButtonType, DropDown, FormFactor, Segmented, SegmentedState, Switch, SwitchState, Tooltip},
};

pub use crate::commands_rules::{picker_for, Command, Commands, Group, Held, Mark, Picker, Row, Weight};
use crate::l10n::{label, t_args, t_label, Arg};

/// The icon of the button that opens the menu.
pub const MORE_ICON: &str = "more_horiz";
/// The start of the class that says which commands a place has.
pub const OFFERS: &str = "offers-";
/// A finger's target.
const TOUCH_CSS: &str = "min-width: 44px; min-height: 44px;";

/// The list a phone's sheet is open for.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened<A> {
    list: Commands<A>,
    by: OpenedBy,
}

/// What opened the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenedBy {
    /// The "..." beside the buttons: the other commands.
    Dots,
    /// A long press on the thing, or the "..." of a row that has no button: all of them.
    Thing,
}

impl OpenedBy {
    fn rows<A>(self, list: &Commands<A>) -> Vec<Row<'_, A>> {
        match self {
            Self::Dots => list.behind_the_dots(),
            Self::Thing => list.whole_menu(),
        }
    }
}

/// The state of an app whose things have commands.
pub trait CommandHost: Sized + 'static {
    /// What a command does.
    type Act: Clone + 'static;
    /// Whether the window is a phone's.
    fn phone(&self) -> bool;
    /// Where the list of the open sheet is kept.
    fn opened(&self) -> Option<&Opened<Self::Act>>;
    /// The list of the open sheet, or none.
    fn set_opened(&mut self, opened: Option<Opened<Self::Act>>);
    /// Why the person who acts may not do `act`, whatever the page says.
    fn refused(&self, _act: &Self::Act) -> Held {
        Held::No
    }
    /// Does `act`.
    fn run(app: &mut RefAny, info: &mut CallbackInfo, act: Self::Act) -> Update;
}

/// Where a list is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the head of a page or of a sheet: the main button is the loud one.
    Page,
    /// In the head of a card, or at the end of a row that has one thing to do: a quiet button.
    Card,
    /// At the end of a row that a click opens: only the "...", with every command. A row with one command has its button.
    Row,
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// Is the window of `app` a phone's? A window without a state (a test of a page) is none.
fn is_phone<H: CommandHost>(app: &RefAny) -> bool {
    app.clone().downcast_ref::<H>().is_some_and(|host| host.phone())
}

/// Why `command` cannot be chosen: what the person may not do comes first.
fn held<H: CommandHost>(app: &RefAny, command: &Command<H::Act>) -> Held {
    let refused = app.clone().downcast_ref::<H>().map_or(Held::No, |host| host.refused(&command.act));
    match refused {
        Held::No => command.held.clone(),
        Held::Because(why) => Held::Because(why),
    }
}

// ---- running one ----

/// The data of a button or a menu entry.
struct RunRef<A> {
    app: RefAny,
    act: A,
}

fn run_ref<H: CommandHost>(app: &RefAny, act: H::Act) -> RefAny {
    RefAny::new(RunRef { app: app.clone(), act })
}

extern "C" fn on_run<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // the row under the button does not hear the press
    info.stop_propagation();
    let Some((mut app, act)) = data.downcast_ref::<RunRef<H::Act>>().map(|run| (run.app.clone(), run.act.clone())) else {
        return Update::DoNothing;
    };
    H::run(&mut app, &mut info, act)
}

// ---- the menus ----

/// `rows` as a menu.
fn menu_of<H: CommandHost>(app: &RefAny, rows: &[Row<'_, H::Act>]) -> Menu {
    let items: Vec<MenuItem> = rows
        .iter()
        .map(|row| match row {
            Row::Line => MenuItem::Separator,
            Row::Command(_, command) => MenuItem::String(entry::<H>(app, command)),
            Row::Group(group) => MenuItem::String(StringMenuItem::create(label(&group.label)).with_children(group.commands.iter().map(|command| MenuItem::String(entry::<H>(app, command))).collect::<Vec<MenuItem>>())),
        })
        .collect();
    Menu::create(items)
}

/// The entry of `command`: a menu shows no tooltip, so a held one has its reason behind its words.
fn entry<H: CommandHost>(app: &RefAny, command: &Command<H::Act>) -> StringMenuItem {
    let mut item = match held::<H>(app, command) {
        Held::No => StringMenuItem::create(label(&command.label)).with_callback(run_ref::<H>(app, command.act.clone()), on_run::<H>),
        Held::Because(why) => {
            let mut item = StringMenuItem::create(s(&format!("{} ({})", t_label(&command.label), t_label(&why).trim_end_matches('.'))));
            item.menu_item_state = MenuItemState::Greyed;
            item
        }
    };
    match command.mark {
        Mark::Chosen => item.icon = OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(true)),
        Mark::Open => item.icon = OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(false)),
        Mark::None => {}
    }
    item
}

/// The data of the "..." and of a row that takes a long press; also what [`choose`] reads.
struct ListRef<A> {
    app: RefAny,
    list: Commands<A>,
    by: OpenedBy,
}

fn list_ref<H: CommandHost>(app: &RefAny, list: &Commands<H::Act>, by: OpenedBy) -> RefAny {
    RefAny::new(ListRef { app: app.clone(), list: list.clone(), by })
}

fn list_of<H: CommandHost>(data: &mut RefAny) -> Option<(RefAny, Commands<H::Act>, OpenedBy)> {
    data.downcast_ref::<ListRef<H::Act>>().map(|held| (held.app.clone(), held.list.clone(), held.by))
}

/// The "..." was pressed: the menu under it, or a phone's sheet.
extern "C" fn on_more<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    let Some((app, list, by)) = list_of::<H>(&mut data) else {
        return Update::DoNothing;
    };
    if is_phone::<H>(&app) {
        return open_sheet::<H>(app, list, by);
    }
    let menu = menu_of::<H>(&app, &by.rows(&list)).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
    Update::DoNothing
}

/// A long press on a thing of a phone: the sheet with all its commands.
extern "C" fn on_long_press<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    match list_of::<H>(&mut data) {
        Some((app, list, by)) => open_sheet::<H>(app, list, by),
        None => Update::DoNothing,
    }
}

fn open_sheet<H: CommandHost>(mut app: RefAny, list: Commands<H::Act>, by: OpenedBy) -> Update {
    match app.downcast_mut::<H>() {
        Some(mut host) => {
            host.set_opened(Some(Opened { list, by }));
            // the thing may stand in a dialog, which is a window of its own
            Update::RefreshDomAllWindows
        }
        None => Update::DoNothing,
    }
}

// ---- the end of a row ----

/// The box of a list: what it offers can be asked for and chosen by name.
fn named_box(id: &str, offers: impl Iterator<Item = String>, data: RefAny, children: Vec<Dom>) -> Dom {
    let mut dom = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; gap: 6px; flex-shrink: 0;")
        .with_children(DomVec::from_vec(children))
        .with_id(s(id));
    for command in offers {
        dom = dom.with_class(s(&format!("{OFFERS}{command}")));
    }
    dom.with_dataset(OptionRefAny::Some(data))
}

/// The main command as a button (and the one that would be alone in the menu), the signs as icons, and the "..." with the rest
/// ([`Place`]). An empty box when there is nothing to do.
#[must_use]
pub fn bar<H: CommandHost>(app: &RefAny, list: &Commands<H::Act>, place: Place) -> Dom {
    let mut parts = Vec::new();
    let by = match place {
        Place::Row if !list.is_one_button() => OpenedBy::Thing,
        Place::Row | Place::Page | Place::Card => {
            let main = list.main_command().filter(|_| place == Place::Page).map(|command| command.id.as_str());
            let kind = |command: &Command<H::Act>| if main == Some(command.id.as_str()) { ButtonType::Primary } else { ButtonType::Default };
            parts.extend(list.buttons().into_iter().map(|command| command_button::<H>(app, command, kind(command))));
            parts.extend(list.signs().iter().map(|command| icon_only::<H>(app, command)));
            OpenedBy::Dots
        }
    };
    if !by.rows(list).is_empty() {
        parts.push(more_button::<H>(app, list, by));
    }
    named_box(&list.box_id(), list.all().map(|(_, command)| command.id.clone()), list_ref::<H>(app, list, by), parts)
}

fn command_button<H: CommandHost>(app: &RefAny, command: &Command<H::Act>, kind: ButtonType) -> Dom {
    let mut button = Button::create(label(&command.label)).with_button_type(kind);
    if let Held::Because(why) = held::<H>(app, command) {
        button = button.with_disabled(label(&why));
    }
    let button = button.with_on_click(run_ref::<H>(app, command.act.clone()), on_run::<H> as ButtonOnClickCallbackType).dom().with_id(s(&command.id));
    for_a_finger::<H>(app, button)
}

fn more_button<H: CommandHost>(app: &RefAny, list: &Commands<H::Act>, by: OpenedBy) -> Dom {
    let words = if list.about().is_empty() { label("kit-commands-more") } else { AzString::from(t_args("kit-commands-more-of", &[("name", Arg::from(list.about()))])) };
    let mut button = Button::create(s("")).with_icon(s(MORE_ICON));
    button.alt = words.clone();
    let button = button.with_on_click(list_ref::<H>(app, list, by), on_more::<H> as ButtonOnClickCallbackType).dom().with_id(s(&list.more_id()));
    Tooltip::create(for_a_finger::<H>(app, button), words).dom()
}

/// The name of what is chosen out of many (a dashboard, a project) as a button; it opens the whole list, in which the chosen one has a
/// check mark. What can be done with the chosen one stands below the others.
#[must_use]
pub fn picker<H: CommandHost>(app: &RefAny, chosen: &str, list: &Commands<H::Act>) -> Dom {
    let mut button = Button::create(label(chosen)).with_trailing_icon(s("arrow_drop_down"));
    button.alt = s(&format!("{}: {}", t_label(list.about()), t_label(chosen)));
    let button = button.with_on_click(list_ref::<H>(app, list, OpenedBy::Thing), on_more::<H> as ButtonOnClickCallbackType).dom().with_id(s(&list.more_id()));
    named_box(&list.box_id(), list.all().map(|(_, command)| command.id.clone()), list_ref::<H>(app, list, OpenedBy::Thing), vec![for_a_finger::<H>(app, button)])
}

/// `dom` at least as large as a finger, on a phone.
fn for_a_finger<H: CommandHost>(app: &RefAny, dom: Dom) -> Dom {
    if is_phone::<H>(app) {
        dom.with_css(TOUCH_CSS)
    } else {
        dom
    }
}

/// A button that is only its icon, for what everybody knows by its sign (copy, look again). `name` is its tooltip and what a screen
/// reader says.
#[must_use]
pub fn icon_only<H: CommandHost>(app: &RefAny, command: &Command<H::Act>) -> Dom {
    let words = label(&command.label);
    let mut button = Button::create(s("")).with_icon(s(command.icon));
    button.alt = words.clone();
    let reason = held::<H>(app, command);
    if let Held::Because(why) = &reason {
        button = button.with_disabled(label(why));
    }
    let button = button.with_on_click(run_ref::<H>(app, command.act.clone()), on_run::<H> as ButtonOnClickCallbackType).dom().with_id(s(&command.id));
    let button = for_a_finger::<H>(app, button);
    match reason {
        // the button says its reason itself
        Held::Because(_) => button,
        Held::No => Tooltip::create(button, words).dom(),
    }
}

/// `dom` (a row, a card) with the whole list as its context menu; on a phone a long press opens the sheet.
#[must_use]
pub fn on<H: CommandHost>(dom: Dom, app: &RefAny, list: &Commands<H::Act>) -> Dom {
    if list.is_empty() {
        return dom;
    }
    if is_phone::<H>(app) {
        dom.with_callback(EventFilter::Hover(HoverEventFilter::LongPress), list_ref::<H>(app, list, OpenedBy::Thing), on_long_press::<H>)
    } else {
        dom.with_context_menu(menu_of::<H>(app, &list.whole_menu()))
    }
}

// ---- a phone's sheet ----

/// The sheet from below with the commands of the thing somebody asked for. It fills its nearest positioned ancestor: the last child
/// of the window's column.
#[must_use]
pub fn sheet<H: CommandHost>(host: &H, app: &RefAny) -> Option<Dom> {
    let opened = host.opened()?;
    let rows = opened.by.rows(&opened.list);
    let entries = flat(&rows);
    let mut sheet = ActionSheet::create()
        .with_form(FormFactor::Phone)
        .with_open(true)
        .with_title(label(opened.list.about()), s(""))
        .with_on_event(app.clone(), on_sheet::<H> as ActionSheetOnEventCallbackType);
    for (tag, (weight, group, command)) in entries.iter().enumerate() {
        // a sheet has no menu in a menu: the choice says its name before each of the few
        let words = group.map_or_else(|| t_label(&command.label), |group| format!("{}: {}", t_label(&group.label), t_label(&command.label)));
        let icon = match command.mark {
            Mark::Chosen => "check",
            Mark::Open if group.is_some() => "",
            Mark::Open | Mark::None => command.icon,
        };
        let mut item = ActionSheetItem::create(s(&words), s(icon), tag).with_danger(*weight == Weight::Danger);
        if let Held::Because(why) = held::<H>(app, command) {
            item = item.with_disabled_reason(label(&why));
        }
        sheet = sheet.with_item(item);
    }
    Some(sheet.dom())
}

/// The commands of `rows` one after the other, each with the choice that it belongs to.
fn flat<'a, A>(rows: &'a [Row<'a, A>]) -> Vec<(Weight, Option<&'a Group<A>>, &'a Command<A>)> {
    rows.iter()
        .flat_map(|row| match row {
            Row::Command(weight, command) => vec![(*weight, None, *command)],
            Row::Group(group) => group.commands.iter().map(|command| (Weight::Usual, Some(*group), command)).collect(),
            Row::Line => Vec::new(),
        })
        .collect()
}

/// A row of the sheet was chosen, or the sheet was put away: it closes, and the command runs.
extern "C" fn on_sheet<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    let chosen = {
        let Some(mut host) = data.downcast_mut::<H>() else {
            return Update::DoNothing;
        };
        let opened = host.opened().cloned();
        host.set_opened(None);
        match event.kind {
            ActionSheetEventKind::Dismissed => None,
            ActionSheetEventKind::ItemChosen => opened.and_then(|opened| flat(&opened.by.rows(&opened.list)).get(event.tag).map(|(_, _, command)| command.act.clone())),
        }
    };
    match chosen {
        Some(act) => match H::run(&mut data, &mut info, act) {
            // the sheet goes in any case
            Update::DoNothing | Update::RefreshDom | Update::RefreshDomAllWindows => Update::RefreshDomAllWindows,
        },
        None => Update::RefreshDomAllWindows,
    }
}

// ---- one out of a few ----

/// One line of a choice.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice<A> {
    /// Its name for scenes.
    pub id: String,
    /// A key of the resources, or words as they are.
    pub label: String,
    /// What choosing it does.
    pub act: A,
}

impl<A> Choice<A> {
    /// One line of a choice.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, act: A) -> Self {
        Self { id: id.into(), label: label.into(), act }
    }
}

struct ChoiceRef<A> {
    app: RefAny,
    acts: Vec<A>,
}

fn choose_nth<H: CommandHost>(data: &mut RefAny, info: &mut CallbackInfo, index: usize) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<ChoiceRef<H::Act>>().map(|held| (held.app.clone(), held.acts.get(index).cloned())) else {
        return Update::DoNothing;
    };
    match act {
        Some(act) => H::run(&mut app, info, act),
        None => Update::DoNothing,
    }
}

extern "C" fn on_segment<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    choose_nth::<H>(&mut data, &mut info, state.selected_index)
}

extern "C" fn on_drop_down<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    choose_nth::<H>(&mut data, &mut info, index)
}

/// One out of a few: joined segments while they are few and short, else a list that opens. `name` (a key or words) is what the choice
/// is about; nothing chosen yet shows it as the first line of the list.
#[must_use]
pub fn choice<H: CommandHost>(app: &RefAny, id: &str, name: &str, options: &[Choice<H::Act>], chosen: Option<usize>) -> Dom {
    let words: Vec<String> = options.iter().map(|option| t_label(&option.label)).collect();
    let acts: Vec<H::Act> = options.iter().map(|option| option.act.clone()).collect();
    let strings = |words: &[String]| StringVec::from_vec(words.iter().map(|word| s(word)).collect());
    let control = match (picker_for(&words, chosen, is_phone::<H>(app)), chosen) {
        (Picker::Segments, Some(at)) => Segmented::create(strings(&words))
            .with_selected_index(at)
            .with_on_change(RefAny::new(ChoiceRef { app: app.clone(), acts }), on_segment::<H> as SegmentedOnChangeCallbackType)
            .dom(),
        (Picker::Segments | Picker::List, chosen) => {
            let at = chosen.filter(|at| *at < options.len());
            // the first line says what is asked while nothing is chosen
            let lines: Vec<String> = if at.is_some() { words } else { std::iter::once(t_label(name)).chain(words).collect() };
            let list = DropDown::create(strings(&lines)).with_selected(at.unwrap_or(0)).with_accessibility_name(label(name));
            if at.is_some() {
                list.with_on_choice_change(RefAny::new(ChoiceRef { app: app.clone(), acts }), on_drop_down::<H> as DropDownOnChoiceChangeCallbackType).dom()
            } else {
                list.with_on_choice_change(RefAny::new(ChoiceRef { app: app.clone(), acts }), on_open_choice::<H> as DropDownOnChoiceChangeCallbackType).dom()
            }
        }
    };
    let list = options.iter().fold(Commands::of(id, t_label(name)), |list, option| list.with(Command::new(&option.id, &option.label, "check", option.act.clone())));
    let control = for_a_finger::<H>(app, control);
    named_box(id, options.iter().map(|option| option.id.clone()), list_ref::<H>(app, &list, OpenedBy::Thing), vec![control])
}

/// The list of a choice in which nothing is chosen yet: its first line is the question.
extern "C" fn on_open_choice<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    match index.checked_sub(1) {
        Some(at) => choose_nth::<H>(&mut data, &mut info, at),
        None => Update::DoNothing,
    }
}

// ---- on or off ----

extern "C" fn on_switch<H: CommandHost>(mut data: RefAny, mut info: CallbackInfo, _state: SwitchState) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<RunRef<H::Act>>().map(|run| (run.app.clone(), run.act.clone())) else {
        return Update::DoNothing;
    };
    H::run(&mut app, &mut info, act)
}

/// Something that is on or off, with its words before the switch. `act` turns it over.
#[must_use]
pub fn switch<H: CommandHost>(app: &RefAny, id: &str, words: &str, is_on: bool, act: H::Act) -> Dom {
    let control = bare_switch::<H>(app, id, words, is_on, act);
    crate::pieces::flex_row("gap: 8px; flex-shrink: 0;", vec![crate::pieces::block("font-size: 13px;", crate::pieces::text(label(words))), control])
}

/// A switch in a row that says already what it is for (a line of a table): `name` is what a screen reader says.
#[must_use]
pub fn bare_switch<H: CommandHost>(app: &RefAny, id: &str, name: &str, is_on: bool, act: H::Act) -> Dom {
    let control = Switch::create(is_on)
        .with_accessibility_name(label(name))
        .with_on_toggle(run_ref::<H>(app, act), on_switch::<H> as SwitchOnToggleCallbackType)
        .dom()
        .with_id(s(id));
    let height = if is_phone::<H>(app) { "min-height: 44px;" } else { "" };
    crate::pieces::flex_row(&format!("flex-shrink: 0; {height}"), vec![control])
}

// ---- by name ----

/// What became of [`choose`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Chosen {
    /// The command ran.
    Ran,
    /// It is in the list and cannot be chosen now, for this reason.
    Held(String),
    /// The list is there, and has no such command.
    NoSuchCommand,
    /// No list with this id is in the window.
    NoSuchList,
}

/// Runs the command `command` of the list with the id `list` that the window shows now, as its menu does: for a scene, which cannot
/// press an entry of the system's menu. `list` is the id of the box: of a [`bar`] `ID-commands`, of a [`choice`] its own.
pub fn choose<H: CommandHost>(info: &mut CallbackInfo, list: &str, command: &str) -> Chosen {
    let root = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(root, s(list));
    let OptionRefAny::Some(mut data) = info.get_dataset(DomNodeId { dom: root, node }) else {
        return Chosen::NoSuchList;
    };
    let Some((mut app, list, _)) = list_of::<H>(&mut data) else {
        return Chosen::NoSuchList;
    };
    let Some(found) = list.find(command) else {
        return Chosen::NoSuchCommand;
    };
    if let Held::Because(why) = held::<H>(&app, found) {
        return Chosen::Held(why);
    }
    let _update = H::run(&mut app, info, found.act.clone()); // drop: the scene builds the window again in any case
    Chosen::Ran
}

/// The names of all commands and choices that the lists in `dom` hold, whether they are a button or in a menu. A test compares them with
/// what the page had before.
#[must_use]
pub fn offered(dom: &Dom) -> Vec<String> {
    let mut out: Vec<String> = dom
        .root
        .get_ids_and_classes()
        .as_slice()
        .iter()
        .filter_map(|name| match name {
            IdOrClass::Class(class) => class.as_str().strip_prefix(OFFERS).map(str::to_string),
            IdOrClass::Id(_) => None,
        })
        .collect();
    dom.children.as_slice().iter().for_each(|child| out.extend(offered(child)));
    out
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod commands_test;
