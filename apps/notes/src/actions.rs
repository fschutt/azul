//! What AzNotes does: every command of the ribbon, of File's `...` (a menu on a desktop, the phone's
//! sheet), of the rail's quick-access buttons, of the page's action sheet, of the command palette and
//! of the keys is an [`Action`], run by [`run`] on the state. The ribbon's buttons and the menu's
//! items carry their action ([`action_ref`]) and report it to [`on_action`].

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    menu::{Menu, MenuItem, MenuItemState, MenuPopupPosition, StringMenuItem},
    widgets::{RichBlockKind, RichCheck, RichFormat, RichTextCommand, SidebarState},
};
use azul_appkit::{l10n::label, ui as kit};

use crate::{
    editor, jobs,
    look::TextSize,
    model::{self, Scope, SortKey},
    ui, ui_frame, ui_history, with_state, AppState, Overlay,
};

/// A command of the window.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    /// A new page in the shown section.
    NewPage,
    /// The sheet that names a new notebook.
    NewNotebook,
    /// The sheet that names a new notebook inside the one at this path.
    NewNotebookIn(String),
    /// The sheet that names the new path of the notebook at this path.
    RenameNotebook(String),
    /// The notebook at this path and its pages go to the Trash (a notebook with pages asks first).
    TrashNotebook(String),
    /// The file picker: a Markdown or text file becomes a page.
    OpenFile,
    /// The import window: the export of another service.
    ImportOther,
    /// Pin or unpin the open page.
    Pin,
    /// The open page's versions.
    History,
    ExportPdf,
    ExportMarkdown,
    /// The open page as plain text: the title, then the words without any marks.
    ExportText,
    /// The open page goes to the Trash; a page in the Trash asks to be deleted for good.
    Trash,
    /// A page in the Trash goes back to its notebook.
    Restore,
    DeleteForever,
    /// A formatting command of the editor.
    Command(RichTextCommand),
    /// The sheet that names the address of a link.
    Link,
    /// The page list's order.
    Sort(SortKey),
    /// The page list's direction.
    SortDirection,
    /// The editor's text size.
    TextSize(TextSize),
    /// The bar takes the keyboard (Ctrl+F).
    Palette,
    /// The bar takes the keyboard with "/move " in it: the page goes to the notebook typed next.
    MovePage,
    Settings,
    Shortcuts,
    About,
    /// The window closes once what is edited is saved.
    CloseWindow,
    /// The sidebar open (expanded) or shut to its rail.
    ToggleSidebar,
    /// The small menu of the spelling: the check, the languages, their dictionaries.
    Spelling,
    /// The pages that carry this tag (the (?) of the location lists the tags of the open page).
    ShowTag(String),
    /// A link of the open page, opened with the system's handler.
    OpenLink(String),
    /// The page with this id opens (the palette's "open a page").
    Open(String),
    /// The open page goes to this notebook (the palette's "move to").
    MoveTo(String),
    /// The sidebar shows this section.
    ShowScope(Scope),
    /// The app theme (`flat` / `flora`).
    SetTheme(&'static str),
    /// The mode (`light` / `dark` / `system`).
    SetMode(&'static str),
}

/// What a ribbon button, a menu item or a sheet row carries: the action and the app.
pub(crate) struct ActionRef {
    pub app: RefAny,
    pub action: Action,
}

/// The data a button or menu item carries for `action`.
#[must_use]
pub(crate) fn action_ref(app: &RefAny, action: Action) -> RefAny {
    RefAny::new(ActionRef {
        app: app.clone(),
        action,
    })
}

/// A ribbon button, a menu item or a sheet row was activated.
pub(crate) extern "C" fn on_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, action)) = data
        .downcast_ref::<ActionRef>()
        .map(|r| (r.app.clone(), r.action.clone()))
    else {
        return Update::DoNothing;
    };
    run(&mut app, &mut info, action)
}

