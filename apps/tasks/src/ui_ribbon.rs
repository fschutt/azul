//! The tab ribbon (azul's `Ribbon`), the title bar of the window: File, Home and View.
//!
//! File, the first tab, is the LOCATION (`ui_location.rs`: the crumb over the name of the shown list;
//! File's old items behind its `...`); a click on it shows File's pages (`backstage.rs`) as the body of
//! the frame, with the bar's line under the location. Home holds what is done to tasks: New (task, list, the list's
//! settings), Manage (complete, flag, delete, clear the old completed ones), Due, Repeat (the
//! recurring rules) and Arrange (move up and down, move to a list); export and import are
//! File's. View holds the VIEWS - the layout of the main view (List, Board, Month) -
//! the SORTING, what to show (completed tasks, the Preview, the To-Do bar, the sidebar) and the
//! appearance. Nothing the old ribbon had is gone: its Home and View buttons are here, its FILE
//! (settings, shortcuts, about) is File's pages, and behind the location's `...`.
//!
//! A button is its icon over its word on a desktop and its word alone on a phone (`dress_ribbon_in_words`). A button that needs a task, a list
//! or another view says why it waits (its tooltip).

use azul::{
    callbacks::RibbonOnTabClickCallbackType,
    prelude::*,
    widgets::{DropDown, Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, SidebarState, TabStyle},
};
use azul_appkit::{
    args::Theme,
    l10n::label,
    ribbon as kit,
    shell::{dress_ribbon_in_words, Strip},
};
use chrono::NaiveDateTime;

use crate::{
    chrome::{self, Command},
    ids,
    model::SortMode,
    nav::{self, Layout},
    state::{Page, Tasks},
    ui_location,
    views::{Smart, View},
    with_tasks,
};

/// The place of the File tab in the strip.
pub const FILE_TAB: usize = 0;
/// The place of the Home tab in the strip: where the band holds the bar.
pub const HOME_TAB: usize = 1;

