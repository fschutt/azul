//! The tab ribbon (azul's `Ribbon`), the title bar of the window: File, Home, Insert and View.
//!
//! File, the first tab, is the LOCATION (`ui_location.rs`: the notebook over the page's title, the
//! page's info, tags and links behind a (?)); File's old items are behind its `...`; a click on it shows
//! File's page (the settings) as the body of the frame, with the bar's line under the location. Home starts
//! with the band (`ui_location::band`: the title, four buttons and the bar). On a desktop
//! its groups follow the band and hold what the writer does to the page - the page's own commands (new, pin, move, history, trash), undo,
//! the formats, the styles, the lists; Insert the things that go into the text; View the sort of
//! the pages in the sidebar, the text size and the sidebar itself. There is no Draw tab (the card's
//! assumption): AzNotes has no ink, and a tab that holds nothing would be a dead control.
//!
//! The words of a button are its label on a desktop and its icon on a phone (text OR an icon, never
//! both: `RibbonButtonFace`); the label is the icon's name and tooltip. The formats and styles at
//! the caret show pressed (the editor state's `is_current_*`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, RibbonOnTabClickCallbackType},
    prelude::*,
    widgets::{
        Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, RichBlockKind, RichCheck, RichFormat,
        RichTextCommand, SidebarState, TabStyle,
    },
};
use azul_appkit::{
    l10n::label,
    shell::{dress_ribbon, Strip},
};

use crate::{
    actions::{self, action_ref, on_action, Action},
    ids,
    look::TextSize,
    model::SortKey,
    ui, ui_location, with_state, AppState,
};

/// The place of the File tab in the strip.
pub(crate) const FILE_TAB: usize = 0;
/// The place of the Home tab in the strip: where the band holds the bar.
pub(crate) const HOME_TAB: usize = 1;
/// The place of the last tab (View).
const LAST_TAB: usize = 3;