/// Whether `action` leaves File's page (the settings) where it is: the ones that open the settings, the bar, the about box or the
/// window's own look and size, and the one that closes the window.
fn keeps_the_pages(action: &Action) -> bool {
    matches!(
        action,
        Action::Settings
            | Action::Shortcuts
            | Action::About
            | Action::Palette
            | Action::CloseWindow
            | Action::ToggleSidebar
            | Action::Spelling
            | Action::SetTheme(_)
            | Action::SetMode(_)
            | Action::TextSize(_)
    )
}

/// Runs `action` on the app `data`.
pub(crate) fn run(data: &mut RefAny, info: &mut CallbackInfo, action: Action) -> Update {
    // An export renders with the state let go: it runs through the app handle, not inside the borrow.
    match action {
        Action::ExportPdf => return ui::export_pdf(data, info),
        Action::ExportMarkdown => return ui::export_markdown(data, info),
        Action::ExportText => return ui::export_text(data, info),
        _ => {}
    }
    with_state(data, info, |s, info, app| run_on(s, info, app, action))
}

#[allow(clippy::too_many_lines)] // one match: a command, its effect
pub(crate) fn run_on(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, action: Action) -> Update {
    // whatever a phone's sheet showed is answered now, and the status line's old notice is read
    s.sheet = None;
    s.notice.clear();
    // File's page (the settings) stands in place of the note: a command that works on the notes shows them again
    if !keeps_the_pages(&action) {
        kit::close_settings(&s.kit);
    }
    let phone = ui_frame::phone_now(s);
    match action {
        Action::NewPage => {
            jobs::new_note(info, app, s);
            // the new page is the one in the main view: a phone's drawer gives way to it
            s.sidebar = azul_appkit::form::after_choice(s.sidebar, phone);
        }
        Action::NewNotebook => {
            s.overlay = Overlay::NewNotebook {
                name: String::new(),
                error: String::new(),
            };
        }
        Action::NewNotebookIn(path) => {
            s.overlay = Overlay::NewNotebook {
                name: format!("{path}/"),
                error: String::new(),
            };
        }
        Action::RenameNotebook(path) => {
            s.overlay = Overlay::RenameNotebook {
                from: path.clone(),
                name: path,
                error: String::new(),
            };
        }
        Action::TrashNotebook(path) => ui::trash_notebook(info, app, s, &path),
        Action::OpenFile => ui::open_file_dialog(app),
        Action::ImportOther => crate::import_other::open(info, app, s),
        Action::Pin => return ui::toggle_pin(info, app, s),
        Action::History => ui_history::show_history(info, app, s),
        Action::Trash => {
            let Some(id) = s.open.clone() else {
                return Update::DoNothing;
            };
            ui::delete_note(info, app, s, &id);
        }
        Action::Restore => {
            let Some(id) = s.open.clone() else {
                return Update::DoNothing;
            };
            ui::restore_note(info, app, s, &id);
        }
        Action::DeleteForever => {
            if let Some(id) = s.open.clone() {
                s.overlay = Overlay::ConfirmDelete { id };
            }
        }
        Action::Command(command) => {
            let update = editor::run(s, info, command);
            editor::focus_editor(info);
            return update;
        }
        Action::Link => ui::open_link_sheet(s, info),
        Action::Sort(key) => {
            s.query.sort = key;
            s.query.descending = key != SortKey::Title;
            jobs::keep_sort(info, s);
        }
        Action::SortDirection => {
            s.query.descending = !s.query.descending;
            jobs::keep_sort(info, s);
        }
        Action::TextSize(size) => {
            s.settings.text_size = size;
            ui::save_settings(info, app, s);
        }
        // the bar takes the keyboard; Move to... tells what to type
        Action::Palette => {
            let _ = azul_appkit::command_bar::focus_bar(s, info, app);
        }
        Action::MovePage => {
            azul_appkit::command_bar::put_text(info, s, "/move ");
            let _ = azul_appkit::command_bar::focus_bar(s, info, app);
        }
        Action::Settings => {
            kit::open_settings(&s.kit, None);
            println!("AZNOTES_SCREEN settings");
        }
        Action::Shortcuts => {
            kit::open_settings(&s.kit, Some("Shortcuts"));
            println!("AZNOTES_SCREEN settings");
        }
        Action::About => s.about_open = true,
        Action::CloseWindow => {
            jobs::save_all(info, app, s, true);
            if jobs::nothing_on_the_way(s.saving.len(), s.moving) || s.close_refused {
                info.close_window();
            } else {
                // the last save's answer closes the window
                s.closing = true;
            }
        }
        Action::Spelling => {
            azul_appkit::spelling::open_menu(&s.spelling, info);
            return Update::DoNothing;
        }
        Action::ToggleSidebar => {
            s.sidebar = if s.sidebar == SidebarState::Expanded {
                SidebarState::Rail
            } else {
                SidebarState::Expanded
            };
        }
        Action::ShowTag(tag) => {
            s.query.search.clear();
            ui::show_scope(info, app, s, Scope::Tag(tag));
            // the pages of the tag are in the sidebar: a phone's drawer opens to show them
            if s.sidebar == SidebarState::Rail {
                s.sidebar = SidebarState::Expanded;
            }
        }
        Action::Open(id) => {
            if !s.library.get(&id).is_some_and(|n| model::in_scope(n, &s.query.scope)) {
                s.query.scope = Scope::All;
            }
            jobs::open_note(info, app, s, &id);
            jobs::focus_editor_soon(info);
        }
        Action::MoveTo(path) => {
            if let Some(id) = s.open.clone() {
                if let Some(note) = s.library.get_mut(&id) {
                    note.move_to(&path);
                }
                jobs::save_note(info, app, s, &id, false);
            }
        }
        Action::ShowScope(scope) => {
            s.query.search.clear();
            ui::show_scope(info, app, s, scope);
            if s.sidebar == SidebarState::Rail {
                s.sidebar = SidebarState::Expanded;
            }
        }
        Action::SetTheme(theme) => ui::set_look(info, app, s, Some(theme), None),
        Action::SetMode(mode) => ui::set_look(info, app, s, None, Some(mode)),
        Action::OpenLink(url) => {
            if editor::open_url(&url) {
                println!("AZNOTES_OPENED_LINK {url}");
            }
        }
        // the exports ran in `run`
        Action::ExportPdf | Action::ExportMarkdown | Action::ExportText => {}
    }
    Update::RefreshDom
}