/// The ribbon: the tab strip and the active tab's band. `theme` and `dark` are the window's.
#[allow(clippy::too_many_lines)] // one build: the three tabs, group after group
pub fn ribbon(s: &Tasks, app: &RefAny, strip: &Strip, now: NaiveDateTime, theme: &str, dark: bool) -> Dom {
    // ---- what the buttons stand on
    let picked = s.selected();
    let has_task = !picked.is_empty();
    let all_done = has_task && picked.iter().all(|&i| s.tasks[i].is_done());
    let all_flagged = has_task && picked.iter().all(|&i| s.tasks[i].flagged);
    let no_task = (!has_task).then_some("aztasks-select-first");
    let in_list = matches!(s.view, View::List(_));
    let in_scheduled = matches!(s.view, View::Smart(Smart::Scheduled));
    let in_completed = matches!(s.view, View::Smart(Smart::Completed));

    // a button of a command: its icon, its words, pressed when `on`, waiting (with the reason) when `why`
    let button = |command: Command, on: bool, why: Option<&str>| {
        let mut button = kit::button(app, command.icon(), &command.label(), command).with_toggled(on);
        if let Some(why) = why {
            button = button.with_disabled(label(why));
        }
        button
    };
    let large = |command: Command, why: Option<&str>| RibbonItem::LargeButton(button(command, false, why));
    // three small ones over each other on a desktop, one finger's size beside the other on a phone
    let sized = |built: RibbonButton| if strip.phone { RibbonItem::LargeButton(built) } else { RibbonItem::SmallButton(built) };
    let small = |command: Command, on: bool, why: Option<&str>| sized(button(command, on, why));
    let stack = |group: RibbonGroup, items: Vec<RibbonItem>| {
        if strip.phone { items.into_iter().fold(group, RibbonGroup::with_item) } else { group.with_item(kit::column(items)) }
    };

    let file = RibbonTab::create(label("aztasks-tab-file"))
        .with_icon("folder")
        .with_location(ui_location::location(s, app, now, strip.width));

    // ---- Home ----
    // a drop-down that acts on the selected tasks: with none, a button that waits for one
    let choice = |icon: &str, name: &str, drop: DropDown| match no_task {
        Some(why) => RibbonItem::SmallButton(RibbonButton::create(icon, label(name)).with_disabled(label(why))),
        None => RibbonItem::Drop(drop),
    };
    let mut home = RibbonTab::create(label("aztasks-tab-home"))
        .with_icon("home")
        .with_location(ui_location::band(s, app, strip.phone, strip.width));
    // A phone's Home is the band alone: the rest of the commands are in the bar and in the sheets.
    if !strip.phone {
        let mut new = vec![small(Command::NewList, false, None)];
        // (only an open list has settings)
        if in_list {
            new.push(small(Command::ListSettings, false, None));
        }
        let mut manage = vec![small(Command::Flag, all_flagged, no_task), small(Command::Delete, false, no_task)];
        // (only the list of the completed tasks has something to clear)
        if in_completed {
            manage.push(small(Command::ClearCompleted, false, None));
        }
        home = home
            .with_group(
                RibbonGroup::create(label("aztasks-group-new"))
                    .with_item(large(Command::NewTask, None))
                    .with_item(kit::column(new)),
            )
            .with_group(
                RibbonGroup::create(label("aztasks-group-manage"))
                    .with_icon("tune")
                    .with_item(RibbonItem::LargeButton(button(Command::Complete, all_done, no_task)))
                    .with_item(kit::column(manage)),
            )
            .with_group(
                RibbonGroup::create(label("aztasks-group-due"))
                    .with_icon("event")
                    .with_item(kit::column(vec![
                        small(Command::DueToday, false, no_task),
                        small(Command::DueTomorrow, false, no_task),
                    ])),
            )
            .with_group(
                RibbonGroup::create(label("aztasks-group-repeat"))
                    .with_icon("repeat")
                    .with_item(choice("repeat", "aztasks-group-repeat", chrome::repeat_dropdown(s, app))),
            )
            .with_group(
                RibbonGroup::create(label("aztasks-group-arrange"))
                    .with_icon("sort")
                    .with_item(kit::column(vec![
                        small(Command::MoveUp, false, no_task),
                        small(Command::MoveDown, false, no_task),
                    ]))
                    .with_item(choice("drive_file_move", "aztasks-move-to", chrome::move_to_dropdown(s, app))),
            );
    }

    // ---- View ----
    let layout_now = nav::layout_now(in_list, in_scheduled, s.board, s.planned_month);
    let layout_button = |layout: Layout| {
        small(Command::Layout(layout), layout_now == layout, nav::layout_why_not(layout, in_list, in_scheduled))
    };
    let sort = s.settings.sort;
    let sorted = |mode: SortMode| {
        // the short words of the sort modes are the kit's (a key of the resources)
        sized(kit::button(app, Command::Sort(mode).icon(), mode.message_id(), Command::Sort(mode)).with_toggled(sort == mode))
    };
    let flora = Theme::parse(theme).is_some_and(Theme::is_flora);
    let themed = |command: Command, key: &str, on: bool| {
        RibbonItem::SmallButton(kit::button(app, command.icon(), key, command).with_toggled(on))
    };
    let mut show = vec![
        small(Command::ToggleCompleted, s.settings.show_completed, None),
        small(Command::TogglePreview, s.show_preview, None),
    ];
    // the To-Do bar has no room beside a phone's list: there it is the (?) of the location
    if !strip.phone {
        show.push(small(Command::ToggleTodoBar, s.show_todo_bar, None));
    }
    // a phone's drawer opens from its rail, and the look is in the settings
    if !strip.phone {
        show.push(small(Command::ToggleNavigation, s.sidebar == SidebarState::Expanded, None));
    }
    // three over each other are as tall as the band of the other tabs
    let rest = show.split_off(show.len().min(3));
    let mut show = stack(RibbonGroup::create(label("aztasks-group-show")), show);
    if !rest.is_empty() {
        show = stack(show, rest);
    }
    let mut view = RibbonTab::create(label("aztasks-tab-view"))
        .with_icon("visibility")
        .with_group(stack(
            RibbonGroup::create(label("aztasks-group-layout")),
            vec![layout_button(Layout::List), layout_button(Layout::Board), layout_button(Layout::Month)],
        ))
        .with_group(stack(
            stack(
                RibbonGroup::create(label("aztasks-group-sort-by")),
                vec![sorted(SortMode::Manual), sorted(SortMode::Due), sorted(SortMode::Priority)],
            ),
            vec![sorted(SortMode::Title), sorted(SortMode::Created)],
        ))
        .with_group(show);
    if !strip.phone {
        view = view.with_group(
            RibbonGroup::create(label("aztasks-group-appearance"))
                .with_item(kit::column(vec![
                    // Flora or a spin of it ("flora:green") checks Flora.
                    themed(Command::ThemeFlat, "kit-theme-flat", !flora),
                    themed(Command::ThemeFlora, "kit-theme-flora", flora),
                ]))
                .with_item(kit::column(vec![
                    themed(Command::ModeLight, "kit-mode-light", !dark),
                    themed(Command::ModeDark, "kit-mode-dark", dark),
                    themed(Command::ModeSystem, "kit-mode-system", false),
                ])),
        );
    }

    let ribbon = Ribbon::create(vec![file, home, view])
        .with_active_tab(active_tab(s.page.is_some(), s.ribbon_tab))
        .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType)
        // The tabs are buttons on the leather: a finger's size and ONE ICON each on a phone, text on a desktop.
        .with_tab_style(if strip.phone { TabStyle::TouchPills } else { TabStyle::Pills });
    // The kit's options of every app frame: the tab row is the title bar, a button shows its words OR its icon (never both),
    // the phone's rail keeps clear of the band, the chevron folds the band away, the strip takes the status bar's band.
    // On a phone the buttons are words: one icon stands for several of them here.
    dress_ribbon_in_words(ribbon, strip).dom_desktop().with_id(ids::RIBBON)
}

/// The tab shown selected: File (the first) while its pages are the body; File left chosen with the pages gone shows Home.
#[must_use]
pub fn active_tab(pages: bool, chosen: usize) -> usize {
    if pages {
        FILE_TAB
    } else if chosen == FILE_TAB {
        HOME_TAB
    } else {
        chosen.min(2)
    }
}

/// A tab was chosen: File opens its pages (the Settings, unless a page is open), any other tab shows its band over the tasks.
extern "C" fn on_ribbon_tab(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_tasks(&mut data, &mut info, |_info, _app, s| choose_tab(s, index))
}

/// The state after tab `index` was chosen.
pub fn choose_tab(s: &mut Tasks, index: usize) {
    s.ribbon_tab = index.min(2);
    if s.ribbon_tab == FILE_TAB {
        s.page.get_or_insert(Page::Settings);
    } else {
        s.page = None;
    }
}

#[cfg(test)]
#[path = "ui_ribbon_test.rs"]
mod ui_ribbon_test;