/// The ribbon: the tab strip and the active tab's band.
pub(crate) fn ribbon(s: &AppState, app: &RefAny, strip: &Strip) -> Dom {
    let button = |icon: &str, text: &str, action: Action| {
        RibbonButton::create(icon, label(text)).with_on_click(action_ref(app, action), on_action as ButtonOnClickCallbackType)
    };
    let big = |icon: &str, text: &str, action: Action| RibbonItem::LargeButton(button(icon, text, action));
    let small = |icon: &str, text: &str, action: Action| RibbonItem::SmallButton(button(icon, text, action));
    let toggle = |icon: &str, text: &str, action: Action, on: bool| {
        RibbonItem::SmallButton(button(icon, text, action).with_toggled(on))
    };
    // A command that needs a page in the main view: greyed, its reason the tooltip.
    let has_page = s.open_note().is_some();
    let page_only = |item: RibbonButton| {
        if has_page {
            item
        } else {
            item.with_disabled(label("aznotes-no-note-open"))
        }
    };
    let page_small = |icon: &str, text: &str, action: Action| RibbonItem::SmallButton(page_only(button(icon, text, action)));
    let page_big = |icon: &str, text: &str, action: Action| RibbonItem::LargeButton(page_only(button(icon, text, action)));
    let in_trash = actions::open_in_trash(s);
    let pinned = s.open_note().is_some_and(|n| n.meta.pinned);

    // what the caret stands in, for the toggles
    let kind = |k: RichBlockKind| has_page && s.editor.is_current_kind(k);
    let fmt = |f: RichFormat| has_page && s.editor.is_current_format(f);
    let format_toggle = |icon: &str, text: &str, f: RichFormat| {
        RibbonItem::SmallButton(page_only(button(icon, text, actions::format(f)).with_toggled(fmt(f))))
    };
    let kind_toggle = |icon: &str, text: &str, action: Action, k: RichBlockKind| {
        RibbonItem::SmallButton(page_only(button(icon, text, action).with_toggled(kind(k))))
    };

    let file = RibbonTab::create(label("aznotes-tab-file"))
        .with_icon("folder")
        .with_location(ui_location::location(s, app, strip.width));

    // ---- Home ----
    let mut page_group = RibbonGroup::create(label("aznotes-group-page"))
        .with_item(big("note_add", "aznotes-new-page", Action::NewPage))
        .with_item(page_big("push_pin", if pinned { "aznotes-unpin" } else { "aznotes-pin" }, Action::Pin))
        .with_item(page_small("drive_file_move", "aznotes-move-page", Action::MovePage))
        .with_item(page_small("history", "aznotes-version-history", Action::History));
    if in_trash {
        page_group = page_group
            .with_item(small("restore_from_trash", "aznotes-restore", Action::Restore))
            .with_item(small("delete_forever", "aznotes-delete-forever", Action::DeleteForever));
    } else {
        page_group = page_group.with_item(page_small("delete", "aznotes-move-to-trash", Action::Trash));
    }
    let mut home = RibbonTab::create(label("aznotes-tab-home"))
        .with_icon("home")
        .with_location(ui_location::band(s, app, strip.phone, strip.width));
    // A phone's Home is the band alone: the page's commands are the long press sheet's and the formats the rail's.
    if !strip.phone {
        home = home
            .with_group(page_group)
            .with_group(
                RibbonGroup::create(label("aznotes-group-undo"))
                    .with_item(page_small("undo", "aznotes-undo", Action::Command(RichTextCommand::Undo)))
                    .with_item(page_small("redo", "aznotes-redo", Action::Command(RichTextCommand::Redo))),
            )
            .with_group(
                RibbonGroup::create(label("aznotes-group-format"))
                    .with_item(format_toggle("format_bold", "aznotes-tool-bold", RichFormat::Bold))
                    .with_item(format_toggle("format_italic", "aznotes-tool-italic", RichFormat::Italic))
                    .with_item(format_toggle("format_underlined", "aznotes-tool-underline", RichFormat::Underline))
                    .with_item(format_toggle("format_strikethrough", "aznotes-strikethrough", RichFormat::Strike))
                    .with_item(format_toggle("code", "aznotes-inline-code", RichFormat::Code)),
            )
            .with_group(
                RibbonGroup::create(label("aznotes-group-styles"))
                    .with_icon("style")
                    .with_item(kind_toggle("looks_one", "aznotes-tool-heading-1", actions::heading(1), RichBlockKind::Heading(1)))
                    .with_item(kind_toggle("looks_two", "aznotes-tool-heading-2", actions::heading(2), RichBlockKind::Heading(2)))
                    .with_item(kind_toggle("looks_3", "aznotes-tool-heading-3", actions::heading(3), RichBlockKind::Heading(3)))
                    .with_item(RibbonItem::SmallButton(page_only(
                        button("format_quote", "aznotes-tool-quote", Action::Command(RichTextCommand::ToggleQuote))
                            .with_toggled(has_page && s.editor.is_current_quoted()),
                    ))),
            )
            .with_group(
                RibbonGroup::create(label("aznotes-group-lists"))
                    .with_icon("format_list_bulleted")
                    .with_item(kind_toggle("format_list_bulleted", "aznotes-tool-bullets", actions::bullets(), RichBlockKind::Bullet(0)))
                    .with_item(kind_toggle("format_list_numbered", "aznotes-tool-numbers", actions::numbers(), RichBlockKind::Numbered(0)))
                    .with_item(kind_toggle(
                        "checklist",
                        "aznotes-tool-checklist",
                        actions::checklist(),
                        RichBlockKind::Check(RichCheck { indent: 0, checked: false }),
                    ))
                    .with_item(page_small("format_indent_decrease", "aznotes-tool-outdent", Action::Command(RichTextCommand::Outdent)))
                    .with_item(page_small("format_indent_increase", "aznotes-tool-indent", Action::Command(RichTextCommand::Indent))),
            );
    }

    // ---- Insert ----
    let insert = RibbonTab::create(label("aznotes-tab-insert"))
        .with_icon("add_circle")
        .with_group(
            RibbonGroup::create(label("aznotes-group-insert"))
                .with_item(page_big("link", "aznotes-link", Action::Link))
                .with_item(page_big("data_object", "aznotes-tool-code-block", actions::code_block()))
                .with_item(page_big("horizontal_rule", "aznotes-tool-rule", Action::Command(RichTextCommand::InsertRule))),
        );

    // ---- View ----
    let sort_toggle = |key: SortKey| {
        let (icon, text) = match key {
            SortKey::Modified => ("edit_calendar", "aznotes-sort-modified"),
            SortKey::Created => ("event", "aznotes-sort-created"),
            SortKey::Title => ("sort_by_alpha", "aznotes-title"),
        };
        toggle(icon, text, Action::Sort(key), s.query.sort == key)
    };
    let size_toggle = |size: TextSize| {
        let icon = match size {
            TextSize::Small => "text_decrease",
            TextSize::Medium => "text_fields",
            TextSize::Large => "text_increase",
        };
        toggle(icon, size.label(), Action::TextSize(size), s.settings.text_size == size)
    };
    let direction_icon = if s.query.descending { "arrow_downward" } else { "arrow_upward" };
    let view = RibbonTab::create(label("aznotes-tab-view"))
        .with_icon("visibility")
        .with_group(
            RibbonGroup::create(label("aznotes-group-pages"))
                .with_item(sort_toggle(SortKey::Modified))
                .with_item(sort_toggle(SortKey::Created))
                .with_item(sort_toggle(SortKey::Title))
                .with_item(RibbonItem::SmallButton(
                    RibbonButton::create(direction_icon, s.query.sort.direction_label(s.query.descending))
                        .with_on_click(action_ref(app, Action::SortDirection), on_action as ButtonOnClickCallbackType),
                )),
        )
        .with_group(
            RibbonGroup::create(label("aznotes-group-text-size"))
                .with_item(size_toggle(TextSize::Small))
                .with_item(size_toggle(TextSize::Medium))
                .with_item(size_toggle(TextSize::Large)),
        )
        .with_group(RibbonGroup::create(label("spell-title")).with_item(big("spellcheck", "spell-title", Action::Spelling)))
        .with_group(RibbonGroup::create(label("aznotes-group-window")).with_item(toggle(
            "view_sidebar",
            "aznotes-sidebar",
            Action::ToggleSidebar,
            s.sidebar == SidebarState::Expanded,
        )));

    let ribbon = Ribbon::create(vec![file, home, insert, view])
        .with_active_tab(active_tab(ui::pages_shown(s), s.ribbon_tab))
        .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType)
        // The tabs are buttons on the leather: a finger's size and ONE ICON each on a phone, text on a desktop.
        .with_tab_style(if strip.phone { TabStyle::TouchPills } else { TabStyle::Pills });
    // The kit's options of every app frame: the tab row is the title bar, a button shows its words OR its icon (never both),
    // the phone's rail keeps clear of the band, the chevron folds the band away, the strip takes the status bar's band.
    dress_ribbon(ribbon, strip).dom_desktop().with_id(ids::RIBBON)
}