// ---- the formatting commands of the ribbon ----

/// A heading of `level` (the editor's heading kinds).
#[must_use]
pub(crate) fn heading(level: u8) -> Action {
    Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Heading(level)))
}

/// The bulleted list.
#[must_use]
pub(crate) fn bullets() -> Action {
    Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Bullet(0)))
}

/// The numbered list.
#[must_use]
pub(crate) fn numbers() -> Action {
    Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Numbered(0)))
}

/// The check list.
#[must_use]
pub(crate) fn checklist() -> Action {
    Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Check(RichCheck {
        indent: 0,
        checked: false,
    })))
}

/// A code block.
#[must_use]
pub(crate) fn code_block() -> Action {
    Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Code(azul::str::String::from(""))))
}

/// A format over the selection (or at the caret).
#[must_use]
pub(crate) fn format(format: RichFormat) -> Action {
    Action::Command(RichTextCommand::ToggleFormat(format))
}

// ---- menus ----

/// A menu entry running `action`; `disabled` greys it.
#[must_use]
pub(crate) fn menu_item(app: &RefAny, text: &str, action: Action, disabled: bool) -> MenuItem {
    let mut item = StringMenuItem::create(label(text)).with_callback(action_ref(app, action), on_action);
    if disabled {
        item.menu_item_state = MenuItemState::Greyed;
    }
    MenuItem::String(item)
}

/// Opens `items` as a drop-down under the button that asked for it; where the pointer is when
/// there is no button.
pub(crate) fn open_menu_below(info: &mut CallbackInfo, items: Vec<MenuItem>) {
    let menu = Menu::create(items).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

/// Whether the page in the main view is in the Trash (restoring and deleting for good are for it).
#[must_use]
pub(crate) fn open_in_trash(s: &AppState) -> bool {
    s.open_note().is_some_and(model::Note::is_trashed)
}

#[cfg(test)]
#[path = "actions_test.rs"]
mod actions_test;