/// The tab shown selected: File (the first) while its page is the body; File left chosen with its page gone shows Home.
#[must_use]
pub(crate) fn active_tab(pages: bool, chosen: usize) -> usize {
    if pages {
        FILE_TAB
    } else if chosen == FILE_TAB {
        HOME_TAB
    } else {
        chosen.min(LAST_TAB)
    }
}

/// What choosing tab `index` means: the tab kept in the state, and whether File's page is open after it (File opens it, any other tab
/// shows its band over the note).
#[must_use]
pub(crate) fn tab_choice(index: usize) -> (usize, bool) {
    let tab = index.min(LAST_TAB);
    (tab, tab == FILE_TAB)
}

/// The state after tab `index` was chosen.
pub(crate) fn choose_tab(s: &mut AppState, index: usize) {
    let (tab, pages) = tab_choice(index);
    s.ribbon_tab = tab;
    if pages {
        azul_appkit::ui::open_settings(&s.kit, None);
    } else {
        azul_appkit::ui::close_settings(&s.kit);
    }
}

/// A tab was chosen: File shows its page (the settings), any other tab its band.
extern "C" fn on_ribbon_tab(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        choose_tab(s, index);
        Update::RefreshDom
    })
}

#[cfg(test)]
#[path = "ui_ribbon_test.rs"]
mod ui_ribbon_test;
