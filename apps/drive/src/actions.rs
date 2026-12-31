//! What AzDrive does: every command of the ribbon, its File menu and drop-downs,
//! the context menus and the keyboard is an [`Action`], run by [`run_action`] on
//! the state. The
//! storage work goes to a `Thread` ([`crate::spawn`]); this module decides
//! what to ask for, keeps the transfer queue moving, and answers the
//! threads' results that need more than a refresh.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::{SystemTime, UNIX_EPOCH},
};

use azul::{
    dialog::{FileDialog, FileOpenMultiResult, FileOpenResult},
    dom::{ClipboardContent, VirtualKeyCode},
    menu::{Menu, MenuItem, MenuItemIcon, MenuItemState, MenuPopupPosition, StringMenuItem},
    option::{OptionFileTypeList, OptionMenuItemIcon},
    prelude::*,
    str::String as AzString,
    vec::StyledTextRunVec,
};
use azcloud_kit::azlin_contract::BucketOp;
use azlin_run_program::{Env, NotStarted, Program, Run, Time, Why};
use azlin_sdt::starters::MadeWith;
use azul_appkit::l10n::{label, t, Phrase, Text};
use azul_storage::{config::{self, DriveEntry, DriveLocation, DrivesFile}, key, Drive, DriveError, S3Drive};
use azul_storage_azul::{azul_transport::AzulTransport};

use crate::{
    browse::{self, Column, Place},
    command_line::{self, Platform},
    copying::Copied,
    fileops::{self, ConflictChoice, Plan, SourceItem, TransferKind, TransferReport},
    go,
    jobs::{Job, PreviewContent},
    page_deploy::{self, PageJob, PageOf},
    keys::{self, Command, Key, Mods, Step},
    l10n::drive_error_text,
    listing,
    model::{self, GroupBy, PaneShows, PaneWhen, ViewLayout},
    new_website::{self, NewIn},
    open_current, open_drive, open_slot,
    other_app::OtherApp,
    place_up, preview, refresh, save_settings, spawn, transfer_actions,
    ui_preview, ui_view,
    website_folder::{self, Offer},
    with_state, ClipboardItems, DriveState, Popup, PreviewState, PropertiesState,
    Renaming, Slot, TransferJob, UndoOp,
};
#[cfg(not(feature = "encryption"))]
use crate::{KeyringCall, KeyringOp};

// ==== Actions ====

/// A setting the ribbon's View tab turns on and off.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Toggle {
    NavigationPane,
    PreviewPane,
    DetailsPane,
    ItemCheckboxes,
    Extensions,
    HiddenItems,
    ConfirmDelete,
    /// The search reads the files' contents too (the Search tab's "File contents").
    SearchContents,
    /// The search passes over what .gitignore / .ignore files name.
    SearchIgnoreFiles,
    /// A cloud drive's index downloads the files not on this computer, within the cap.
    IndexCloudFiles,
}

/// Every command of the ribbon, its File menu, the menus and the backstage.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Action {
    // Clipboard
    Pin,
    Copy,
    Cut,
    Paste,
    CopyPath,
    // Organize
    MoveToMenu,
    CopyToMenu,
    MoveTo(Place),
    CopyTo(Place),
    ChooseLocation(TransferKind),
    DeleteMenu,
    Delete,
    DeletePermanently,
    Rename,
    // New
    NewFolder,
    NewItemMenu,
    NewTextDocument,
    NewEmptyFile,
    // Open
    Properties,
    Open,
    OpenMenu,
    Edit,
    // Select
    SelectAll,
    SelectNone,
    InvertSelection,
    /// The older versions of the selected file (an encrypted drive keeps them).
    Versions,
    // Share
    Share,
    Email,
    Zip,
    /// "More templates": the window with the whole list.
    NewWebsite(NewIn),
    /// A template of the menu "New from template".
    NewFromTemplate(NewIn, MadeWith),
    TemplateMenu,
    /// The folder as one page for a proxy of azproxy, next to the folder.
    PackageAsPage(PageOf),
    /// The folder is a website: AzWorkspace opens its deploy form with it.
    DeployToAzPages(PageOf),
    /// The page (a folder, or a `.sdt` file) goes to an admin who approves it ("Send to admin").
    SendPage(PageOf),
    /// What became of the pages that were sent.
    SentPages,
    /// `/deploy [proxy]`: the same, and the file goes where the proxy follows.
    Deploy(String),
    Download,
    Upload,
    // View
    Toggle(Toggle),
    /// When the pane beside the files is there.
    PaneWhen(PaneWhen),
    PaneMenu,
    SetLayout(ViewLayout),
    SortMenu,
    SortBy(Column),
    SortDescending(bool),
    GroupMenu,
    GroupBy(GroupBy),
    ColumnsMenu,
    ToggleColumn(Column),
    FitColumns,
    Options,
    /// The backstage's About page.
    About,
    // Drives
    AddDrive,
    AddLocalDrive,
    RemoveDrive,
    DriveProperties,
    Refresh,
    // Misc
    Undo,
    /// The selected items of the local trash (`.azdrive-trash/`) back where they were deleted from.
    RestoreFromTrash,
    /// The trash of the open drive (a drive on this computer).
    OpenTrash,
    Go(Place),
    /// The window's history one step back, one forward, and the folder above (the Home tab's
    /// Navigate group).
    Back,
    Forward,
    Up,
    CloseWindow,
    ShowTransfers,
    // File (Windows 8's File menu)
    /// Another AzDrive window - a process of its own - at the open place.
    NewWindow,
    /// The import window: the files in the export of another service.
    ImportOther,
    /// A terminal in the open folder: the system's, or Azlin's AzTerm.
    OpenTerminal {
        azterm: bool,
    },
    /// Forget the places visited (Recent locations, Frequent places) and / or where Back and
    /// Forward go.
    ClearHistory {
        recent: bool,
        back_forward: bool,
    },
    /// The Options at the keyboard shortcuts (File > Help).
    Shortcuts,
    // Home
    /// New > Easy access: pin the folder, add a folder as a drive.
    EasyAccessMenu,
    /// Open > Properties' arrow: the item's or the drive's properties.
    PropertiesMenu,
    // Share
    /// The selected files to this computer's printer.
    Print,
    // View
    /// Hide the selected items (a name with a leading dot is hidden), or show them again when
    /// they all are hidden.
    HideSelected,
    // Search
    /// The Search tab's Close search: the box empties, the folder shows again.
    CloseSearch,
    /// Location: every folder below the open one (`true`, "All subfolders") or its own items.
    SearchSubfolders(bool),
    /// Refine's menus and their choices.
    RefineDateMenu,
    RefineKindMenu,
    RefineSizeMenu,
    RefineDate(crate::find::DateRefine),
    RefineKind(crate::find::KindRefine),
    RefineSize(crate::find::SizeRefine),
    /// A click on a result column's header: sort by it (`None`: the order they were found in).
    SortResults(Option<Column>),
    /// The selected result's folder, opened with the result selected.
    OpenFileLocation,
    /// "Index this drive": the open drive's full-text index kept from now on, or thrown away.
    IndexDrive,
    /// The Search tab's Save search: the open search kept in the settings.
    SaveSearch,
    /// The Search tab's Saved searches: the menu of them.
    SavedSearchesMenu,
    /// A saved search run again (its place in the settings' list).
    RunSavedSearch(usize),
    /// The open search's saved search forgotten.
    ForgetSavedSearch,
    /// The folder sync: pair a drive with a folder, sync now, keep on this device, free up
    /// space, pause, stop, open the synced folder.
    Sync(crate::sync_view::SyncAction),
    // Location tabs
    /// A new location tab on the open folder (File > New tab, the overview's New tab row).
    NewTab,
    /// The selected folder in a new location tab (its context menu).
    OpenInNewTab,
    /// The tab overview opens or closes (the strip's tab button).
    TabOverview,
    // Search (the search view's bar and its empty states)
    /// The scope chips: the open folder, its drive, every drive.
    SearchScope(crate::find::SearchScope),
    /// A recent search or a spelling suggestion searched (its text into the box).
    SearchFor(String),
    /// "Search the files' contents too" when nothing was found.
    SearchContentsToo,
    /// "Clear filters": the Refine back to any kind, date and size.
    ClearRefines,
    /// The search box's text searched on every drive (`/search all`).
    SearchAllDrives(String),
    // Over the window
    /// Quick Look closes (a press on its scrim).
    CloseQuickLook,
}

/// A button's / menu item's click data.
pub(crate) struct ActionRef {
    pub app: RefAny,
    pub action: Action,
}

/// The data a button or menu item carries for `action`.
pub(crate) fn action_ref(app: &RefAny, action: Action) -> RefAny {
    RefAny::new(ActionRef {
        app: app.clone(),
        action,
    })
}

/// A button, a menu item or a backstage button was clicked.
pub(crate) extern "C" fn on_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, action)) = data
        .downcast_ref::<ActionRef>()
        .map(|r| (r.app.clone(), r.action.clone()))
    else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        run_action(info, app, s, action)
    })
}

/// A menu entry running `action`; `disabled` greys it.
pub(crate) fn menu_item(app: &RefAny, text: &str, action: Action, disabled: bool) -> MenuItem {
    menu_item_of(app, label(text), action, disabled)
}

/// The same with words that are made already.
fn menu_item_of(app: &RefAny, words: AzString, action: Action, disabled: bool) -> MenuItem {
    let mut item =
        StringMenuItem::create(words).with_callback(action_ref(app, action), on_action);
    if disabled {
        item.menu_item_state = MenuItemState::Greyed;
    }
    MenuItem::String(item)
}

/// A menu entry with a check mark.
pub(crate) fn check_item(app: &RefAny, text: &str, action: Action, checked: bool) -> MenuItem {
    let mut item =
        StringMenuItem::create(label(text)).with_callback(action_ref(app, action), on_action);
    item.icon = OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(checked));
    MenuItem::String(item)
}

/// A menu entry running `action`, greyed when it cannot run now.
fn able_item(app: &RefAny, s: &DriveState, label: &str, action: Action) -> MenuItem {
    let disabled = why_not(s, &action).is_some();
    menu_item(app, label, action, disabled)
}

/// Opens `items` as a drop-down under the button that asked for it (a ribbon button's arrow,
/// the address bar's chevron); where the pointer is when there is no button.
pub(crate) fn open_menu_below(info: &mut CallbackInfo, items: Vec<MenuItem>) {
    let menu = Menu::create(items).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

/// What does not run while the window is another app's file picker: everything that changes a
/// file, a drive or the clipboard.
pub(crate) fn refused_while_picking(action: &Action) -> bool {
    matches!(
        action,
        Action::Cut
            | Action::Paste
            | Action::MoveToMenu
            | Action::CopyToMenu
            | Action::MoveTo(_)
            | Action::CopyTo(_)
            | Action::ChooseLocation(_)
            | Action::DeleteMenu
            | Action::Delete
            | Action::DeletePermanently
            | Action::Rename
            | Action::HideSelected
            | Action::RestoreFromTrash
            | Action::NewItemMenu
            | Action::NewTextDocument
            | Action::NewEmptyFile
            | Action::Edit
            | Action::Share
            | Action::Versions
            | Action::Email
            | Action::Zip
            | Action::NewWebsite(_)
            | Action::NewFromTemplate(..)
            | Action::TemplateMenu
            | Action::PackageAsPage(_)
            | Action::DeployToAzPages(_)
            | Action::SendPage(_)
            | Action::SentPages
            | Action::Deploy(_)
            | Action::Download
            | Action::Upload
            | Action::AddDrive
            | Action::AddLocalDrive
            | Action::RemoveDrive
            | Action::Undo
            | Action::NewWindow
            | Action::ImportOther
            | Action::OpenTerminal { .. }
    )
}

/// What a source that is only browsed (a database, a web server) refuses: every write to it, and
/// every way of taking an item out of it.
pub(crate) fn refused_read_only(action: &Action) -> bool {
    matches!(
        action,
        Action::NewFolder
            | Action::NewItemMenu
            | Action::NewTextDocument
            | Action::NewEmptyFile
            | Action::Paste
            | Action::Cut
            | Action::Rename
            | Action::HideSelected
            | Action::Delete
            | Action::DeletePermanently
            | Action::DeleteMenu
            | Action::MoveToMenu
            | Action::MoveTo(_)
            | Action::ChooseLocation(TransferKind::Move)
            | Action::Upload
            | Action::Zip
            | Action::NewWebsite(_)
            | Action::NewFromTemplate(..)
            | Action::TemplateMenu
            | Action::PackageAsPage(_)
            | Action::DeployToAzPages(_)
            | Action::SendPage(_)
            | Action::Deploy(_)
    )
}

/// Why `action` cannot run now, or `None` when it can (the ribbon greys the
/// control and says why).
pub(crate) fn why_not(s: &DriveState, action: &Action) -> Option<String> {
    // What the drive's state does not take (a ban, a freeze, a lockdown, a lock): the contract's
    // table says it, the state's words say why.
    if let Some(reason) = crate::access::refuses(s, action) {
        return Some(reason);
    }
    // Another app's file picker changes nothing and goes nowhere else: it picks (a new folder
    // to save into is the one change it makes, as a system's dialog).
    if s.picker.is_some() && refused_while_picking(action) {
        return Some(String::from("azdrive-why-picking"));
    }
    // A source AzDrive browses but does not write (a database, a web server).
    let read_only = s.current_drive().is_some_and(|i| s.slots[i].read_only());
    if read_only && refused_read_only(action) {
        return Some(String::from("azdrive-why-read-only"));
    }
    let in_folder = s.current_drive().is_some();
    let selected = !s.selection.is_empty() && in_folder;
    let need_folder = || (!in_folder).then(|| String::from("azdrive-why-open-folder"));
    let need_selection = || {
        if !in_folder {
            Some(String::from("azdrive-why-open-and-select"))
        } else if s.selection.is_empty() {
            Some(String::from("azdrive-why-select"))
        } else {
            None
        }
    };
    match action {
        Action::Pin => match &s.place {
            Place::Folder { .. } => None,
            _ => Some(String::from("azdrive-why-pin-folder")),
        },
        // Copy path copies the open folder's path when nothing is selected.
        Action::CopyPath => need_folder(),
        Action::Copy | Action::Cut | Action::MoveToMenu | Action::CopyToMenu
        | Action::DeleteMenu | Action::Delete | Action::DeletePermanently | Action::Zip
        | Action::Email => need_selection(),
        Action::Share => need_selection(),
        Action::Versions => (!has_versions(s)).then(|| String::from("azdrive-why-versions")),
        Action::Paste => need_folder().or_else(|| {
            s.clipboard
                .is_none()
                .then(|| String::from("azdrive-why-nothing-to-paste"))
        }),
        Action::Rename => need_selection()
            .or_else(|| (s.selection.len() != 1).then(|| String::from("azdrive-why-rename-one"))),
        Action::NewFolder | Action::NewItemMenu | Action::NewTextDocument
        | Action::NewEmptyFile | Action::Upload | Action::SelectAll
        | Action::InvertSelection => need_folder(),
        Action::NewWebsite(into) | Action::NewFromTemplate(into, _) => new_website::place(s, *into).err().map(String::from),
        Action::TemplateMenu => new_website::place(s, NewIn::OpenFolder).err().map(String::from),
        // The menu asks this for each of its lines, so nobody looks at the disk here: `page_folder` does when the command runs.
        Action::SendPage(PageOf::Item { .. }) | Action::PackageAsPage(PageOf::Item { .. }) => None,
        Action::SendPage(PageOf::Shown) => need_folder().or_else(|| crate::page_send::source(s).err().map(String::from)),
        Action::DeployToAzPages(of) => website_folder::why_not(s, of).map(|why| String::from(why.key())),
        Action::PackageAsPage(PageOf::Shown) | Action::Deploy(_) => need_folder().or_else(|| page_source(s).err().map(String::from)),
        Action::SelectNone => need_selection(),
        Action::Download => need_selection(),
        Action::Open | Action::OpenMenu => match &s.place {
            // A search of This PC: its results open.
            Place::ThisPc if s.find.is_some() => s
                .selection
                .is_empty()
                .then(|| String::from("azdrive-why-open-result")),
            Place::ThisPc if s.selected_drive.is_none() => {
                Some(String::from("azdrive-why-open-drive"))
            }
            Place::QuickAccess if s.selected_pin.is_none() => {
                Some(String::from("azdrive-why-open-pin"))
            }
            Place::Folder { .. } if !selected => Some(String::from("azdrive-why-open-item")),
            _ => None,
        },
        Action::Edit => need_selection().or_else(|| match s.single_selected() {
            Some(e) if !e.is_folder => None,
            Some(_) => Some(String::from("azdrive-why-edit-folder")),
            None => Some(String::from("azdrive-why-edit-one")),
        }),
        Action::RemoveDrive => match drive_in_view(s) {
            Some(i) if s.slots.get(i).is_some_and(Slot::is_built_in) => {
                Some(String::from("azdrive-why-built-in-drive"))
            }
            Some(_) => None,
            None => Some(String::from("azdrive-why-select-drive")),
        },
        Action::DriveProperties => (drive_in_view(s).is_none())
            .then(|| String::from("azdrive-why-select-drive")),
        Action::Back => (!s.history.can_go_back()).then(|| String::from("azdrive-why-no-back")),
        Action::Forward => {
            (!s.history.can_go_forward()).then(|| String::from("azdrive-why-no-forward"))
        }
        Action::Up => place_up(&s.place)
            .is_none()
            .then(|| String::from("azdrive-why-no-up")),
        Action::Undo => s
            .undo
            .is_empty()
            .then(|| String::from("azdrive-why-nothing-to-undo")),
        Action::RestoreFromTrash => (!selection_in_trash(s))
            .then(|| String::from("azdrive-why-restore-trash")),
        Action::OpenTrash => trash_place(s)
            .is_none()
            .then(|| String::from("azdrive-why-no-trash")),
        Action::SortMenu | Action::GroupMenu | Action::ColumnsMenu | Action::FitColumns => {
            need_folder()
        }
        Action::OpenTerminal { azterm } => match s.current_drive() {
            Some(i) if s.slots[i].is_local() => (*azterm && OtherApp::AzTerm.program().is_none())
                .then(|| String::from("azdrive-why-no-azterm")),
            Some(_) => Some(String::from("azdrive-why-terminal-cloud")),
            None => Some(String::from("azdrive-why-terminal-local")),
        },
        Action::Print => need_selection().or_else(|| {
            if !s.current_drive().is_some_and(|i| s.slots[i].is_local()) {
                Some(String::from("azdrive-why-print-cloud"))
            } else if s.selected_entries().iter().any(|e| e.is_folder) {
                Some(String::from("azdrive-why-print-folder"))
            } else {
                None
            }
        }),
        Action::HideSelected => need_selection(),
        Action::Toggle(Toggle::SearchContents)
            if s.find.as_ref().is_some_and(|f| f.remote)
                && !s
                    .current_drive_id()
                    .is_some_and(|id| s.settings.indexed_drives.contains(&id)) =>
        {
            Some(String::from("azdrive-why-search-contents-cloud"))
        }
        Action::Toggle(Toggle::IndexCloudFiles)
            if s.current_drive().is_some_and(|i| s.local_root(i).is_some()) =>
        {
            Some(String::from("azdrive-why-index-local"))
        }
        Action::CloseSearch => (s.find.is_none() && !s.search_open)
            .then(|| String::from("azdrive-why-no-search")),
        Action::OpenInNewTab => s
            .single_selected()
            .filter(|e| e.is_folder)
            .is_none()
            .then(|| String::from("azdrive-why-one-folder")),
        Action::OpenFileLocation => {
            if s.find.is_none() {
                Some(String::from("azdrive-why-search-first"))
            } else if s.selection.len() != 1 {
                Some(String::from("azdrive-why-one-result"))
            } else {
                None
            }
        }
        Action::SaveSearch => s
            .find
            .is_none()
            .then(|| String::from("azdrive-why-save-search")),
        Action::SavedSearchesMenu => s
            .settings
            .saved_searches
            .is_empty()
            .then(|| String::from("azdrive-why-no-saved-searches")),
        Action::ForgetSavedSearch => open_saved_search(s)
            .is_none()
            .then(|| String::from("azdrive-why-not-saved")),
        Action::IndexDrive => match s.current_drive() {
            None => Some(String::from("azdrive-why-index-open")),
            Some(_) if s.cache_dir.is_none() => Some(String::from("azdrive-why-no-cache")),
            Some(_) => None,
        },
        Action::Sync(what) => crate::sync_view::why_not(s, *what),
        _ => None,
    }
}

/// Runs `action` (or says why it cannot run).
pub(crate) fn run_action(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, action: Action) {
    // The repository's page over the rows reads again on a refresh, and gives way to them for a command that works on them.
    if crate::forge_place::before_action(info, app, s, &action) {
        return;
    }
    if let Some(reason) = why_not(s, &action) {
        // A key of the resources, or a ban's words as they are.
        s.warn(crate::l10n::said(&reason));
        return;
    }
    match action {
        Action::Pin => toggle_pin(info, app, s),
        Action::Copy => {
            if let Some(said) = copy_selected(s, false) {
                if offer_files(info, s) {
                    s.copying.asked(Copied::Files(said));
                } else {
                    s.info(said);
                }
            }
        }
        Action::Cut => {
            if let Some(said) = copy_selected(s, true) {
                s.info(said);
            }
        }
        Action::Paste => {
            if !paste_from_system(info, app, s) {
                paste(info, app, s);
            }
        }
        Action::CopyPath => copy_path(info, s),
        Action::MoveToMenu => destination_menu(info, app, s, TransferKind::Move),
        Action::CopyToMenu => destination_menu(info, app, s, TransferKind::Copy),
        Action::MoveTo(place) => transfer_selection_to(info, app, s, TransferKind::Move, place),
        Action::CopyTo(place) => transfer_selection_to(info, app, s, TransferKind::Copy, place),
        Action::ChooseLocation(kind) => {
            // The system's folder dialog, at the open folder when it is on this computer.
            let start = s
                .current_drive()
                .and_then(|i| s.local_dir(i, s.prefix()))
                .map(|dir| AzString::from(dir.to_string_lossy().into_owned()));
            let _request = FileDialog::open_directory(
                label(match kind {
                    TransferKind::Move => "azdrive-pick-move-to",
                    _ => "azdrive-pick-copy-to",
                }),
                match start {
                    Some(dir) => OptionString::Some(dir),
                    None => OptionString::None,
                },
                RefAny::new(TransferPick {
                    app: app.clone(),
                    kind,
                }),
                on_destination_picked,
            );
        }
        Action::DeleteMenu => open_menu_below(info, delete_items(app, s)),
        Action::Delete => delete_selected(info, app, s, false),
        Action::DeletePermanently => delete_selected(info, app, s, true),
        Action::Rename => start_rename(s),
        Action::NewFolder => new_item(info, app, s, &t("azdrive-new-folder-name"), true),
        Action::NewItemMenu => open_menu_below(info, new_items(app)),
        Action::NewTextDocument => {
            new_item(info, app, s, &t("azdrive-new-text-document-name"), false);
        }
        Action::NewEmptyFile => new_item(info, app, s, &t("azdrive-new-file-name"), false),
        Action::Properties => show_properties(info, app, s),
        Action::Open | Action::Edit => open_selected(info, app, s),
        Action::OpenMenu => open_menu_below(info, open_items(app)),
        Action::PaneMenu => open_menu_below(info, pane_items(app, s)),
        Action::PaneWhen(when) => set_pane_when(info, app, s, when),
        Action::SelectAll => select_all(info, app, s),
        Action::SelectNone => {
            s.selection.clear();
            s.print_selection();
        }
        Action::InvertSelection => {
            let keys = s.visible_keys();
            let order: Vec<&str> = keys.iter().map(String::as_str).collect();
            s.selection.invert(&order);
            s.print_selection();
        }
        // A signed address names an object of the bucket, and the bucket of an encrypted drive has none under the
        // file's name: there a link opens on a page (`links`).
        #[cfg(feature = "encryption")]
        Action::Share if s.current_drive().is_some_and(|i| crate::links::offered(&s.slots[i])) => crate::links::open_form(s),
        Action::Share => share_link(info, s),
        #[cfg(feature = "encryption")]
        Action::Versions => crate::versions::open(info, app, s),
        #[cfg(not(feature = "encryption"))]
        Action::Versions => {}
        Action::Email => email_selected(s),
        Action::Zip => zip_selected(info, app, s),
        Action::NewWebsite(into) => new_website::open(s, into, None),
        Action::NewFromTemplate(into, with) => new_website::open(s, into, Some(with)),
        Action::TemplateMenu => open_menu_below(info, template_items(app, s, NewIn::OpenFolder)),
        Action::PackageAsPage(of) => package_as_page(info, app, s, &of, false, ""),
        Action::DeployToAzPages(of) => website_folder::deploy(info, app, s, &of),
        Action::SendPage(of) => crate::page_send::open_form(info, app, s, &of),
        Action::SentPages => crate::page_send::open_sent(info, app, s),
        // A website goes the way of its menu entry. With a server's name the file goes to that one.
        Action::Deploy(args) if args.trim().is_empty() && website_folder::is_for_azworkspace(s) => website_folder::deploy(info, app, s, &PageOf::Shown),
        Action::Deploy(args) => package_as_page(info, app, s, &PageOf::Shown, true, &args),
        Action::Download => download_selected(info, app, s),
        Action::Upload => {
            let _request = FileDialog::open_multiple_files(
                label("azdrive-pick-upload"),
                OptionString::None,
                OptionFileTypeList::None,
                app.clone(),
                on_upload_picked,
            );
        }
        Action::Toggle(which) => toggle(info, app, s, which),
        Action::SetLayout(layout) => set_layout(info, app, s, layout),
        Action::SortMenu => open_menu_below(info, sort_items(app, s)),
        Action::SortBy(column) => sort_by(info, app, s, column, None),
        Action::SortDescending(descending) => {
            let column = s.settings.sort.column;
            sort_by(info, app, s, column, Some(descending));
        }
        Action::GroupMenu => open_menu_below(info, group_items(app, s)),
        Action::GroupBy(group) => {
            s.settings.group_by = group;
            println!("AZDRIVE_GROUP {}", group.english());
            // Groups by size or date need every item's stat (the scan reads names only).
            if needs_all_stats(s) {
                request_sort_stats(info, app, s);
            }
            request_view_work(info, app, s);
            save_settings(info, app, s);
        }
        Action::ColumnsMenu => open_menu_below(info, column_items(app, s)),
        Action::ToggleColumn(column) => {
            s.settings.columns.toggle(column);
            save_settings(info, app, s);
        }
        Action::FitColumns => {
            let show_extensions = s.settings.show_extensions;
            let entries: Vec<browse::Entry> = s.visible_entries().into_iter().cloned().collect();
            let refs: Vec<&browse::Entry> = entries.iter().collect();
            let now = s.outside.now();
            s.settings.columns.fit(&refs, show_extensions, now);
            save_settings(info, app, s);
        }
        Action::Options => {
            let was_open = azul_appkit::ui::settings_open(&s.kit);
            s.backstage = Some(0);
            azul_appkit::ui::open_settings(&s.kit, Some("View"));
            crate::options_opened(s, was_open);
        }
        Action::About => s.backstage = Some(1),
        Action::AddDrive => {
            if s.popup.is_none() {
                open_drive_form(s, None);
            }
        }
        Action::AddLocalDrive => {
            let _request = FileDialog::open_directory(
                label("azdrive-pick-local-drive"),
                OptionString::None,
                app.clone(),
                on_local_drive_picked,
            );
        }
        Action::RemoveDrive => {
            if let Some(index) = drive_in_view(s) {
                let drive_id = s.slots[index].entry.id.clone();
                s.popups_opened += 1;
                s.popup.open(Popup::ConfirmForget { drive_id });
            }
        }
        Action::DriveProperties => {
            if let Some(index) = drive_in_view(s) {
                open_properties(info, app, s, Vec::new(), Some(index));
            }
        }
        Action::Refresh => refresh(info, app, s),
        Action::Back => run_command(info, app, s, Command::Back),
        Action::Forward => run_command(info, app, s, Command::Forward),
        Action::Up => run_command(info, app, s, Command::Up),
        Action::Undo => undo(info, app, s),
        Action::RestoreFromTrash => restore_from_trash(info, app, s),
        Action::OpenTrash => {
            if let Some(place) = trash_place(s) {
                go(info, app, s, place, true);
            }
        }
        Action::Go(place) => go(info, app, s, place, true),
        Action::CloseWindow => info.close_window(),
        Action::ShowTransfers => {
            s.popups_opened += 1;
            s.popup.open(Popup::Transfers { auto: false });
        }
        Action::NewWindow => open_new_window(s),
        Action::ImportOther => crate::import_other::open(info, app, s),
        Action::OpenTerminal { azterm } => open_terminal(s, azterm),
        Action::ClearHistory {
            recent,
            back_forward,
        } => {
            if recent {
                // The open place stays the one place visited.
                let here = s.place.clone();
                s.recent.clear();
                s.recent.push(here);
            }
            if back_forward {
                s.history.clear();
            }
            // "Everything" takes the recent searches too: they are kept over a restart.
            if recent && back_forward && !s.settings.recent_searches.is_empty() {
                s.settings.recent_searches.clear();
                save_settings(info, app, s);
            }
            println!("AZDRIVE_DONE history {recent} {back_forward}");
            s.info(Text::key(match (recent, back_forward) {
                (true, true) => "azdrive-history-cleared-all",
                (true, false) => "azdrive-history-cleared-recent",
                _ => "azdrive-history-cleared-back-forward",
            }));
        }
        Action::Shortcuts => {
            let was_open = azul_appkit::ui::settings_open(&s.kit);
            s.backstage = Some(0);
            azul_appkit::ui::open_settings(&s.kit, Some("Shortcuts"));
            crate::options_opened(s, was_open);
        }
        Action::EasyAccessMenu => {
            let items = vec![
                able_item(app, s, "azdrive-menu-pin", Action::Pin),
                menu_item(
                    app,
                    "azdrive-menu-add-local-drive",
                    Action::AddLocalDrive,
                    false,
                ),
            ];
            open_menu_below(info, items);
        }
        Action::PropertiesMenu => {
            let items = vec![
                able_item(app, s, "azdrive-menu-properties", Action::Properties),
                able_item(app, s, "azdrive-menu-drive-properties", Action::DriveProperties),
            ];
            open_menu_below(info, items);
        }
        Action::Print => print_selected(s),
        Action::HideSelected => hide_selected(info, app, s),
        Action::CloseSearch => close_search(info, app, s),
        Action::SearchSubfolders(yes) => {
            s.settings.search_subfolders = yes;
            println!("AZDRIVE_SEARCH_LOCATION {}", if yes { "subfolders" } else { "folder" });
            save_settings(info, app, s);
            crate::start_find(info, app, s);
        }
        Action::RefineDateMenu => {
            let items = crate::find::DateRefine::ALL
                .iter()
                .map(|d| check_item(app, d.label(), Action::RefineDate(*d), s.refines.date == *d))
                .collect();
            open_menu_below(info, items);
        }
        Action::RefineKindMenu => {
            let items = crate::find::KindRefine::ALL
                .iter()
                .map(|k| check_item(app, k.label(), Action::RefineKind(*k), s.refines.kind == *k))
                .collect();
            open_menu_below(info, items);
        }
        Action::RefineSizeMenu => {
            let items = crate::find::SizeRefine::ALL
                .iter()
                .map(|z| check_item(app, z.label(), Action::RefineSize(*z), s.refines.size == *z))
                .collect();
            open_menu_below(info, items);
        }
        Action::RefineDate(date) => {
            s.refines.date = date;
            refined(info, app, s);
        }
        Action::RefineKind(kind) => {
            s.refines.kind = kind;
            refined(info, app, s);
        }
        Action::RefineSize(size) => {
            s.refines.size = size;
            refined(info, app, s);
        }
        Action::SortResults(column) => {
            if let Some(find) = s.find.as_mut() {
                let sort = column.map(|column| match find.sort {
                    Some(sort) => sort.clicked(column),
                    None => browse::Sort {
                        column,
                        descending: false,
                    },
                });
                find.set_sort(sort);
                println!(
                    "AZDRIVE_RESULTS_SORT {}",
                    sort.map_or_else(
                        || String::from("found"),
                        |sort| format!(
                            "{} {}",
                            sort.column.label(),
                            if sort.descending { "desc" } else { "asc" }
                        )
                    )
                );
            }
        }
        Action::OpenFileLocation => open_file_location(info, app, s),
        Action::IndexDrive => toggle_index(info, app, s),
        Action::SaveSearch => save_search(info, app, s),
        Action::SavedSearchesMenu => {
            let mut items: Vec<MenuItem> = s
                .settings
                .saved_searches
                .iter()
                .enumerate()
                .map(|(at, saved)| menu_item(app, &saved.name, Action::RunSavedSearch(at), false))
                .collect();
            if open_saved_search(s).is_some() {
                items.push(MenuItem::Separator);
                items.push(menu_item(
                    app,
                    "azdrive-menu-forget-saved-search",
                    Action::ForgetSavedSearch,
                    false,
                ));
            }
            open_menu_below(info, items);
        }
        Action::RunSavedSearch(at) => run_saved_search(info, app, s, at),
        Action::ForgetSavedSearch => {
            if let Some(at) = open_saved_search(s) {
                let gone = s.settings.saved_searches.remove(at);
                println!("AZDRIVE_SAVED_SEARCH_FORGOTTEN {}", gone.name);
                save_settings(info, app, s);
            }
        }
        Action::Sync(what) => crate::sync_jobs::run_action(info, app, s, None, what),
        Action::NewTab => crate::ui_tabs::new_tab(info, app, s),
        Action::OpenInNewTab => {
            let key = s.selection.single().map(str::to_string);
            if let Some((drive, folder)) = key.and_then(|key| result_place(s, &key)) {
                crate::ui_tabs::open_in_new_tab(info, app, s, Place::folder(&drive, &folder));
            }
        }
        Action::TabOverview => crate::ui_tabs::toggle_overview(s),
        Action::SearchScope(scope) => {
            s.settings.search_scope = scope;
            println!("AZDRIVE_SEARCH_SCOPE {scope:?}");
            save_settings(info, app, s);
            crate::start_find(info, app, s);
        }
        Action::SearchFor(text) => {
            s.search = text;
            s.search_open = true;
            // a recent or saved search opens the search view itself
            s.search_popover = false;
            let query = s.search.clone();
            crate::ui_command_bar::show_search(info, s, &query);
            crate::start_find(info, app, s);
        }
        Action::SearchContentsToo => {
            s.settings.search_contents = true;
            save_settings(info, app, s);
            crate::start_find(info, app, s);
        }
        Action::ClearRefines => {
            s.refines = crate::find::Refines::default();
            refined(info, app, s);
        }
        Action::SearchAllDrives(text) => {
            s.settings.search_scope = crate::find::SearchScope::AllDrives;
            save_settings(info, app, s);
            run_action(info, app, s, Action::SearchFor(text));
        }
        Action::CloseQuickLook => crate::ui_overlays::close_quick_look(s),
    }
}

/// The open search as Save search would keep it.
fn open_search_saved(s: &DriveState) -> crate::find::SavedSearch {
    crate::find::SavedSearch::of(&s.search, &s.settings, s.refines, &s.place)
}

/// Where the open search is among the saved ones (by its name), when a search is open.
fn open_saved_search(s: &DriveState) -> Option<usize> {
    s.find.as_ref()?;
    crate::find::saved_position(&s.settings.saved_searches, &open_search_saved(s).name)
}

/// Save search: the open search kept in the settings under its text's name (in place of a saved
/// search of that name), with the Search tab's choices and the place it searches.
fn save_search(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.find.is_none() {
        return;
    }
    let saved = open_search_saved(s);
    let name = saved.name.clone();
    crate::find::save_search(&mut s.settings.saved_searches, saved);
    println!("AZDRIVE_SEARCH_SAVED {name}");
    s.info(Phrase::new("azdrive-search-saved").arg("name", name.as_str()));
    save_settings(info, app, s);
}

/// A saved search run again: its place opened, the Search tab's choices and the Refine set as it
/// kept them, its text in the search box.
fn run_saved_search(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, at: usize) {
    let Some(saved) = s.settings.saved_searches.get(at).cloned() else {
        return;
    };
    if !saved.drive.is_empty() && s.slot_index(&saved.drive).is_none() {
        s.error(Phrase::new("azdrive-saved-search-drive-gone").arg("name", saved.name.as_str()));
        return;
    }
    let place = saved.place();
    if place != s.place {
        go(info, app, s, place, true);
    }
    s.settings.search_contents = saved.contents;
    s.settings.search_subfolders = saved.subfolders;
    s.settings.search_ignore_files = saved.ignore_files;
    s.refines = saved.refines();
    s.search = saved.query.clone();
    crate::ui_command_bar::show_search(info, s, &saved.query);
    println!("AZDRIVE_SAVED_SEARCH_RUN {}", saved.name);
    save_settings(info, app, s);
    crate::start_find(info, app, s);
}

/// "Index this drive": the open drive's index is made and kept up to date from now on (an
/// update now, one at every start, one when a search finds it old), or - again - thrown away
/// (an update running stops first).
fn toggle_index(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    if let Some(at) = s.settings.indexed_drives.iter().position(|d| *d == drive_id) {
        s.settings.indexed_drives.remove(at);
        println!("AZDRIVE_INDEX off {drive_id}");
        match s.indexes.get(&drive_id) {
            // Thrown away when it has stopped (its answer).
            Some(index) if index.progress.is_some() => {
                index.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            _ => crate::remove_index(info, app, s, &drive_id),
        }
    } else {
        s.settings.indexed_drives.push(drive_id.clone());
        println!("AZDRIVE_INDEX on {drive_id}");
        crate::update_index(info, app, s, &drive_id);
    }
    save_settings(info, app, s);
}

/// A Refine changed: the search runs again with it.
fn refined(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    println!("AZDRIVE_SEARCH_REFINE {}", s.refines.label());
    crate::start_find(info, app, s);
}

/// The drive and the drive's key of the result row `row`: a This PC row names its drive, any
/// other is the open drive's.
fn result_place(s: &DriveState, row: &str) -> Option<(String, String)> {
    match crate::find::split_pc_key(row) {
        Some((drive, key)) => Some((drive.to_string(), key.to_string())),
        None => Some((s.current_drive_id()?, row.to_string())),
    }
}

/// Open file location: the folder the selected result is in opens, the result selected once
/// it is listed (the search closes, as Explorer's does).
fn open_file_location(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(row) = s.selection.single().map(str::to_string) else {
        return;
    };
    let Some((drive, item)) = result_place(s, &row) else {
        return;
    };
    let folder = fileops::parent_of(&item);
    go(info, app, s, Place::folder(&drive, &folder), true);
    s.select_when_listed = Some(item);
}

/// A result of the bar's popover was chosen (Enter, a tap): a folder opens, a file's folder opens with the file selected once it is
/// listed. The search ends, as Explorer's does when a result's location opens.
pub(crate) fn open_result(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, row: usize) {
    let Some((key, is_folder)) = s
        .find
        .as_ref()
        .and_then(|find| find.shown().get(row).map(|e| (e.key.clone(), e.is_folder)))
    else {
        return;
    };
    let Some((drive, item)) = result_place(s, &key) else {
        return;
    };
    println!("AZDRIVE_SEARCH_RESULT_OPENED {item}");
    if is_folder {
        go(info, app, s, Place::folder(&drive, &item), true);
    } else {
        let folder = fileops::parent_of(&item);
        go(info, app, s, Place::folder(&drive, &folder), true);
        s.select_when_listed = Some(item);
    }
}

/// The popover's last row, or Shift and Enter: the search view takes the leaf with all the results.
pub(crate) fn show_all_results(s: &mut DriveState) {
    println!("AZDRIVE_SEARCH_SHOW_ALL");
    s.search_popover = false;
}

/// The search view closes: the search box empties, the search stops (its text joins the
/// recent searches when it found something) and the folder's own rows show again.
pub(crate) fn close_search(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if crate::remember_open_search(s) {
        save_settings(info, app, s);
    }
    let was_open = crate::stop_find(s);
    if was_open || s.search_open || !s.search.is_empty() {
        println!("AZDRIVE_SEARCH_CLOSED");
        crate::ui_command_bar::clear_search(info, s);
    }
    s.search.clear();
    s.search_open = false;
    s.search_popover = false;
    s.refines = crate::find::Refines::default();
}

/// Escape in the search view: a search with text loses its text (the view stays on the recent
/// and saved searches), an empty one closes.
fn escape_search(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.search.is_empty() || s.search_popover {
        close_search(info, app, s);
    } else {
        s.search.clear();
        crate::ui_command_bar::clear_search(info, s);
        crate::start_find(info, app, s);
    }
}

// ==== File menu, Print, Hide ====

/// File > Open new window: another AzDrive (a process of its own, as Explorer's "Open new
/// process") at the open place, with this run's switches - the place in `--open`.
fn open_new_window(s: &mut DriveState) {
    let Ok(me) = std::env::current_exe() else {
        s.error(Text::key("azdrive-new-window-no-program"));
        return;
    };
    // The place as the address bar names it, This PC and Quick access in English: the new
    // process reads it before its window says a word.
    let path = match &s.place {
        Place::ThisPc => String::from(browse::THIS_PC),
        Place::QuickAccess => String::from(browse::QUICK_ACCESS),
        place => browse::path_text(place, Some(&s.drive_name(place))),
    };
    let args = crate::args::new_window_args(std::env::args().skip(1), &path);
    match leave_open(Run::new(Program::file(me), &args, OF_THE_PERSON, AS_LONG_AS_IT_IS_OPEN)) {
        Ok(()) => {
            println!("AZDRIVE_NEW_WINDOW {path}");
            s.info(Phrase::new("azdrive-new-window-opens").arg("path", path.as_str()));
        }
        Err(e) => s.error(Phrase::new("azdrive-new-window-failed").arg("detail", e.to_string())),
    }
}

/// File > Open terminal here: the system's terminal (or AzTerm) in the open folder.
fn open_terminal(s: &mut DriveState, azterm: bool) {
    let Some(dir) = s
        .current_drive()
        .and_then(|i| s.local_dir(i, s.prefix()))
    else {
        return;
    };
    let spawned = if azterm {
        match OtherApp::AzTerm.program() {
            Some(program) => leave_open(terminal(Program::file(program), &[], &dir)),
            None => {
                s.error(Text::key("azdrive-why-no-azterm"));
                return;
            }
        }
    } else {
        system_terminal(&dir)
    };
    match spawned {
        Ok(()) => {
            println!("AZDRIVE_DONE terminal {}", dir.display());
            s.info(Phrase::new("azdrive-terminal-opens").arg("folder", dir.display().to_string()));
        }
        Err(e) => s.error(Phrase::new("azdrive-terminal-failed").arg("detail", e.to_string())),
    }
}

/// For a program with a window of its own. It ends when the person closes it.
const AS_LONG_AS_IT_IS_OPEN: Time = Time::NoLimit { because: "the person closes it" };
const OF_THE_PERSON: Env = Env::WholeOfThePerson { because: "the person works in it, as if they had opened it themselves" };

/// Starts a program that stays open without AzDrive.
fn leave_open(run: Run) -> Result<(), NotStarted> {
    // how it ends is between the person and the program
    run.leave(|_| ()).map(|_| ())
}

fn terminal(program: Program, words: &[&str], dir: &Path) -> Run {
    let run = Run::new(program, words, OF_THE_PERSON, AS_LONG_AS_IT_IS_OPEN).folder(dir);
    command_line::env_of(Platform::this()).iter().fold(run, |run, (name, value)| run.variable(name, value))
}

/// The system's terminal in `dir`: Terminal on macOS, a new console on Windows, the desktop's
/// terminal emulator elsewhere (the Debian alternative first, then the common ones).
fn system_terminal(dir: &Path) -> Result<(), NotStarted> {
    if cfg!(target_os = "macos") {
        let words = [OsStr::new("-a"), OsStr::new("Terminal"), dir.as_os_str()];
        return leave_open(Run::new(Program::file("/usr/bin/open"), words, OF_THE_PERSON, AS_LONG_AS_IT_IS_OPEN));
    }
    if cfg!(windows) {
        let cmd = command_line::windows_program("cmd.exe");
        // The first text after `start` is the title of the window.
        return leave_open(terminal(Program::file(&cmd), &["/C", "start", "", &cmd], dir));
    }
    let of_the_desktop = leave_open(terminal(Program::on_path("x-terminal-emulator"), &[], dir));
    ["gnome-terminal", "konsole", "xfce4-terminal", "xterm"].into_iter().fold(of_the_desktop, |opened, name| {
        // one that is there and does not start says why
        opened.or_else(|not| if not.why == Why::NoSuchProgram { leave_open(terminal(Program::on_path(name), &[], dir)) } else { Err(not) })
    })
}

/// The variable in which [`WINDOWS_PRINT`] gets the path of the file.
const PRINT_FILE_VAR: &str = "AZDRIVE_PRINT_FILE";

/// The words for PowerShell that print a file through the print verb of its app: always the same script, and the path of the file in the
/// environment. PowerShell joins every word after `-Command` into one script, so `-Command Start-Process ... -FilePath <path>` ran a file
/// named `x;calc.exe` or `$(calc)x.txt` (allowed on NTFS, and a shared drive can bring one) as code (X-DELTA-AZDRIVE-FILES-11).
static WINDOWS_PRINT: &[&str] = &["-NoProfile", "-NonInteractive", "-Command", "Start-Process -Verb Print -FilePath $env:AZDRIVE_PRINT_FILE"];

/// What prints `paths`: `lp` gets all of them, the printing system's own command on macOS and Linux. On Windows each file goes to its app.
///
/// `print` is asked with the words and with the file for [`PRINT_FILE_VAR`].
pub(crate) fn print_by<E>(paths: &[PathBuf], platform: Platform, mut print: impl FnMut(&[&OsStr], Option<&Path>) -> Result<(), E>) -> Result<(), E> {
    match platform {
        Platform::Unix => {
            let words: Vec<&OsStr> = [OsStr::new("--")].into_iter().chain(paths.iter().map(|path| path.as_os_str())).collect();
            print(&words, None)
        }
        Platform::Windows => {
            let words: Vec<&OsStr> = WINDOWS_PRINT.iter().map(OsStr::new).collect();
            paths.iter().try_for_each(|path| print(&words, Some(path)))
        }
    }
}

/// Starts the program that prints. It goes on without AzDrive: a large file takes its time.
fn start_print(words: &[&OsStr], file: Option<&Path>) -> Result<(), NotStarted> {
    let program = match Platform::this() {
        Platform::Unix => Program::usual("lp"),
        Platform::Windows => Program::file(command_line::windows_program("WindowsPowerShell\\v1.0\\powershell.exe")),
    };
    let run = Run::new(program, words, OF_THE_PERSON, Time::NoLimit { because: "a large file takes its time" });
    leave_open(match file {
        Some(file) => run.variable(PRINT_FILE_VAR, file),
        None => run,
    })
}

/// The selected files of drive `index` on this computer; none on a cloud drive.
///
/// # Errors
///
/// One of them is a link that leads out of a synced folder.
pub(crate) fn paths_to_print(s: &DriveState, index: usize) -> Result<Vec<PathBuf>, DriveError> {
    let files = s.selected_entries().into_iter().filter(|e| !e.is_folder);
    files.filter_map(|e| s.local_item(index, &e.key).transpose()).collect()
}

/// Share > Print: the selected files to this computer's default printer.
fn print_selected(s: &mut DriveState) {
    let Some(index) = s.current_drive() else {
        return;
    };
    let paths = match paths_to_print(s, index) {
        Ok(paths) => paths,
        Err(e) => {
            s.warn(drive_error_text(&e));
            return;
        }
    };
    if paths.is_empty() {
        return;
    }
    match print_by(&paths, Platform::this(), start_print) {
        Ok(()) => {
            println!("AZDRIVE_DONE printed {}", paths.len());
            s.success(Phrase::new("azdrive-printed").arg("count", paths.len()));
        }
        Err(e) => s.error(Phrase::new("azdrive-print-failed").arg("detail", e.to_string())),
    }
}

/// View > Hide selected items: an item whose name starts with a dot is hidden (the trash, the
/// dotfiles), so hiding renames the selected items with a leading dot - and when they all are
/// hidden already, without it. Each is a rename Ctrl+Z takes back.
fn hide_selected(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let entries: Vec<browse::Entry> = s.selected_entries().into_iter().cloned().collect();
    let unhide = entries.iter().all(browse::Entry::is_hidden);
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let Some(drive) = open_current(s) else {
        return;
    };
    let mut renamed = 0;
    for entry in entries {
        // The trash is found by its name: shown under another one, every delete in it is lost to
        // Restore and to Undo.
        if fileops::is_in_trash(&entry.key) {
            continue;
        }
        let name = if unhide {
            entry.name.trim_start_matches('.').to_string()
        } else if entry.is_hidden() {
            continue;
        } else {
            format!(".{}", entry.name)
        };
        let parent = fileops::parent_of(&entry.key);
        // A search's result in another folder: the drive refuses a name that is taken there.
        let taken = parent == s.prefix() && s.entries.iter().any(|e| e.name == name);
        if name.is_empty() || taken {
            continue; // nothing left of the name, or the name is taken
        }
        let to = if entry.is_folder {
            format!("{parent}{name}/")
        } else {
            format!("{parent}{name}")
        };
        spawn(
            info,
            app,
            s,
            Job::Rename {
                drive: drive.clone(),
                drive_id: drive_id.clone(),
                from: entry.key,
                to,
            },
        );
        renamed += 1;
    }
    if renamed > 0 && !unhide && !s.settings.show_hidden {
        s.info(Phrase::new("azdrive-hid-items").arg("count", renamed));
    }
}

// ==== Keyboard ====

/// Explorer's key from azul's key code.
fn key_of(code: VirtualKeyCode) -> Key {
    use VirtualKeyCode as V;
    let letter = |c: char| Key::Char(c);
    match code {
        V::Return | V::NumpadEnter => Key::Enter,
        V::Back => Key::Back,
        V::Delete => Key::Delete,
        V::Escape => Key::Escape,
        V::Tab => Key::Tab,
        V::Space => Key::Space,
        V::Up => Key::Up,
        V::Down => Key::Down,
        V::Left => Key::Left,
        V::Right => Key::Right,
        V::Home => Key::Home,
        V::End => Key::End,
        V::PageUp => Key::PageUp,
        V::PageDown => Key::PageDown,
        V::F2 => Key::F2,
        V::F3 => Key::F3,
        V::F5 => Key::F5,
        V::F10 => Key::F10,
        V::Apps => Key::Apps,
        V::A => letter('a'),
        V::B => letter('b'),
        V::C => letter('c'),
        V::D => letter('d'),
        V::E => letter('e'),
        V::F => letter('f'),
        V::G => letter('g'),
        V::H => letter('h'),
        V::I => letter('i'),
        V::J => letter('j'),
        V::K => letter('k'),
        V::L => letter('l'),
        V::M => letter('m'),
        V::N => letter('n'),
        V::O => letter('o'),
        V::P => letter('p'),
        V::Q => letter('q'),
        V::R => letter('r'),
        V::S => letter('s'),
        V::T => letter('t'),
        V::U => letter('u'),
        V::V => letter('v'),
        V::W => letter('w'),
        V::X => letter('x'),
        V::Y => letter('y'),
        V::Z => letter('z'),
        V::Key0 | V::Numpad0 => letter('0'),
        V::Key1 | V::Numpad1 => letter('1'),
        V::Key2 | V::Numpad2 => letter('2'),
        V::Key3 | V::Numpad3 => letter('3'),
        V::Key4 | V::Numpad4 => letter('4'),
        V::Key5 | V::Numpad5 => letter('5'),
        V::Key6 | V::Numpad6 => letter('6'),
        V::Key7 | V::Numpad7 => letter('7'),
        V::Key8 | V::Numpad8 => letter('8'),
        V::Key9 | V::Numpad9 => letter('9'),
        _ => Key::Other,
    }
}

/// Whether the keyboard focus is in a text field (the path, the search,
/// a rename, a form): its keys are its own.
fn in_text_field(info: &CallbackInfo) -> bool {
    let Some(mut node) = info.get_focused_node().into_option() else {
        return false;
    };
    for _ in 0..6 {
        let classes = info.get_node_classes(node);
        if classes
            .as_slice()
            .iter()
            .any(|c| c.as_str().contains("text-input"))
        {
            return true;
        }
        match info.get_parent(node).into_option() {
            Some(parent) => node = parent,
            None => return false,
        }
    }
    false
}

/// Explorer's keyboard, at window level.
pub(crate) extern "C" fn on_key_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(code) = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option()
    else {
        return Update::DoNothing;
    };
    let m = info.get_key_modifiers();
    let mods = Mods {
        shift: m.shift,
        ctrl: m.primary_down(),
        alt: m.alt,
        control: m.ctrl,
    };
    // azlin-appkit's keys first: Mod+, opens the Options, F1 at the keyboard shortcuts, Escape
    // closes them.
    let kit = data.downcast_ref::<DriveState>().map(|s| s.kit.clone());
    if let Some(kit) = kit {
        let was_open = azul_appkit::ui::settings_open(&kit);
        if let Some(update) = azul_appkit::ui::handle_key(&kit, &mut info) {
            if let Some(mut s) = data.downcast_mut::<DriveState>() {
                let open = azul_appkit::ui::settings_open(&kit);
                s.backstage = open.then_some(0);
                if open {
                    crate::options_opened(&mut s, was_open);
                }
            }
            return update;
        }
    }
    if in_text_field(&info) {
        // The location tabs' keys work wherever the keyboard is; Escape in the empty search
        // box closes the search view (the box itself clears a text it holds).
        let command = keys::command_for(key_of(code), mods);
        let app = data.clone();
        let Some(mut guard) = data.downcast_mut::<DriveState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        // The box's own Escape emptied it before this handler ran: this is that Escape.
        let cleared_now = core::mem::take(&mut s.search_cleared_now);
        if s.popup.is_some() || s.backstage_shown().is_some() || s.renaming.is_some() {
            return Update::DoNothing;
        }
        let window_key = match command {
            Some(
                Command::NewTab
                | Command::CloseTab
                | Command::NextTab
                | Command::PrevTab
                | Command::JumpTab(_)
                | Command::TabOverview,
            ) => true,
            // The tab overview over the window closes first, wherever the keyboard is.
            Some(Command::Escape) => {
                s.tab_overview
                    || (s.search_open
                        && s.search.is_empty()
                        && !cleared_now
                        && !s.editing_path)
            }
            _ => false,
        };
        let Some(command) = command.filter(|_| window_key) else {
            return Update::DoNothing;
        };
        info.prevent_default();
        run_command(&mut info, &app, s, command);
        return Update::RefreshDom;
    }
    let Some(command) = keys::command_for(key_of(code), mods) else {
        return Update::DoNothing;
    };
    if grid_handles(command) && in_icon_grid(&info) {
        return Update::DoNothing;
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    if s.popup.is_some() || s.backstage_shown().is_some() {
        if command == Command::Escape {
            info.prevent_default();
            close_popup(&mut info, &app, s);
            s.backstage = None;
            return Update::RefreshDom;
        }
        return Update::DoNothing;
    }
    if s.renaming.is_some() {
        // The field lost the keyboard with a name that was refused: Escape gives the name up from
        // anywhere, or the window would take no key until the field is clicked again.
        if command == Command::Escape {
            s.renaming = None;
            info.prevent_default();
            return Update::RefreshDom;
        }
        return Update::DoNothing;
    }
    // The repository's page over the rows takes Escape (it closes) and F5 (it reads again); the keys of the rows wait,
    // so none of them reaches rows that cannot be seen.
    if s.forge.shown {
        match command {
            Command::Escape => crate::forge_place::hide(s),
            Command::Refresh => crate::forge_place::reload(&mut info, &app, s),
            _ => return Update::DoNothing,
        }
        info.prevent_default();
        return Update::RefreshDom;
    }
    // Quick Look takes Space and Escape (it closes) and the arrows (they step through the
    // files, the preview following).
    if s.quick_look {
        match command {
            Command::QuickLook | Command::Escape => crate::ui_overlays::close_quick_look(s),
            Command::Move {
                step: step @ (Step::Prev | Step::Next | Step::PrevRow | Step::NextRow),
                ..
            } => move_focus(&mut info, &app, s, step, false, false),
            _ => return Update::DoNothing,
        }
        info.prevent_default();
        return Update::RefreshDom;
    }
    // The system's BACK arrives as an Escape: what is open over the folder closes, several selected files are let go, then the folder that was shown before this
    // one shows. In the first one the key is not taken, and the phone leaves the app.
    let command = if info.is_system_back() && !escape_closes(s) {
        // (a phone's open drawer and its sheet close themselves)
        let covered = s.sheet.is_some() || (s.phone && s.sidebar_state() == azul::widgets::SidebarState::Expanded);
        if covered || !s.history.can_go_back() {
            return Update::DoNothing;
        }
        Command::Back
    } else {
        command
    };
    info.prevent_default();
    run_command(&mut info, &app, s, command);
    Update::RefreshDom
}

/// Whether Escape has something to close in the window ([`Command::Escape`]), or several selected files to let go of (on a phone the row
/// at the top is always selected).
fn escape_closes(s: &DriveState) -> bool {
    s.selection.len() > 1 || s.tab_overview || s.editing_path || s.search_open || !s.search.is_empty() || s.find.is_some() || s.picker.is_some()
}

/// The window was resized: the grid's rows for the arrow keys. The window is built again only
/// when what its build reads of the size changes: the icon grid (which draws exactly its
/// viewport) is shown. The frame keeps its parts' sizes and the folder view lays its rows out
/// for its new box without a new window.
pub(crate) extern "C" fn on_resized(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let size = info.get_current_window_state().size.dimensions;
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let wider = (s.window_width - size.width).abs() >= 1.0;
    let taller = size.height - s.window_height;
    s.window_width = size.width;
    s.window_height = size.height;
    if wider {
        // The view's new width is known once it draws again; the estimate until then.
        s.view_width = 0.0;
    }
    if s.view_scroll.1 > 0.0 {
        // The chrome above and below the view keeps its height: the view gains (or loses)
        // what the window does.
        s.view_scroll.1 = (s.view_scroll.1 + taller).max(1.0);
    }
    if wider || taller.abs() >= 1.0 {
        // Rows came into view: what they lack (sizes, counts, thumbnails) is asked for.
        request_view_work(&mut info, &handle, s);
    }
    if crate::ui_view::uses_icon_grid(s) && (wider || taller.abs() >= 1.0) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// A transfer that runs this long shows Explorer's progress dialog (once).
pub(crate) const PROGRESS_DIALOG_AFTER_MS: u64 = 2_000;

/// A progress message arrived: a transfer that has run [`PROGRESS_DIALOG_AFTER_MS`] shows the
/// progress dialog (azul's ProgressDialog over the queue), unless another dialog is open or it
/// was shown for this transfer already. It closes by itself when the queue is done.
pub(crate) fn show_progress_when_long(s: &mut DriveState) {
    if s.popup.is_some() {
        return;
    }
    if let Some(id) = s.queue.wants_progress_dialog(now_ms(), PROGRESS_DIALOG_AFTER_MS) {
        s.queue.mark_dialog_shown(id);
        s.popups_opened += 1;
        s.popup.open(Popup::Transfers { auto: true });
    }
}

/// Milliseconds since 1970 (type-ahead's clock, the transfers' start times).
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Seconds since 1970 (azlin-storage's clock, DEDUP_OFFICE D23).
pub(crate) fn now_secs() -> u64 {
    azul_storage::time::now_unix()
}

/// Runs a keyboard command.
pub(crate) fn run_command(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    command: Command,
) {
    match command {
        Command::Open => run_action(info, app, s, Action::Open),
        Command::Properties => show_properties(info, app, s),
        Command::Up => {
            if let Some(place) = place_up(&s.place) {
                crate::go_out(info, app, s, place, true);
            }
        }
        Command::Back => {
            let current = s.place.clone();
            if let Some(place) = s.history.back(current) {
                crate::go_out(info, app, s, place, false);
            }
        }
        Command::Forward => {
            let current = s.place.clone();
            if let Some(place) = s.history.forward(current) {
                go(info, app, s, place, false);
            }
        }
        Command::Refresh => refresh(info, app, s),
        Command::Escape => {
            s.type_ahead.clear();
            if s.tab_overview {
                crate::ui_tabs::toggle_overview(s);
            } else if s.editing_path {
                s.editing_path = false;
                s.location_text.clear();
            } else if s.search_open || !s.search.is_empty() || s.find.is_some() {
                escape_search(info, app, s);
            } else if s.picker.is_some() {
                // A file dialog's Escape: the request is called off.
                crate::picker::cancel(info, s);
            } else {
                s.selection.clear();
                s.print_selection();
            }
        }
        Command::Rename => run_action(info, app, s, Action::Rename),
        Command::Delete => run_action(info, app, s, Action::Delete),
        Command::DeletePermanently => run_action(info, app, s, Action::DeletePermanently),
        Command::Copy => run_action(info, app, s, Action::Copy),
        Command::Cut => run_action(info, app, s, Action::Cut),
        Command::Paste => {
            // Nothing was copied here: files copied in another app are pasted, if there are any.
            if s.clipboard.is_some() || !paste_from_system(info, app, s) {
                run_action(info, app, s, Action::Paste);
            }
        }
        Command::SelectAll => run_action(info, app, s, Action::SelectAll),
        Command::Undo => run_action(info, app, s, Action::Undo),
        Command::NewFolder => run_action(info, app, s, Action::NewFolder),
        Command::ContextMenu => {
            let menu = context_menu(app, s);
            info.open_menu(menu);
        }
        Command::Move { step, extend, keep } => move_focus(info, app, s, step, extend, keep),
        Command::ToggleFocused => {
            s.selection.toggle_focused();
            s.print_selection();
        }
        Command::TypeAhead(c) => type_ahead(info, app, s, c),
        Command::Layout(n) => {
            if let Some(layout) = ViewLayout::ALL.get(usize::from(n).saturating_sub(1)) {
                set_layout(info, app, s, *layout);
            }
        }
        Command::PreviewPane => run_action(info, app, s, Action::Toggle(Toggle::PreviewPane)),
        Command::DetailsPane => run_action(info, app, s, Action::Toggle(Toggle::DetailsPane)),
        Command::NewTab => crate::ui_tabs::new_tab(info, app, s),
        Command::CloseTab => {
            let showing = s.tabs.current();
            crate::ui_tabs::close_tab(info, app, s, showing);
        }
        Command::NextTab | Command::PrevTab => {
            let to = s.tabs.cycle(command == Command::PrevTab);
            crate::ui_tabs::switch_tab(info, app, s, to);
        }
        Command::JumpTab(digit) => {
            if let Some(to) = s.tabs.jump(digit) {
                crate::ui_tabs::switch_tab(info, app, s, to);
            }
        }
        Command::TabOverview => crate::ui_tabs::toggle_overview(s),
        Command::QuickLook => crate::ui_overlays::toggle_quick_look(info, app, s),
    }
}

/// Whether the keyboard focus is on the icon layouts' grid (azul's IconGrid), which moves,
/// selects, opens and types ahead by itself - and reports it as its events.
fn in_icon_grid(info: &CallbackInfo) -> bool {
    let Some(mut node) = info.get_focused_node().into_option() else {
        return false;
    };
    for _ in 0..4 {
        let classes = info.get_node_classes(node);
        if classes
            .as_slice()
            .iter()
            .any(|c| c.as_str() == "__azul-native-icon-grid")
        {
            return true;
        }
        match info.get_parent(node).into_option() {
            Some(parent) => node = parent,
            None => return false,
        }
    }
    false
}

/// The keys the focused icon grid handles itself (the window's keyboard leaves them). F2 is
/// one: the grid edits the focused tile's name in its own field and reports the new name.
pub(crate) fn grid_handles(command: Command) -> bool {
    matches!(
        command,
        Command::Move { .. }
            | Command::ToggleFocused
            | Command::TypeAhead(_)
            | Command::Open
            | Command::SelectAll
            | Command::ContextMenu
            | Command::Rename
    )
}


/// An arrow / Home / End / Page key: the focus (and the selection) moves.
fn move_focus(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    step: Step,
    extend: bool,
    keep: bool,
) {
    let columns = s.grid_columns();
    match s.place {
        Place::ThisPc if s.find.is_none() => {
            if s.slots.is_empty() {
                return;
            }
            s.selected_drive = step.moved(s.selected_drive, s.slots.len());
        }
        Place::QuickAccess => {
            if s.settings.pinned.is_empty() {
                return;
            }
            s.selected_pin = step.moved(s.selected_pin, s.settings.pinned.len());
        }
        // A folder, or a search's results (of This PC too).
        _ => {
            // The order the view shows (grouped: group after group).
            let keys: Vec<String> = ui_view::shown_order(s)
                .into_iter()
                .map(|e| e.key.clone())
                .collect();
            let order: Vec<&str> = keys.iter().map(String::as_str).collect();
            s.selection
                .step(&order, step.delta(columns, 10), extend, keep);
            s.print_selection();
            request_preview(info, app, s);
            reveal_focus(info, s);
        }
    }
}

/// The virtual view scrolls the item the keyboard is on into view.
fn reveal_focus(info: &mut CallbackInfo, s: &mut DriveState) {
    if let Some(key) = s.selection.focus().map(str::to_string) {
        ui_view::reveal_item(info, s, &key);
    }
}

/// A letter typed: the next name starting with what was typed.
fn type_ahead(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, c: char) {
    let query = s.type_ahead.push(c, now_ms());
    match s.place {
        Place::ThisPc if s.find.is_none() => {
            // The names the window shows (the home folder's in its language).
            let shown: Vec<String> = s.slots.iter().map(crate::Slot::name).collect();
            let names: Vec<&str> = shown.iter().map(String::as_str).collect();
            if let Some(i) = model::type_ahead_match(&names, &query, s.selected_drive) {
                s.selected_drive = Some(i);
            }
        }
        Place::QuickAccess => {
            let names: Vec<&str> = s.settings.pinned.iter().map(|p| p.name.as_str()).collect();
            if let Some(i) = model::type_ahead_match(&names, &query, s.selected_pin) {
                s.selected_pin = Some(i);
            }
        }
        _ => {
            let show_extensions = s.settings.show_extensions;
            let entries = s.visible_entries();
            let names: Vec<String> = entries
                .iter()
                .map(|e| e.display_name(show_extensions))
                .collect();
            let keys: Vec<String> = entries.iter().map(|e| e.key.clone()).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let current = s
                .selection
                .focus()
                .and_then(|f| keys.iter().position(|k| k == f));
            if let Some(i) = model::type_ahead_match(&refs, &query, current) {
                let key = keys[i].clone();
                s.selection.click(&key);
                s.print_selection();
                request_preview(info, app, s);
                reveal_focus(info, s);
            }
        }
    }
}

// ==== Selection and opening ====

/// A click on an item: alone, Ctrl+click toggles, Shift+click ranges.
pub(crate) fn click_item(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    key: &str,
    toggle: bool,
    range: bool,
) {
    if s.renaming.as_ref().is_some_and(|r| r.key != key) {
        commit_rename(info, app, s);
    }
    let keys = s.visible_keys();
    let order: Vec<&str> = keys.iter().map(String::as_str).collect();
    match (toggle, range) {
        (true, true) => s.selection.add_range(key, &order),
        (false, true) => s.selection.extend(key, &order),
        (true, false) => s.selection.toggle(key),
        (false, false) => s.selection.click(key),
    }
    s.type_ahead.clear();
    s.print_selection();
    s.pane.chosen();
    request_preview(info, app, s);
}

/// Select all.
fn select_all(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let keys = s.visible_keys();
    let order: Vec<&str> = keys.iter().map(String::as_str).collect();
    s.selection.select_all(&order);
    s.print_selection();
    request_preview(info, app, s);
}

/// Enter / double-click / Open: a folder opens, a file goes to the OS's app
/// (a cloud file is fetched first), a drive or pin opens.
pub(crate) fn open_selected(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.find.is_some() && s.place == Place::ThisPc {
        // A search of This PC: the selected result opens.
        if let Some(row) = s.selection.single().map(str::to_string) {
            activate(info, app, s, &row);
        }
        return;
    }
    match &s.place {
        Place::ThisPc => {
            if let Some(index) = s.selected_drive {
                let id = s.slots[index].entry.id.clone();
                go(info, app, s, Place::folder(&id, ""), true);
            }
        }
        Place::QuickAccess => {
            if let Some(pin) = s.selected_pin.and_then(|i| s.settings.pinned.get(i)).cloned() {
                go(info, app, s, Place::folder(&pin.drive, &pin.prefix), true);
            }
        }
        Place::Folder { .. } => {
            let focus = s.selection.focus().map(str::to_string);
            let key = match (s.selection.single(), focus) {
                (Some(key), _) => Some(key.to_string()),
                (None, Some(focus)) if s.selection.contains(&focus) => Some(focus),
                _ => s.selection.keys().first().cloned(),
            };
            if let Some(key) = key {
                activate(info, app, s, &key);
            }
        }
    }
}

/// Opens one item: a folder in the window, a file with the OS's app.
pub(crate) fn activate(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, key: &str) {
    let Some(entry) = s.entry(key).cloned() else {
        return;
    };
    if let Some((drive_id, item)) = crate::find::split_pc_key(key) {
        // A result of This PC's search: its folder opens, its file through its own drive.
        let (drive_id, item) = (drive_id.to_string(), item.to_string());
        if entry.is_folder {
            go(info, app, s, Place::folder(&drive_id, &item), true);
            return;
        }
        let Some(drive) = open_drive(s, &drive_id) else {
            return;
        };
        s.info(opening_phrase(&*drive, &item, &entry.name));
        let copies = azul_storage::scratch::Scratch::open_copies_of(&drive_id);
        spawn(
            info,
            app,
            s,
            Job::Open {
                drive,
                key: item,
                copies,
            },
        );
        return;
    }
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    if entry.is_folder {
        go(info, app, s, Place::folder(&drive_id, &entry.key), true);
        return;
    }
    // Another app's file picker answers the file instead of opening it.
    if s.picker.is_some() {
        crate::picker::pick(info, app, s, vec![entry.key.clone()]);
        return;
    }
    // A synced file in the cloud only (or an encrypted copy) comes down - and is decrypted -
    // first, through its pairing.
    if crate::sync_jobs::open_if_synced(info, app, s, &drive_id, &entry) {
        return;
    }
    let Some(drive) = open_current(s) else {
        return;
    };
    s.info(opening_phrase(&*drive, &entry.key, &entry.name));
    let copies = azul_storage::scratch::Scratch::open_copies_of(&drive_id);
    spawn(
        info,
        app,
        s,
        Job::Open {
            drive,
            key: entry.key,
            copies,
        },
    );
}

/// What the status line says while `name` opens: its own name where it opens in place, and that
/// it is a read-only copy for a file of a cloud drive (AZ-U13: an edit of that copy cannot be
/// saved where it was opened, and the line is the place to say why).
pub(crate) fn opening_phrase(drive: &dyn Drive, key: &str, name: &str) -> Phrase {
    let said = if drive.local_path(key).is_some() {
        "azdrive-opening"
    } else {
        "azdrive-opening-copy"
    };
    Phrase::new(said).arg("name", name)
}

// ==== Clipboard ====

/// Ctrl+C / Ctrl+X: the selected items wait for a paste. Answers what is said about it; `None`: nothing is selected.
fn copy_selected(s: &mut DriveState, cut: bool) -> Option<Text> {
    let drive = s.current_drive_id()?;
    let items = s.selected_items();
    if items.is_empty() {
        return None;
    }
    println!(
        "AZDRIVE_CLIPBOARD {} {}",
        if cut { "cut" } else { "copy" },
        items.len()
    );
    let said = if cut {
        "azdrive-clipboard-cut"
    } else {
        "azdrive-clipboard-copied"
    };
    let said = Text::from(Phrase::new(said).arg("count", items.len()));
    s.clipboard = Some(ClipboardItems { drive, items, cut });
    Some(said)
}

/// The paths of the items `keys` of the drive in the folder `root`, as the system's clipboard takes
/// files.
pub(crate) fn file_paths(root: &Path, keys: &[String]) -> Vec<String> {
    keys.iter()
        .map(|key| {
            crate::jobs::path_in(root, key)
                .to_string_lossy()
                .trim_end_matches('/')
                .to_string()
        })
        .collect()
}

/// The items `keys` of drive `index` as other apps get them. One that is a link out of a synced folder is not among them: a mail would
/// take the file that it leads to.
fn files_for_others(s: &DriveState, index: usize, keys: Vec<String>) -> Vec<String> {
    let Some(root) = s.local_root(index) else {
        return Vec::new();
    };
    let keys: Vec<String> = keys.into_iter().filter(|key| s.local_dir(index, key).is_some()).collect();
    file_paths(&root, &keys)
}

/// Copy of items on this computer: other apps can paste them too (a mail, Finder, Explorer). The
/// items of a cloud drive have no file here, and a cut is this window's own. Whether there is one for them.
fn offer_files(info: &mut CallbackInfo, s: &DriveState) -> bool {
    let Some(index) = s.current_drive() else {
        return false;
    };
    let paths = files_for_others(s, index, s.selected_items().into_iter().map(|item| item.key).collect());
    if paths.is_empty() {
        return false;
    }
    let files: Vec<AzString> = paths.iter().map(|path| AzString::from(path.as_str())).collect();
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(paths.join("\n")),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::from(files),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
    true
}

/// The files of the system's clipboard that a paste takes instead of what was copied here:
/// `system` are their paths, `own` the clipboard of this window as `(cut, paths on this computer)`.
/// A cut here is meant; a copy here that the system's clipboard still names is the same files; other
/// files there were copied since.
pub(crate) fn system_files_to_paste(
    own: Option<(bool, Vec<String>)>,
    system: Vec<String>,
) -> Option<Vec<String>> {
    if system.is_empty() {
        return None;
    }
    match own {
        Some((cut, paths)) if cut || paths.is_empty() || paths == system => None,
        _ => Some(system),
    }
}

/// Pastes the files copied in another app (Finder, Explorer) into the open folder, when they are
/// what a paste means now. Whether it did.
fn paste_from_system(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) -> bool {
    if why_not(s, &Action::Upload).is_some() {
        return false;
    }
    let system: Vec<String> = info
        .get_system_clipboard()
        .into_option()
        .map(|content| {
            content
                .files
                .as_slice()
                .iter()
                .map(|path| path.as_str().trim_end_matches('/').to_string())
                .filter(|path| !path.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let own = s.clipboard.as_ref().map(|clip| {
        let keys: Vec<String> = clip.items.iter().map(|item| item.key.clone()).collect();
        (
            clip.cut,
            s.slot_index(&clip.drive).map_or_else(Vec::new, |index| files_for_others(s, index, keys)),
        )
    });
    let Some(files) = system_files_to_paste(own, system) else {
        return false;
    };
    upload_paths(info, app, s, files.into_iter().map(PathBuf::from).collect());
    true
}

/// Ctrl+V: the clipboard's items into the open folder (a cut moves them).
fn paste(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(clip) = s.clipboard.clone() else {
        return;
    };
    let Some(target_id) = s.current_drive_id() else {
        return;
    };
    let prefix = s.prefix().to_string();
    let kind = if clip.cut {
        TransferKind::Move
    } else {
        TransferKind::Copy
    };
    enqueue_transfer(info, app, s, kind, &clip.drive, clip.items, &target_id, &prefix, None);
    if clip.cut {
        // Explorer: what was cut is pasted once.
        s.clipboard = None;
    }
}

/// Where an item is, as text: the file's path on this computer, the `s3://bucket/key` of a
/// cloud object, `<scheme>://<key>` of a data source's (`webdav://docs/a.txt`,
/// `sqlite://customers/rows/1.json`).
pub(crate) fn item_location(s: &DriveState, drive_id: &str, item_key: &str) -> String {
    let Some(index) = s.slot_index(drive_id) else {
        return item_key.to_string();
    };
    match &s.slots[index].entry.location {
        DriveLocation::Local { root } => {
            let mut path = PathBuf::from(root);
            for segment in item_key.split('/').filter(|p| !p.is_empty()) {
                path.push(segment);
            }
            path.display().to_string()
        }
        DriveLocation::S3 { bucket, .. } => format!("s3://{bucket}/{item_key}"),
        DriveLocation::Opendal { scheme, .. } => format!("{scheme}://{item_key}"),
        DriveLocation::Database { engine, .. } => format!("{}://{item_key}", engine.key()),
        DriveLocation::Space { .. } => format!("{}/{item_key}", s.slots[index].name()),
    }
}

/// Copy path: the selected items' locations on the system clipboard.
/// The keys Copy path copies: the selected items', else the open folder's own.
pub(crate) fn keys_to_copy(selected: Vec<String>, folder: &str) -> Vec<String> {
    if selected.is_empty() {
        vec![folder.to_string()]
    } else {
        selected
    }
}

fn copy_path(info: &mut CallbackInfo, s: &mut DriveState) {
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let selected: Vec<String> = s.selected_entries().iter().map(|e| e.key.clone()).collect();
    let text = keys_to_copy(selected, s.prefix())
        .iter()
        .map(|key| item_location(s, &drive_id, key))
        .collect::<Vec<_>>()
        .join("\n");
    let lines = text.lines().count();
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
    println!("AZDRIVE_DONE copied-path {lines}");
    s.copying.asked(Copied::Info(Phrase::new("azdrive-copied-paths").arg("count", lines).into()));
}

// ==== The transfer queue ====

/// "Copying 3 items to docs".
fn transfer_label(kind: TransferKind, items: &[SourceItem], target: &str) -> Text {
    let name = match items {
        [one] => key::last_segment(&one.key).to_string(),
        _ => String::new(),
    };
    Phrase::new("azdrive-transfer-label")
        .arg("kind", kind.name())
        .arg("count", items.len())
        .arg("name", name)
        .arg("target", target)
        .into()
}

/// Queues copying (or moving) `items` of drive `source_id` into
/// `target_prefix` of drive `target_id`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn enqueue_transfer(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    kind: TransferKind,
    source_id: &str,
    items: Vec<SourceItem>,
    target_id: &str,
    target_prefix: &str,
    auto: Option<ConflictChoice>,
) {
    let Some(source) = open_drive(s, source_id) else {
        s.error(Text::key("azdrive-transfer-drive-gone"));
        return;
    };
    let Some(target) = open_drive(s, target_id) else {
        return;
    };
    let target_name = s.place_title(&Place::folder(target_id, target_prefix));
    let action = s.actions.begin();
    enqueue_with(
        info,
        app,
        s,
        action,
        kind,
        (source_id.to_string(), source),
        items,
        (target_id.to_string(), target),
        target_prefix,
        &target_name,
        auto,
    );
}

/// Queues a transfer between two opened drives (an OS folder for uploads
/// and downloads).
#[allow(clippy::too_many_arguments)]
pub(crate) fn enqueue_with(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    action: u64,
    kind: TransferKind,
    source: (String, Arc<dyn Drive>),
    items: Vec<SourceItem>,
    target: (String, Arc<dyn Drive>),
    target_prefix: &str,
    target_name: &str,
    auto: Option<ConflictChoice>,
) {
    if items.is_empty() {
        return;
    }
    enqueue_routed(
        info,
        app,
        s,
        crate::sync_jobs::Transfer {
            kind,
            source,
            items,
            target,
            target_prefix: target_prefix.to_string(),
            target_name: target_name.to_string(),
            auto,
            action,
        },
    );
}

/// Queues `transfer` - through the synced folder when its source or target is a plain synced
/// drive's own listing (`sync_jobs::route_transfer`; it waits while cloud-only files of it come
/// down).
pub(crate) fn enqueue_routed(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    transfer: crate::sync_jobs::Transfer,
) {
    // Nothing goes into a drive that takes no writes (an upload, a paste, a drop), nothing moves
    // out of one that takes no deletes.
    let refused = crate::access::refuses_op(s, &transfer.target.0, BucketOp::Write).or_else(|| {
        transfer
            .kind
            .removes_source()
            .then(|| crate::access::refuses_op(s, &transfer.source.0, BucketOp::Delete))
            .flatten()
    });
    if let Some(why) = refused {
        s.warn(why);
        return;
    }
    let Some(crate::sync_jobs::Transfer {
        kind,
        source,
        items,
        target,
        target_prefix,
        target_name,
        auto,
        action,
    }) = crate::sync_jobs::route_transfer(info, app, s, transfer)
    else {
        return;
    };
    let target_prefix = target_prefix.as_str();
    let target_name = target_name.as_str();
    let label = transfer_label(kind, &items, target_name);
    let notice = s.actions.queued(action, kind, &items, target_name);
    let id = s.queue.push(label);
    s.transfers.insert(
        id,
        TransferJob {
            kind,
            source_id: source.0,
            target_id: target.0,
            source: Some(source.1),
            target: Some(target.1),
            items,
            target_prefix: target_prefix.to_string(),
            plan: None,
            cancel: Arc::new(AtomicBool::new(false)),
            auto,
            action,
            paused: false,
            before: crate::suspend::Before::default(),
        },
    );
    s.toasts.report(action, notice);
    pump_queue(info, app, s);
}

/// A transfer of user action `action` ended `how`: the action's notice says so once its
/// last transfer ended.
fn action_ended(s: &mut DriveState, action: u64, how: transfer_actions::Ended) {
    let change = s.actions.ended(action, how);
    s.toasts.apply(action, change);
}

/// Starts the next transfer when none runs: its plan first.
pub(crate) fn pump_queue(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(id) = s.queue.next_to_start() else {
        return;
    };
    let Some(job) = s.transfers.get(&id) else {
        s.queue.finish(id, Some(Text::key("azdrive-transfer-lost")));
        return;
    };
    let (Some(source), Some(target)) = (job.source.clone(), job.target.clone()) else {
        // Its drive was locked: it goes on when the drive is open again.
        s.queue.pause(id);
        return;
    };
    let plan_job = match &job.plan {
        // It ran before and was paused: what is left of its plan.
        Some(plan) => Job::WhatIsLeft {
            id,
            plan: plan.clone(),
            before: job.before.clone(),
            target,
        },
        None => Job::Plan {
            id,
            source,
            items: job.items.clone(),
            target,
            target_prefix: job.target_prefix.clone(),
            kind: job.kind,
            copy: t("azdrive-copy-word"),
        },
    };
    s.queue.start(id, now_ms());
    spawn(info, app, s, plan_job);
}

/// Whether transfer `id` was cancelled (or told to stop and not stopped yet).
fn is_cancelled(s: &DriveState, id: u64) -> bool {
    s.queue.is_cancelled(id)
}

/// A transfer's plan is back: ask about the conflicts, or run it.
pub(crate) fn transfer_planned(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    id: u64,
    result: Result<Plan, DriveError>,
) {
    if s.transfers.get(&id).is_some_and(|job| job.paused) && !is_cancelled(s, id) {
        // Its drive was locked while it was planned: it is planned again after Unlock.
        crate::suspend::paused(info, app, s, id);
        return;
    }
    if is_cancelled(s, id) {
        // Told to stop while it was planned: no thread runs for it any more.
        transfer_stopped(s, id);
        pump_queue(info, app, s);
        return;
    }
    let mut plan = match result {
        Ok(plan) => plan,
        Err(e) if s.transfers.get(&id).is_some_and(|job| job.before.done > 0) => {
            // The rest of a paused transfer: the target did not answer. It ends as a run that failed,
            // with what its runs before did.
            let name = s
                .transfers
                .get(&id)
                .and_then(|job| job.items.first())
                .map(|item| item.key.trim_end_matches('/').to_string())
                .unwrap_or_default();
            let failed = TransferReport {
                failed: vec![(name, drive_error_text(&e))],
                ..TransferReport::default()
            };
            transfer_ran(info, app, s, id, failed);
            return;
        }
        Err(e) => {
            let job = s.transfers.remove(&id);
            let why = drive_error_text(&e);
            s.queue.finish(id, Some(why.clone()));
            println!("AZDRIVE_TRANSFER {id} failed 0");
            s.error(Text::key("azdrive-transfer-cannot-start").then(" ").then(why));
            if let Some(job) = job {
                action_ended(s, job.action, transfer_actions::Ended::Failed);
            }
            pump_queue(info, app, s);
            return;
        }
    };
    let Some(job) = s.transfers.get_mut(&id) else {
        return;
    };
    if let Some(choice) = job.auto {
        for i in plan.conflicts() {
            plan.choose(i, choice);
        }
    }
    println!(
        "AZDRIVE_TRANSFER {id} planned {}",
        plan.files.len() + plan.moves.len()
    );
    let empty = plan.is_empty();
    let conflicts = plan.unresolved_count();
    job.plan = Some(plan);
    if empty && job.before.done > 0 {
        // All of it had landed before it was paused.
        transfer_ran(info, app, s, id, TransferReport::default());
    } else if empty {
        let action = job.action;
        s.transfers.remove(&id);
        s.queue.finish(id, None);
        println!("AZDRIVE_TRANSFER {id} done 0");
        action_ended(s, action, transfer_actions::Ended::NothingToDo);
        pump_queue(info, app, s);
    } else if conflicts > 0 {
        println!("AZDRIVE_TRANSFER {id} conflict {conflicts}");
        s.popups_opened += 1;
        // Never in place of the dialog the user is in (a form, a question): after it.
        s.popup.open_when_free(Popup::Conflict {
            id,
            apply_all: false,
        });
    } else {
        run_planned(info, app, s, id);
    }
}

/// Runs transfer `id`'s (decided) plan on a thread.
fn run_planned(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, id: u64) {
    let Some(job) = s.transfers.get(&id) else {
        return;
    };
    let Some(plan) = job.plan.clone() else {
        return;
    };
    let (Some(source), Some(target)) = (job.source.clone(), job.target.clone()) else {
        s.queue.pause(id);
        return;
    };
    let run = Job::Run {
        id,
        plan,
        source,
        target,
        kind: job.kind,
        cancel: job.cancel.clone(),
    };
    spawn(info, app, s, run);
}

/// The conflict dialog's answer for the next conflict (or all of them).
pub(crate) fn resolve_conflict(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    choice: ConflictChoice,
) {
    let Some(Popup::Conflict { id, apply_all }) = s.popup.take() else {
        return;
    };
    let mut done = true;
    if let Some(plan) = s.transfers.get_mut(&id).and_then(|job| job.plan.as_mut()) {
        if apply_all {
            while let Some(i) = plan.unresolved() {
                plan.choose(i, choice);
            }
        } else if let Some(i) = plan.unresolved() {
            plan.choose(i, choice);
        }
        done = plan.unresolved().is_none();
    }
    if done {
        run_planned(info, app, s, id);
    } else {
        s.popup.open(Popup::Conflict { id, apply_all });
    }
}

/// Cancel: a waiting transfer never starts, a running one stops at the next chunk of the file it
/// is copying (a stop is looked for inside a file, not between two), one waiting for a conflict
/// answer ends now.
pub(crate) fn cancel_transfer(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, id: u64) {
    if let Some(job) = s.transfers.get(&id) {
        job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let asking = s.popup.drop_conflict(id);
    let waiting = s
        .queue
        .jobs()
        .iter()
        .any(|j| {
            j.id == id && matches!(j.state, fileops::JobState::Waiting | fileops::JobState::Paused)
        });
    s.queue.cancel(id);
    if asking || waiting {
        // No thread runs for it (it waits, or waits for the answer of a conflict): it is
        // cancelled now.
        if s.transfers.get(&id).is_some_and(|job| job.before.done > 0) {
            // What it did before it was paused is told, listed and undone as after any Cancel.
            let stopped = TransferReport {
                cancelled: true,
                ..TransferReport::default()
            };
            transfer_ran(info, app, s, id, stopped);
        } else {
            transfer_stopped(s, id);
            pump_queue(info, app, s);
        }
        // A close that waited for it alone goes on: no job's answer comes to do it.
        crate::closing::after_job(info, s);
    }
}

/// Transfer `id` is cancelled and no thread runs for it (any more): it leaves the queue, and its
/// action's notice says so instead of "Copying …".
pub(crate) fn transfer_stopped(s: &mut DriveState, id: u64) {
    s.queue.stopped(id);
    let job = s.transfers.remove(&id);
    println!("AZDRIVE_TRANSFER {id} cancelled 0");
    if let Some(job) = job {
        action_ended(s, job.action, transfer_actions::Ended::Cancelled);
    }
}

/// The programs among `unmarked`: the system starts them without a question, because their disk (a USB stick with FAT) could not store that they
/// came from a drive. For a photo that makes no difference, and nothing is said.
pub(crate) fn unmarked_text(unmarked: &[String]) -> Option<Phrase> {
    let names = unmarked.iter().map(|key| key::last_segment(key));
    let programs: Vec<&str> = names.filter(|name| browse::extension_of(name).is_some() && !browse::is_document(name)).collect();
    let first = programs.first()?;
    Some(Phrase::new("azdrive-transfer-unmarked").arg("count", programs.len()).arg("name", *first))
}

/// A transfer ended: say how, refresh what changed, select what arrived,
/// remember a move for Ctrl+Z, start the next one.
pub(crate) fn transfer_ran(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    id: u64,
    report: TransferReport,
) {
    if report.cancelled && !is_cancelled(s, id) {
        if let Some(job) = s.transfers.get_mut(&id).filter(|job| job.paused) {
            // Stopped because its drive was locked, not by the user: the rest waits for Unlock.
            job.before.add(report);
            crate::suspend::paused(info, app, s, id);
            return;
        }
    }
    let job = s.transfers.remove(&id);
    let report = match &job {
        Some(job) => job.before.clone().with(report),
        None => report,
    };
    // Through a synced folder: a pass takes it to the drive.
    if let Some(job) = &job {
        let (source_id, target_id) = (job.source_id.clone(), job.target_id.clone());
        crate::sync_jobs::transfer_done(info, app, s, &source_id, &target_id);
    }
    let failed = report.failed.first().map(|(what, why)| {
        Text::from(
            Phrase::new("azdrive-transfer-failed")
                .arg("count", report.failed.len())
                .arg("name", key::last_segment(what)),
        )
        .then(" ")
        .then(why.clone())
    });
    if report.cancelled {
        // Its thread stopped because it was told to: only now is it cancelled, and the next
        // transfer may start.
        s.queue.stopped(id);
    } else {
        s.queue.finish(id, failed.clone());
    }
    let state = if report.cancelled {
        "cancelled"
    } else if failed.is_some() {
        "failed"
    } else {
        "done"
    };
    println!("AZDRIVE_TRANSFER {id} {state} {}", report.done);
    #[cfg(feature = "encryption")]
    if let Some(job) = &job {
        for line in crate::encryption::pack_reads_lines(&job.source_id, &job.target_id) {
            println!("{line}");
        }
    }
    // The picker's fetch of a cloud object: its end answers the request.
    if job
        .as_ref()
        .is_some_and(|j| j.target_id == crate::picker::COPY_TARGET)
    {
        crate::picker::copy_finished(info, s, state == "done");
    }
    if let (Some(text), false) = (&failed, report.cancelled) {
        s.error(text.clone());
    }
    // The folders a move left because something is still in them (a file it could not move, one
    // made there since): the user is told, not left to find them (X-DELTA-AZDRIVE-FILES-34).
    if let (Some(first), false) = (report.left.first(), report.cancelled) {
        s.info(
            Phrase::new("azdrive-transfer-left")
                .arg("count", report.left.len())
                .arg("name", key::last_segment(first.trim_end_matches('/'))),
        );
    }
    if !report.without_settings.is_empty() && !report.cancelled {
        s.info(Phrase::new("azdrive-transfer-git-settings"));
    }
    if let Some(text) = unmarked_text(&report.unmarked) {
        s.info(text);
    }
    if let Some(job) = &job {
        action_ended(
            s,
            job.action,
            transfer_actions::Ended::Ran {
                done: report.done,
                skipped: report.skipped,
                cancelled: report.cancelled,
                failed: failed.is_some() && !report.cancelled,
            },
        );
    }
    if let Some(job) = job {
        crate::changed(info, app, s, &job.target_id, &job.target_prefix);
        if job.kind.removes_source() {
            let mut parents: Vec<String> = job
                .items
                .iter()
                .map(|item| fileops::parent_of(&item.key))
                .collect();
            parents.dedup();
            for parent in parents {
                crate::changed(info, app, s, &job.source_id, &parent);
            }
        }
        if let Some(plan) = &job.plan {
            if crate::showing(s, &job.target_id, &job.target_prefix) {
                s.selection.set(plan.tops.clone());
            }
            // Ctrl+Z puts back the renames that happened - not the ones that failed (it stopped
            // at the first of those and restored nothing: AZ-U17).
            if job.kind == TransferKind::Move
                && plan.same_drive
                && !report.moved.is_empty()
                && plan.files.is_empty()
            {
                s.undo.push(UndoOp::Move {
                    drive: job.source_id.clone(),
                    pairs: report
                        .moved
                        .iter()
                        .map(|(from, to)| (to.clone(), from.clone()))
                        .collect(),
                });
            }
        }
    }
    if s.queue.is_idle() && s.queue.failed().is_empty() {
        s.queue.clear_finished();
    }
    pump_queue(info, app, s);
    // The progress dialog that opened by itself closes by itself once nothing runs or waits.
    if matches!(s.popup.as_ref(), Some(Popup::Transfers { auto: true })) && s.queue.is_idle() {
        s.popup.close();
    }
}

/// Move to / Copy to: Quick access's pins, the drives, "Choose location".
fn destination_menu(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    kind: TransferKind,
) {
    let items = destination_items(app, s, kind);
    open_menu_below(info, items);
}

/// The folders Move to / Copy to offer first: the ones visited last (Explorer's list), then the
/// pinned ones not among them - never the open folder (an item moved to where it is stays).
pub(crate) fn destination_places(s: &DriveState) -> Vec<(Place, String)> {
    /// Folders the list offers before the drives.
    const MAX: usize = 10;
    let mut places: Vec<(Place, String)> = Vec::new();
    let recent = s.recent.iter().map(|p| (p.clone(), s.place_title(p)));
    let pinned = s
        .settings
        .pinned
        .iter()
        .map(|pin| (Place::folder(&pin.drive, &pin.prefix), pin.name.clone()));
    for (place, name) in recent.chain(pinned) {
        if !matches!(place, Place::Folder { .. })
            || place == s.place
            || places.iter().any(|(p, _)| *p == place)
        {
            continue;
        }
        places.push((place, name));
        if places.len() == MAX {
            break;
        }
    }
    places
}

/// The entries of Move to / Copy to: the recent and pinned folders, the drives, and "Choose
/// location..." (the system's folder dialog).
fn destination_items(app: &RefAny, s: &DriveState, kind: TransferKind) -> Vec<MenuItem> {
    let wrap = |place: Place| match kind {
        TransferKind::Move => Action::MoveTo(place),
        _ => Action::CopyTo(place),
    };
    let mut items: Vec<MenuItem> = destination_places(s)
        .into_iter()
        .map(|(place, name)| menu_item(app, &name, wrap(place), false))
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::Separator);
    }
    for slot in &s.slots {
        items.push(menu_item(
            app,
            slot.label(),
            wrap(Place::folder(&slot.entry.id, "")),
            false,
        ));
    }
    items.push(MenuItem::Separator);
    items.push(menu_item(
        app,
        "azdrive-menu-choose-location",
        Action::ChooseLocation(kind),
        false,
    ));
    items
}

/// The selected items into the folder `place`.
pub(crate) fn transfer_selection_to(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    kind: TransferKind,
    place: Place,
) {
    let Place::Folder { drive, prefix } = place else {
        s.warn(Text::key("azdrive-choose-a-folder"));
        return;
    };
    let Some(source_id) = s.current_drive_id() else {
        return;
    };
    let items = s.selected_items();
    enqueue_transfer(info, app, s, kind, &source_id, items, &drive, &prefix, None);
}

/// The items dragged in the window, dropped on the folder `target_prefix`
/// of the open drive (Ctrl copies, else a move).
pub(crate) fn drop_on_folder(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    target_prefix: &str,
    copy: bool,
) {
    let Some(target_id) = s.current_drive_id() else {
        return;
    };
    drop_on_place(info, app, s, Place::folder(&target_id, target_prefix), copy);
}

/// The items dragged in the window, dropped on the folder `place` (any
/// drive; a folder of the navigation pane): within one drive a move (Ctrl
/// copies), across drives a copy.
pub(crate) fn drop_on_place(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    place: Place,
    copy: bool,
) {
    let Some((source_id, items)) = s.dragging.take() else {
        return;
    };
    let Place::Folder {
        drive: target_id,
        prefix: target_prefix,
    } = place
    else {
        s.warn(Text::key("azdrive-drop-on-folder"));
        return;
    };
    // A folder never lands on itself, and an item dropped into the folder it is in stays
    // there (Explorer does nothing: a drag let go over its own folder's view).
    let items: Vec<SourceItem> = items
        .into_iter()
        .filter(|item| {
            !(source_id == target_id
                && (item.key == target_prefix || key::parent_prefix(&item.key) == target_prefix))
        })
        .collect();
    if items.is_empty() {
        return;
    }
    let kind = if copy || source_id != target_id {
        TransferKind::Copy
    } else {
        TransferKind::Move
    };
    enqueue_transfer(info, app, s, kind, &source_id, items, &target_id, &target_prefix, None);
}

// ==== Upload and download ====

/// Uploads files and folders of this computer into the open folder: one
/// transfer per folder they sit in (a `LocalDrive` on it is the source).
pub(crate) fn upload_paths(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    paths: Vec<PathBuf>,
) {
    let Some(target_id) = s.current_drive_id() else {
        s.warn(Text::key("azdrive-upload-open-folder"));
        return;
    };
    let Some(target) = open_current(s) else {
        return;
    };
    let target_prefix = s.prefix().to_string();
    let target_name = s.place_name();
    let mut groups: Vec<(PathBuf, Vec<SourceItem>)> = Vec::new();
    for path in paths {
        let Some(parent) = path.parent().map(PathBuf::from) else {
            continue;
        };
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if let Err(why) = fileops::check_name(&name) {
            s.error(
                Phrase::new("azdrive-cannot-upload")
                    .arg("name", name.as_str())
                    .then(" ")
                    .then(why),
            );
            continue;
        }
        let is_folder = path.is_dir();
        let item = SourceItem {
            key: if is_folder { format!("{name}/") } else { name },
            is_folder,
            size: std::fs::metadata(&path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len()),
        };
        match groups.iter_mut().find(|(p, _)| *p == parent) {
            Some((_, items)) => items.push(item),
            None => groups.push((parent, vec![item])),
        }
    }
    // One action, however many folders the files come from: one notice for all of them.
    let action = s.actions.begin();
    for (parent, items) in groups {
        // An OS folder, not the data tree: no `.azlin/` bookkeeping there.
        let source: Arc<dyn Drive> = Arc::new(s.folder_drive(parent.clone()));
        enqueue_with(
            info,
            app,
            s,
            action,
            TransferKind::Upload,
            (format!("os:{}", parent.display()), source),
            items,
            (target_id.clone(), target.clone()),
            &target_prefix,
            &target_name,
            None,
        );
    }
}

/// The OS's file dialog picked files to upload.
extern "C" fn on_upload_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenMultiResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let paths: Vec<PathBuf> = picked
        .paths
        .as_slice()
        .iter()
        .map(|p| PathBuf::from(p.inner.as_str()))
        .collect();
    if paths.is_empty() {
        return Update::DoNothing; // cancelled
    }
    with_state(&mut data, &mut info, |info, app, s| {
        upload_paths(info, app, s, paths)
    })
}

/// Files dropped from the OS onto the window: uploaded into the open folder.
pub(crate) extern "C" fn on_dropped_file(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let paths: Vec<PathBuf> = info
        .get_dropped_files()
        .as_slice()
        .iter()
        .map(|p| PathBuf::from(p.as_str()))
        .collect();
    if paths.is_empty() {
        return Update::DoNothing;
    }
    with_state(&mut data, &mut info, |info, app, s| {
        upload_paths(info, app, s, paths)
    })
}

/// Download: the selected items into the Downloads folder (a taken name
/// keeps both, as a browser does).
fn download_selected(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(source_id) = s.current_drive_id() else {
        return;
    };
    let Some(source) = open_current(s) else {
        return;
    };
    let items = s.selected_items();
    let folder = s.downloads.clone();
    let target: Arc<dyn Drive> = Arc::new(s.folder_drive(folder.clone()));
    let action = s.actions.begin();
    enqueue_with(
        info,
        app,
        s,
        action,
        TransferKind::Download,
        (source_id, source),
        items,
        (String::from("os:downloads"), target),
        "",
        &folder.display().to_string(),
        Some(ConflictChoice::KeepBoth),
    );
}

// ==== Delete, rename, new, undo ====

/// Delete: into the trash folder on a local drive (Ctrl+Z brings it back);
/// for good on a cloud drive, in the trash itself and with Shift+Delete -
/// after a question unless the user turned it off (a cloud drive always asks).
fn delete_selected(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, permanent: bool) {
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let items = s.selected_items();
    if items.is_empty() {
        return;
    }
    // A synced file in the cloud only (or a plain synced drive's file, shown from its sync
    // index) is deleted through the sync, after a question.
    let items = crate::sync_jobs::delete_through_sync(s, &drive_id, items);
    if items.is_empty() {
        return;
    }
    let local = s.is_local_drive(&drive_id);
    let way = fileops::delete_way(&items, local, permanent, s.settings.confirm_delete);
    if way == fileops::DeleteWay::ToTrash {
        s.trash_serial += 1;
        let stamp = fileops::trash_stamp(now_secs(), s.trash_serial);
        let Some(drive) = open_current(s) else {
            return;
        };
        s.info(Phrase::new("azdrive-moving-to-trash").arg("count", items.len()));
        spawn(
            info,
            app,
            s,
            Job::Delete {
                drive,
                drive_id,
                items,
                stamp: Some(stamp),
            },
        );
        return;
    }
    if way == fileops::DeleteWay::Ask {
        s.popups_opened += 1;
        s.popup.open(Popup::ConfirmDelete { drive_id, items });
        return;
    }
    delete_for_good(info, app, s, drive_id, items);
}

/// The delete dialog said yes.
pub(crate) fn confirm_delete(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(Popup::ConfirmDelete { drive_id, items }) = s.popup.take() else {
        return;
    };
    delete_for_good(info, app, s, drive_id, items);
}

/// Whether a delete from a drive in `state` can be taken back by "Restore as of…": by the policy
/// the restore itself asks ([`RestoreKind::Files`], an encrypted Azlin drive, whose repository has
/// the history). `None`: a drive without an encryption seam, and any state the restore would not
/// restore from - there the delete is for good as far as AzDrive can tell.
#[cfg(feature = "encryption")]
pub(crate) fn history_kept(state: Option<azul_storage::trust::EncState>) -> bool {
    state.is_some_and(|state| state.restore_kind() == azul_storage::trust::RestoreKind::Files)
}

/// Whether what is deleted from drive `drive_id` is kept for [`crate::restore::RESTORE_DAYS`]
/// days (AZ-U12: the question said "This cannot be undone" for those drives too, and the message
/// after it "for good").
pub(crate) fn keeps_history(s: &DriveState, drive_id: &str) -> bool {
    #[cfg(feature = "encryption")]
    {
        let state = s
            .slot_index(drive_id)
            .and_then(|index| s.slots[index].auto.as_ref())
            .map(|auto| auto.state());
        history_kept(state)
    }
    #[cfg(not(feature = "encryption"))]
    {
        let _ = (s, drive_id);
        false
    }
}

fn delete_for_good(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: String,
    items: Vec<SourceItem>,
) {
    let Some(drive) = open_drive(s, &drive_id) else {
        return;
    };
    s.info(Phrase::new("azdrive-deleting").arg("count", items.len()));
    spawn(
        info,
        app,
        s,
        Job::Delete {
            drive,
            drive_id,
            items,
            stamp: None,
        },
    );
}

/// F2: the selected item's name becomes a text field (the extension stays
/// out of it while extensions are hidden).
fn start_rename(s: &mut DriveState) {
    let Some(entry) = s.single_selected().cloned() else {
        return;
    };
    println!("AZDRIVE_RENAMING {}", entry.key);
    s.renaming = Some(Renaming {
        text: entry.display_name(s.settings.show_extensions),
        key: entry.key,
    });
}

/// Enter (or a click elsewhere) in the rename field: the new name.
pub(crate) fn commit_rename(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(renaming) = s.renaming.take() else {
        return;
    };
    let Some(entry) = s.entry(&renaming.key).cloned() else {
        return;
    };
    let name = match fileops::typed_name(
        &entry.name,
        entry.is_folder,
        &renaming.text,
        s.settings.show_extensions,
    ) {
        Ok(name) => name,
        Err(why) => {
            s.error(why);
            s.renaming = Some(renaming);
            return;
        }
    };
    if name == entry.name {
        return;
    }
    let parent = fileops::parent_of(&entry.key);
    // The open folder's rows know its names; a search's result in another folder leaves the
    // clash to the drive, which never renames over what is there.
    if parent == s.prefix()
        && s
            .entries
            .iter()
            .any(|e| e.key != entry.key && e.name.eq_ignore_ascii_case(&name))
    {
        s.error(Phrase::new("azdrive-name-taken").arg("name", name.as_str()));
        s.renaming = Some(renaming);
        return;
    }
    let to = if entry.is_folder {
        format!("{parent}{name}/")
    } else {
        format!("{parent}{name}")
    };
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    // A plain synced drive's own listing shows its sync index's names: renamed in the synced
    // folder, then on the drive by the next pass.
    if crate::sync_jobs::rename_if_synced(info, app, s, &drive_id, &entry.key, &to) {
        return;
    }
    let Some(drive) = open_current(s) else {
        return;
    };
    spawn(
        info,
        app,
        s,
        Job::Rename {
            drive,
            drive_id,
            from: entry.key,
            to,
        },
    );
}

/// New folder / New item: the first free name, then rename it in place.
fn new_item(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, base: &str, folder: bool) {
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let taken: Vec<String> = s.entries.iter().map(|e| e.name.to_lowercase()).collect();
    let name = fileops::new_name(base, &|n: &str| taken.contains(&n.to_lowercase()));
    let key = format!("{}{name}{}", s.prefix(), if folder { "/" } else { "" });
    let Some(drive) = open_current(s) else {
        return;
    };
    spawn(info, app, s, Job::Create { drive, drive_id, key });
}

/// Ctrl+Z: the last rename, delete into the trash, move or new item, back.
fn undo(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(op) = s.undo.pop() else {
        return;
    };
    let (drive_id, pairs, remove, trashed) = match op.clone() {
        UndoOp::Rename { drive, from, to } => (drive, vec![(to, from)], None, false),
        UndoOp::Trash { drive, gone } => (drive, gone, None, true),
        UndoOp::Move { drive, pairs } => (drive, pairs, None, false),
        UndoOp::Create { drive, key } => (drive, Vec::new(), Some(key), false),
    };
    let Some(drive) = open_drive(s, &drive_id) else {
        return;
    };
    s.info(op.label().then("…"));
    spawn(
        info,
        app,
        s,
        Job::Undo {
            drive,
            pairs,
            remove,
            trashed,
        },
    );
}

/// Whether the selection is items of the trash of a drive on this computer (`.azdrive-trash/`):
/// what "Restore" can put back.
pub(crate) fn selection_in_trash(s: &DriveState) -> bool {
    let local = s
        .current_drive()
        .is_some_and(|index| s.slots[index].is_local());
    let keys = s.selection.keys();
    local && !keys.is_empty() && keys.iter().all(|key| fileops::is_in_trash(key))
}

/// The trash of the open drive as a place, when the drive is on this computer, has one, and it
/// is not what is open already.
fn trash_place(s: &DriveState) -> Option<Place> {
    let index = s.current_drive()?;
    let root = s.local_root(index)?;
    if !root
        .join(fileops::TRASH_FOLDER.trim_end_matches('/'))
        .is_dir()
    {
        return None;
    }
    let drive_id = s.slots[index].entry.id.clone();
    (!fileops::is_in_trash(s.prefix())).then(|| Place::folder(&drive_id, fileops::TRASH_FOLDER))
}

/// "Restore" on items in the trash: each goes back where it was deleted from (a delete's own
/// folder: everything it holds), none over a name taken since - that one stays in the trash and
/// the notice says so (AZ-U12: after a restart the Ctrl+Z history is gone, and the trash had no
/// way back but moving files out of a hidden folder by hand).
fn restore_from_trash(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let keys = s.selection.keys();
    let Some(drive) = open_current(s) else {
        return;
    };
    s.info(Phrase::new("azdrive-restoring-from-trash").arg("count", keys.len()));
    spawn(
        info,
        app,
        s,
        Job::RestoreTrash {
            drive,
            drive_id,
            keys,
        },
    );
}

// ==== Properties, preview, metadata ====

/// Alt+Enter / Properties: the selected items, the open folder or the
/// selected drive.
fn show_properties(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    match &s.place {
        Place::ThisPc => match s.selected_drive {
            Some(index) => open_properties(info, app, s, Vec::new(), Some(index)),
            None => s.warn(Text::key("azdrive-properties-select-drive")),
        },
        Place::QuickAccess => s.info(Text::key("azdrive-properties-open-pin")),
        Place::Folder { prefix, .. } => {
            let mut items: Vec<browse::Entry> =
                s.selected_entries().into_iter().cloned().collect();
            if items.is_empty() {
                let index = s.current_drive();
                if prefix.is_empty() {
                    if let Some(index) = index {
                        open_properties(info, app, s, Vec::new(), Some(index));
                    }
                    return;
                }
                items.push(browse::Entry {
                    key: prefix.clone(),
                    name: key::last_segment(prefix).to_string(),
                    is_folder: true,
                    size: None,
                    modified: None,
                    etag: None,
                    known: false,
                });
            }
            open_properties(info, app, s, items, None);
        }
    }
}

/// Opens the Properties dialog and asks for what it needs: a folder's
/// size (one recursive listing), a file's metadata (one HEAD).
pub(crate) fn open_properties(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    items: Vec<browse::Entry>,
    drive: Option<usize>,
) {
    s.popups_opened += 1;
    let serial = s.popups_opened;
    s.popup.open(Popup::Properties(PropertiesState {
        items: items.clone(),
        drive,
        tab: 0,
        size: None,
        serial,
        metadata: None,
    }));
    println!("AZDRIVE_DONE properties {}", items.len());
    match items.as_slice() {
        [one] if one.is_folder => {
            if let Some(drive) = open_current(s) {
                spawn(
                    info,
                    app,
                    s,
                    Job::Measure {
                        drive,
                        prefix: one.key.clone(),
                        serial,
                    },
                );
            }
        }
        [one] => {
            if let Some(drive) = open_current(s) {
                spawn(
                    info,
                    app,
                    s,
                    Job::Metadata {
                        drive,
                        key: one.key.clone(),
                    },
                );
            }
        }
        _ => {}
    }
}

/// The selection changed: the preview pane's file (fetched on a thread),
/// and the details pane's metadata of a cloud file.
pub(crate) fn request_preview(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    website_folder::see_selected(info, app, s);
    ui_preview::come_and_go(info, app, s);
    load_preview(info, app, s);
}

/// What the pane shows of its item is fetched.
pub(crate) fn load_preview(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(entry) = s.preview_subject().cloned() else {
        s.clear_preview();
        return;
    };
    if s.preview.as_ref().map(|p| p.key.as_str()) != Some(entry.key.as_str()) {
        // Another file: the last one's sound stops.
        s.audio = None;
    }
    let local = s
        .current_drive_id()
        .is_some_and(|id| s.is_local_drive(&id));
    let details = s.settings.pane_shows == PaneShows::Details && s.settings.pane_when != PaneWhen::Off;
    if details && entry.is_folder && local {
        // The details pane says how many items the folder holds: one cheap count.
        if let Some(index) = s.current_drive() {
            crate::request_counts(info, app, s, index, vec![entry.key.clone()]);
        }
    }
    if details && !entry.is_folder && !local && !s.metadata.contains_key(&entry.key) {
        if let Some(drive) = open_current(s) {
            spawn(
                info,
                app,
                s,
                Job::Metadata {
                    drive,
                    key: entry.key.clone(),
                },
            );
        }
    }
    // Quick Look shows the preview too, with the preview pane closed.
    if !ui_preview::loads(s) && !s.quick_look {
        return;
    }
    if s.preview.as_ref().is_some_and(|p| p.key == entry.key) {
        return;
    }
    if entry.is_folder {
        s.preview = Some(PreviewState {
            key: entry.key.clone(),
            content: Some(PreviewContent::Message(Text::key("azdrive-preview-folder"))),
        });
        return;
    }
    if let Some(why) = ui_preview::not_shown(s, &entry) {
        println!("AZDRIVE_PREVIEW {} {}", why.word(), entry.key);
        s.preview = Some(PreviewState {
            key: entry.key.clone(),
            content: Some(PreviewContent::Message(Text::key(why.key()))),
        });
        return;
    }
    let kind = preview::preview_kind(&entry.name);
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let Some(drive) = open_current(s) else {
        return;
    };
    s.preview = Some(PreviewState {
        key: entry.key.clone(),
        content: None,
    });
    let copies = azul_storage::scratch::Scratch::open_copies_of(&drive_id);
    spawn(
        info,
        app,
        s,
        Job::Preview {
            drive,
            key: entry.key,
            size: entry.size,
            kind,
            copies,
        },
    );
}

// ==== Share ====

/// The words on the button for [`Action::Share`] on the open drive: on an encrypted drive it opens a dialog (`links`), on every
/// other drive the link is in the clipboard at once.
pub(crate) fn share_words(s: &DriveState) -> &'static str {
    if s.current_drive().is_some_and(|at| crate::names_from_drive_index(&s.slots[at])) {
        "azdrive-sheet-share"
    } else {
        "azdrive-ribbon-copy-link"
    }
}

/// Share > Copy link: on a cloud drive a link to each selected file that anyone holding it can
/// download for seven days - an S3 presigned URL, signed here with the drive's keys (nothing is
/// sent); a folder has no such link, its address goes along. On a drive on this computer, the
/// items' paths.
fn share_link(info: &mut CallbackInfo, s: &mut DriveState) {
    /// How long a copied link lets anyone download its file (S3's longest).
    const LINK_SECS: u64 = 7 * 24 * 3600;
    let Some(index) = s.current_drive() else {
        return;
    };
    let Some(config) = s.slots[index].entry.s3_config() else {
        copy_path(info, s);
        s.copying.asked(Copied::Info(Text::key("azdrive-link-local")));
        return;
    };
    let Some(credentials) = s.slots[index].credentials() else {
        s.error(Text::key("azdrive-link-no-keys"));
        return;
    };
    let drive = match S3Drive::new(
        config,
        credentials,
        Box::new(AzulTransport::foreign(crate::USER_AGENT)),
    ) {
        Ok(drive) => drive,
        Err(e) => {
            s.error(Text::key("azdrive-link-failed").then(" ").then(drive_error_text(&e)));
            return;
        }
    };
    let drive_id = s.slots[index].entry.id.clone();
    let made: Result<(Vec<String>, usize), Text> = {
        let mut links = Vec::new();
        let mut files = 0;
        let mut failed = None;
        for entry in s.selected_entries() {
            if entry.is_folder {
                links.push(item_location(s, &drive_id, &entry.key));
                continue;
            }
            match drive.presigned_get_url(&entry.key, LINK_SECS) {
                Ok(url) => {
                    links.push(url);
                    files += 1;
                }
                Err(e) => {
                    failed = Some(
                        Phrase::new("azdrive-link-failed-for")
                            .arg("name", entry.name.as_str())
                            .then(" ")
                            .then(drive_error_text(&e)),
                    );
                    break;
                }
            }
        }
        match failed {
            Some(why) => Err(why),
            None => Ok((links, files)),
        }
    };
    let (links, files) = match made {
        Ok(made) => made,
        Err(why) => {
            s.error(why);
            return;
        }
    };
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(links.join("\n")),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
    println!("AZDRIVE_DONE link {files}");
    // A folder has no download link (S3 signs one object per link), so its address went along.
    let said = match files {
        0 => Phrase::new("azdrive-link-folder"),
        n => Phrase::new("azdrive-links-copied").arg("count", n),
    };
    s.copying.asked(Copied::Info(said.into()));
}

/// Email: a new message in the mail app with the items' addresses.
fn email_selected(s: &mut DriveState) {
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let entries: Vec<browse::Entry> = s.selected_entries().into_iter().cloned().collect();
    let subject = entries
        .iter()
        .map(|e| e.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    let body = entries
        .iter()
        .map(|e| item_location(s, &drive_id, &e.key))
        .collect::<Vec<_>>()
        .join("\n");
    let url = format!(
        "mailto:?subject={}&body={}",
        azul_storage::sigv4::uri_encode(&subject, true),
        azul_storage::sigv4::uri_encode(&body, true)
    );
    match azul_appkit::files::open_link(&url) {
        Ok(()) => s.info(Text::key("azdrive-email-opened")),
        Err(_) => s.error(Text::key("azdrive-email-no-app")),
    }
}

/// Zip: the selected items packed into one zip file in the open folder.
fn zip_selected(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    /// Bigger selections are not packed in memory.
    const MAX_ZIP_BYTES: u64 = 256 * 1024 * 1024;
    let items = s.selected_items();
    let known: u64 = items.iter().filter_map(|i| i.size).sum();
    if known > MAX_ZIP_BYTES {
        s.error(Text::key("azdrive-zip-too-big"));
        return;
    }
    let base = match items.as_slice() {
        [one] => {
            let name = key::last_segment(&one.key);
            let stem = if one.is_folder {
                name
            } else {
                fileops::split_extension(name).0
            };
            format!("{stem}.zip")
        }
        _ => format!("{}.zip", s.place_name()),
    };
    let taken: Vec<String> = s.entries.iter().map(|e| e.name.to_lowercase()).collect();
    let name = fileops::new_name(&base, &|n: &str| taken.contains(&n.to_lowercase()));
    let zip_key = format!("{}{name}", s.prefix());
    let Some(drive) = open_current(s) else {
        return;
    };
    s.info(Phrase::new("azdrive-compressing").arg("count", items.len()));
    spawn(
        info,
        app,
        s,
        Job::Zip {
            drive,
            items,
            zip_key,
        },
    );
}

/// The folder "Package as website" and `/deploy` make a page of and the root of its drive: the selected folder when one folder is
/// selected, else the open folder. Not on a drive that is not a folder of this computer (the packager reads files), not a whole
/// drive.
///
/// # Errors
///
/// The key of the words that say why not.
pub(crate) fn page_source(s: &DriveState) -> Result<(PathBuf, PathBuf), &'static str> {
    let index = s.current_drive().ok_or("azdrive-why-open-folder")?;
    let root = s.local_root(index).ok_or("azdrive-why-page-local")?;
    let selected = s.single_selected().filter(|entry| entry.is_folder && s.selection.len() == 1).map(|entry| entry.key.as_str());
    let prefix = page_deploy::source_prefix(selected, s.prefix())?;
    let folder = s.local_dir(index, &prefix).ok_or("azdrive-why-page-local")?;
    Ok((folder, root))
}

/// The selected item, for a menu that opens for it now. An item of a drive that is not on this computer has no path.
pub(crate) fn page_of_selection(s: &DriveState) -> PageOf {
    let item = || {
        let index = s.current_drive()?;
        let path = s.local_dir(index, &s.single_selected()?.key)?;
        Some(PageOf::Item { path, drive_root: s.local_root(index)? })
    };
    item().unwrap_or(PageOf::Shown)
}

/// The folder that `of` names, and the root of its drive.
///
/// # Errors
///
/// The key of the words that say why it is none.
pub(crate) fn page_folder(s: &DriveState, of: &PageOf) -> Result<(PathBuf, PathBuf), &'static str> {
    match of {
        PageOf::Shown => page_source(s),
        PageOf::Item { path, drive_root } if path.is_dir() => Ok((path.clone(), drive_root.clone())),
        PageOf::Item { .. } => Err("azdrive-why-page-gone"),
    }
}

/// Package as website and `/deploy`: the folder as one `.sdt` file for a proxy of azproxy. With `deploy` the file goes where the
/// proxy follows; else it stays next to the folder.
fn package_as_page(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, of: &PageOf, deploy: bool, args: &str) {
    let proxy = match page_deploy::words_of(args) {
        Ok(word) => word,
        Err(phrase) => {
            s.error(phrase);
            return;
        }
    };
    let (folder, drive_root) = match page_folder(s, of) {
        Ok(found) => found,
        Err(why) => {
            s.warn(Text::key(why));
            return;
        }
    };
    let Some(home) = page_deploy::azproxy_home() else {
        s.error(Text::key("azdrive-page-no-home"));
        return;
    };
    let drives: Vec<page_deploy::DriveFact> = s
        .slots
        .iter()
        .enumerate()
        .take(page_deploy::DRIVES_MAX)
        .map(|(index, slot)| page_deploy::fact(index, &slot.entry.name, &slot.entry.location, slot.is_encrypted_by_us()))
        .collect();
    let name = folder.file_name().map_or_else(String::new, |name| name.to_string_lossy().to_string());
    let ask = page_deploy::Ask { home, folder, drive_root, drives, deploy, proxy };
    // The plan reads the few small record files of azproxy; it is made here because the drive an upload goes into is opened here.
    let plan = match page_deploy::plan(&ask) {
        Ok(plan) => plan,
        Err(phrase) => {
            s.error(phrase);
            return;
        }
    };
    let upload = match plan.delivery {
        page_deploy::Delivery::Upload { index, .. } => match open_slot(s, index) {
            Some(drive) => Some(drive),
            None => return,
        },
        _ => None,
    };
    s.info(Phrase::new("azdrive-page-packaging").arg("name", name));
    spawn(info, app, s, Job::Page(PageJob::Package { plan: Box::new(plan), upload, now: now_secs() }));
}

/// Pin to Quick access (the selected folder, else the open one); a pinned
/// one is unpinned.
fn toggle_pin(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(drive) = s.current_drive_id() else {
        return;
    };
    let (prefix, name) = match s.single_selected() {
        Some(e) if e.is_folder => (e.key.clone(), e.name.clone()),
        _ => (s.prefix().to_string(), s.place_name()),
    };
    if s.settings.is_pinned(&drive, &prefix) {
        s.settings
            .pinned
            .retain(|p| !(p.drive == drive && p.prefix == prefix));
        s.info(Phrase::new("azdrive-unpinned").arg("name", name.as_str()));
    } else {
        s.settings.pinned.push(model::Pinned {
            drive,
            prefix,
            name: name.clone(),
        });
        s.success(Phrase::new("azdrive-pinned").arg("name", name.as_str()));
    }
    println!("AZDRIVE_DONE pinned {}", s.settings.pinned.len());
    save_settings(info, app, s);
}

// ==== View settings ====

pub(crate) fn set_layout(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    layout: ViewLayout,
) {
    s.settings.layout = layout;
    println!("AZDRIVE_LAYOUT {}", layout.name());
    request_view_work(info, app, s);
    save_settings(info, app, s);
}

/// Whether the view needs every item's size and date: a sort by Size or Date modified, a
/// grouping by them. A scan of a folder on this computer reads names and kinds only.
pub(crate) fn needs_all_stats(s: &DriveState) -> bool {
    listing::sort_needs_stats(s.settings.sort)
        || matches!(s.settings.group_by, GroupBy::Size | GroupBy::Modified)
}

/// What the rows in view are owed, on worker threads: the sizes and dates of the ones a scan
/// read only the names of, the item counts of the folders among them (the Size column of
/// Details, Content), the thumbnails of the pictures among them (the icon layouts). Nothing for
/// the rows out of view. Whether anything was asked for.
pub(crate) fn request_view_work(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) -> bool {
    let Some(index) = s.current_drive() else {
        return false;
    };
    let range = ui_view::items_in_view(s);
    let mut asked = false;
    if let Some(root) = s.local_root(index) {
        let (stat_keys, folder_keys) = {
            let shown = ui_view::shown_order(s);
            // A search's rows keep their own record of what was asked (a folder's row and a
            // result can share a key, each its own row).
            let asked_for = s
                .find
                .as_ref()
                .filter(|_| !s.search_popover)
                .map_or(&s.stats_asked, |f| &f.stats_asked);
            let stats =
                listing::stats_wanted(&shown, range.clone(), asked_for, listing::STAT_MAX);
            let folders: Vec<String> = listing::in_view(&shown, range.clone())
                .iter()
                .filter(|e| e.is_folder)
                .map(|e| e.key.clone())
                .collect();
            (stats, folders)
        };
        if !stat_keys.is_empty() {
            let popover = s.search_popover;
            match s.find.as_mut().filter(|_| !popover) {
                Some(find) => find.stats_asked.extend(stat_keys.iter().cloned()),
                None => s.stats_asked.extend(stat_keys.iter().cloned()),
            }
            let serial = s.list_serial;
            spawn(
                info,
                app,
                s,
                Job::Stat {
                    root,
                    keys: stat_keys,
                    serial,
                },
            );
            asked = true;
        }
        let counts_shown = matches!(s.view_layout(), ViewLayout::Details | ViewLayout::Content);
        if counts_shown && !folder_keys.is_empty() {
            crate::request_counts(info, app, s, index, folder_keys);
        }
    }
    request_thumbnails_in(info, app, s, range) || asked
}

/// A sort by Size or Date modified (a grouping by them) needs every item's size and date: the
/// ones not stat'ed yet are asked for, a job's worth at a time - each answer asks for the next,
/// and the rows are sorted again when the last one is in.
pub(crate) fn request_sort_stats(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(index) = s.current_drive() else {
        return;
    };
    let Some(root) = s.local_root(index) else {
        return;
    };
    let keys = listing::unknown_keys(&s.entries, &s.stats_asked, listing::STAT_MAX);
    if keys.is_empty() {
        return;
    }
    s.stats_asked.extend(keys.iter().cloned());
    let serial = s.list_serial;
    spawn(info, app, s, Job::Stat { root, keys, serial });
}

/// The layouts show pictures as thumbnails (`ViewLayout::shows_thumbnails`): the pictures in
/// view (up to 8 MB) that have none yet are fetched, decoded and scaled down on ONE thread, one
/// answer per picture. One size serves every layout: a switch of layout shows them at once.
fn request_thumbnails_in(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    range: std::ops::Range<usize>,
) -> bool {
    if !s.view_layout().shows_thumbnails() || s.current_drive().is_none() {
        return false;
    }
    let items: Vec<(String, Option<u64>)> = {
        let shown = ui_view::shown_order(s);
        listing::in_view(&shown, range)
            .iter()
            .filter(|e| {
                !e.is_folder && preview::preview_kind(&e.name) == preview::PreviewKind::Image
            })
            .filter(|e| {
                !s.thumbnails.contains_key(&e.key) && !s.thumbnails_pending.contains(&e.key)
            })
            .map(|e| (e.key.clone(), e.size))
            .collect()
    };
    if items.is_empty() {
        return false;
    }
    let Some(drive) = open_current(s) else {
        return false;
    };
    for (key, _) in &items {
        s.thumbnails_pending.insert(key.clone());
    }
    spawn(
        info,
        app,
        s,
        Job::Thumbnails {
            drive,
            items,
            max_px: 192,
        },
    );
    true
}

/// Sort by `column` (a second click on the same column reverses it), or
/// in the given direction.
pub(crate) fn sort_by(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    column: Column,
    descending: Option<bool>,
) {
    s.settings.sort = match descending {
        Some(descending) => browse::Sort { column, descending },
        None => s.settings.sort.clicked(column),
    };
    browse::sort_entries(&mut s.entries, s.settings.sort);
    // Sizes and dates of a folder on this computer come with the stat of the rows in view: a
    // sort by them asks for the rest, and sorts again when they are in.
    if needs_all_stats(s) {
        request_sort_stats(info, app, s);
    }
    request_view_work(info, app, s);
    println!(
        "AZDRIVE_SORT {} {}",
        s.settings.sort.column.english(),
        if s.settings.sort.descending {
            "desc"
        } else {
            "asc"
        }
    );
    save_settings(info, app, s);
}

/// When the pane beside the files is there, from now on.
pub(crate) fn set_pane_when(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, when: PaneWhen) {
    s.settings.pane_when = when;
    s.pane.chosen();
    let wanted = ui_preview::wanted(s);
    s.pane.set(wanted.as_deref());
    pane_changed(info, app, s);
    save_settings(info, app, s);
}

/// The pane shows something else, or is there at other times.
fn pane_changed(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    ui_preview::came_or_went(info, app, s);
}

/// For scripts: which panes show.
pub(crate) fn print_panes(s: &DriveState) {
    let shown = |what| s.preview_shown() && s.settings.pane_shows == what;
    let when = match s.settings.pane_when {
        PaneWhen::Auto => "auto",
        PaneWhen::Always => "always",
        PaneWhen::Off => "off",
    };
    println!("AZDRIVE_PANES {} {} {} {when}", s.settings.navigation_pane(), shown(PaneShows::Preview), shown(PaneShows::Details));
}

/// A View setting on or off. The preview and the details share the window's right side, as in Explorer.
fn toggle(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, which: Toggle) {
    let settings = &mut s.settings;
    match which {
        Toggle::NavigationPane => settings.toggle_navigation_pane(),
        Toggle::PreviewPane => ui_preview::switch(s, PaneShows::Preview),
        Toggle::DetailsPane => ui_preview::switch(s, PaneShows::Details),
        Toggle::ItemCheckboxes => settings.item_checkboxes = !settings.item_checkboxes,
        Toggle::Extensions => settings.show_extensions = !settings.show_extensions,
        Toggle::HiddenItems => settings.show_hidden = !settings.show_hidden,
        Toggle::ConfirmDelete => settings.confirm_delete = !settings.confirm_delete,
        Toggle::SearchContents => settings.search_contents = !settings.search_contents,
        Toggle::SearchIgnoreFiles => {
            settings.search_ignore_files = !settings.search_ignore_files;
        }
        Toggle::IndexCloudFiles => settings.index_cloud_files = !settings.index_cloud_files,
    }
    match which {
        Toggle::HiddenItems => {
            let keys = s.visible_keys();
            let order: Vec<&str> = keys.iter().map(String::as_str).collect();
            s.selection.retain(&order);
            // The tree lists its folders again with or without the hidden ones.
            s.tree.loaded.clear();
            let open: Vec<crate::TreeKey> = s.tree.expanded.iter().cloned().collect();
            for node in open {
                crate::start_tree_listing(info, app, s, node);
            }
            // The counts of folders count hidden items only while they show.
            s.counts.clear();
            s.counts_asked.clear();
            request_view_work(info, app, s);
        }
        Toggle::PreviewPane | Toggle::DetailsPane => pane_changed(info, app, s),
        Toggle::IndexCloudFiles => {
            println!("AZDRIVE_INDEX_CLOUD_FILES {}", s.settings.index_cloud_files);
            // The open drive's index reads (or forgets) its files in the cloud now.
            let indexed = s
                .current_drive_id()
                .filter(|id| s.settings.indexed_drives.contains(id));
            if let Some(drive_id) = indexed {
                crate::update_index(info, app, s, &drive_id);
            }
        }
        _ => {}
    }
    if s.find.is_some()
        && matches!(
            which,
            Toggle::HiddenItems | Toggle::SearchContents | Toggle::SearchIgnoreFiles
        )
    {
        // The open search runs again with the new setting.
        crate::start_find(info, app, s);
    }
    save_settings(info, app, s);
}

// ==== Menus ====

/// Delete's choices: into the trash, for good, and whether to ask first.
fn delete_items(app: &RefAny, s: &DriveState) -> Vec<MenuItem> {
    vec![
        menu_item(app, "azdrive-menu-recycle", Action::Delete, false),
        menu_item(app, "azdrive-menu-delete-permanently", Action::DeletePermanently, false),
        MenuItem::Separator,
        check_item(
            app,
            "azdrive-menu-confirm-delete",
            Action::Toggle(Toggle::ConfirmDelete),
            s.settings.confirm_delete,
        ),
    ]
}

/// The templates that are used most, and the way to the whole list.
fn template_items(app: &RefAny, s: &DriveState, into: NewIn) -> Vec<MenuItem> {
    let disabled = why_not(s, &Action::NewWebsite(into)).is_some();
    let mut items: Vec<MenuItem> = new_website::MOST_USED
        .into_iter()
        .filter_map(new_website::starter_of)
        .map(|starter| menu_item_of(app, AzString::from(starter.name), Action::NewFromTemplate(into, starter.with), disabled))
        .collect();
    items.push(MenuItem::Separator);
    items.push(menu_item(app, "azdrive-menu-more-templates", Action::NewWebsite(into), disabled));
    items
}

/// New: a folder, a text document, an empty file.
fn new_items(app: &RefAny) -> Vec<MenuItem> {
    vec![
        menu_item(app, "azdrive-menu-new-folder", Action::NewFolder, false),
        menu_item(app, "azdrive-menu-new-text", Action::NewTextDocument, false),
        menu_item(app, "azdrive-menu-new-empty", Action::NewEmptyFile, false),
    ]
}

/// When the pane beside the files is there.
fn pane_items(app: &RefAny, s: &DriveState) -> Vec<MenuItem> {
    PaneWhen::ALL.into_iter().map(|when| check_item(app, when.label(), Action::PaneWhen(when), s.settings.pane_when == when)).collect()
}

/// Open's choices.
fn open_items(app: &RefAny) -> Vec<MenuItem> {
    vec![
        menu_item(app, "azdrive-menu-open", Action::Open, false),
        menu_item(app, "azdrive-menu-download", Action::Download, false),
        menu_item(app, "azdrive-menu-properties", Action::Properties, false),
    ]
}

/// Sort by: Explorer's four columns (the Type column too while it is off) and the shown ones, then
/// the direction.
fn sort_items(app: &RefAny, s: &DriveState) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = model::EXPLORER_COLUMNS
        .iter()
        .copied()
        .chain(s.settings.columns.visible())
        .fold(Vec::<Column>::new(), |mut all, c| {
            if !all.contains(&c) {
                all.push(c);
            }
            all
        })
        .into_iter()
        .map(|c| {
            check_item(
                app,
                c.label(),
                Action::SortBy(c),
                s.settings.sort.column == c,
            )
        })
        .collect();
    items.push(MenuItem::Separator);
    items.push(check_item(
        app,
        "azdrive-menu-ascending",
        Action::SortDescending(false),
        !s.settings.sort.descending,
    ));
    items.push(check_item(
        app,
        "azdrive-menu-descending",
        Action::SortDescending(true),
        s.settings.sort.descending,
    ));
    items
}

/// Group by: none or one of the groupings.
fn group_items(app: &RefAny, s: &DriveState) -> Vec<MenuItem> {
    GroupBy::ALL
        .iter()
        .map(|g| check_item(app, g.label(), Action::GroupBy(*g), s.settings.group_by == *g))
        .collect()
}

/// The Details layout's columns (Name always stays).
fn column_items(app: &RefAny, s: &DriveState) -> Vec<MenuItem> {
    Column::ALL
        .iter()
        .map(|c| {
            let mut item = check_item(
                app,
                c.label(),
                Action::ToggleColumn(*c),
                s.settings.columns.is_visible(*c),
            );
            if *c == Column::Name {
                if let MenuItem::String(ref mut string) = item {
                    string.menu_item_state = MenuItemState::Greyed;
                }
            }
            item
        })
        .collect()
}

/// Whether the selected file's drive keeps versions of it.
pub(crate) fn has_versions(s: &DriveState) -> bool {
    #[cfg(feature = "encryption")]
    return crate::versions::offered(s);
    #[cfg(not(feature = "encryption"))]
    {
        let _ = s;
        false
    }
}

/// The context menu of the selection (or of the folder itself when nothing
/// is selected), as Explorer's right-click and the menu key show it.
pub(crate) fn context_menu(app: &RefAny, s: &DriveState) -> Menu {
    let item = |label: &str, action: Action| {
        let disabled = why_not(s, &action).is_some();
        menu_item(app, label, action, disabled)
    };
    let submenu = |text: &str, children: Vec<MenuItem>| {
        MenuItem::String(StringMenuItem::create(label(text)).with_children(children))
    };
    let items = if s.find.is_some() && s.current_drive().is_none() && !s.selection.is_empty() {
        // A result of This PC's search.
        vec![
            item("azdrive-menu-open", Action::Open),
            item("azdrive-menu-open-file-location", Action::OpenFileLocation),
        ]
    } else if s.place == Place::ThisPc && s.find.is_none() && s.selected_drive.is_some() {
        // A drive of This PC.
        vec![
            item("azdrive-menu-open", Action::Open),
            item("azdrive-menu-drive-properties", Action::DriveProperties),
            MenuItem::Separator,
            item("azdrive-ribbon-remove-drive", Action::RemoveDrive),
        ]
    } else if s.current_drive().is_some() && !s.selection.is_empty() {
        let one_folder = s.single_selected().is_some_and(|e| e.is_folder);
        let page = page_of_selection(s);
        let mut items = vec![item("azdrive-menu-open", Action::Open)];
        if selection_in_trash(s) {
            items.push(item("azdrive-menu-restore", Action::RestoreFromTrash));
        }
        if one_folder {
            items.push(item("azdrive-menu-open-in-new-tab", Action::OpenInNewTab));
        }
        if s.find.is_some() {
            items.push(item("azdrive-menu-open-file-location", Action::OpenFileLocation));
        }
        items.push(item("azdrive-menu-download", Action::Download));
        // A synced folder's items: kept on this device, or freed (§13.7).
        if crate::sync_view::selected_keys(s).is_some() {
            let pinned = crate::sync_view::selected_keys(s).is_some_and(|(drive_id, keys)| {
                let states = s.sync_view.store.states(&drive_id);
                keys.iter().all(|k| states.is_pinned(k))
            });
            items.push(check_item(
                app,
                "azdrive-menu-keep-on-device",
                Action::Sync(crate::sync_view::SyncAction::KeepOnDevice),
                pinned,
            ));
            items.push(item(
                "azdrive-menu-free-up-space",
                Action::Sync(crate::sync_view::SyncAction::FreeUpSpace),
            ));
        }
        items.extend([
            MenuItem::Separator,
            item("azdrive-menu-cut", Action::Cut),
            item("azdrive-menu-copy", Action::Copy),
        ]);
        if one_folder {
            items.push(item("azdrive-menu-pin", Action::Pin));
        }
        items.extend([
            MenuItem::Separator,
            item("azdrive-menu-zip", Action::Zip),
        ]);
        if one_folder {
            items.push(submenu("azdrive-menu-new-template", template_items(app, s, NewIn::SelectedFolder)));
            let deploy = || {
                let action = Action::DeployToAzPages(page.clone());
                let disabled = why_not(s, &action).is_some();
                menu_item_of(app, AzString::from(website_folder::deploy_label(s)), action, disabled)
            };
            let package = || item("azdrive-menu-package-page", Action::PackageAsPage(page.clone()));
            match website_folder::offer(s) {
                Offer::Deploy => items.push(deploy()),
                Offer::DeployOrPackage => items.extend([deploy(), package()]),
                Offer::Package => items.push(package()),
            }
        }
        if crate::page_send::source(s).is_ok() {
            items.push(item("azdrive-menu-send-page", Action::SendPage(page.clone())));
        }
        if has_versions(s) {
            items.push(item("azdrive-menu-versions", Action::Versions));
        }
        items.extend([
            item("azdrive-menu-copy-path", Action::CopyPath),
            MenuItem::Separator,
            item("azdrive-menu-delete", Action::Delete),
            item("azdrive-menu-rename", Action::Rename),
            MenuItem::Separator,
            item("azdrive-menu-properties", Action::Properties),
        ]);
        items
    } else {
        let layouts: Vec<MenuItem> = ViewLayout::ALL
            .iter()
            .map(|l| {
                check_item(
                    app,
                    l.label(),
                    Action::SetLayout(*l),
                    s.settings.layout == *l,
                )
            })
            .collect();
        let sorts: Vec<MenuItem> = s
            .settings
            .columns
            .visible()
            .into_iter()
            .map(|c| check_item(app, c.label(), Action::SortBy(c), s.settings.sort.column == c))
            .collect();
        let groups: Vec<MenuItem> = GroupBy::ALL
            .iter()
            .map(|g| check_item(app, g.label(), Action::GroupBy(*g), s.settings.group_by == *g))
            .collect();
        let mut items = vec![
            submenu("azdrive-menu-view", layouts),
            submenu("azdrive-menu-sort-by", sorts),
            submenu("azdrive-menu-group-by", groups),
            item("azdrive-menu-refresh", Action::Refresh),
        ];
        if crate::sync_view::place_in_pair(s).is_some() {
            items.push(item(
                "azdrive-menu-sync-now",
                Action::Sync(crate::sync_view::SyncAction::Now),
            ));
        }
        if let Some(place) = trash_place(s) {
            items.push(item("azdrive-menu-open-trash", Action::Go(place)));
        }
        items.extend([
            MenuItem::Separator,
            item("azdrive-menu-paste", Action::Paste),
            item("azdrive-menu-undo", Action::Undo),
            MenuItem::Separator,
            submenu(
                "azdrive-menu-new",
                vec![
                    item("azdrive-menu-new-folder", Action::NewFolder),
                    item("azdrive-menu-new-text", Action::NewTextDocument),
                ],
            ),
            submenu("azdrive-menu-new-template", template_items(app, s, NewIn::OpenFolder)),
            MenuItem::Separator,
            item("azdrive-menu-properties", Action::Properties),
        ]);
        items
    };
    Menu::create(items)
}

/// The user closes the popup (its close box, Escape, its Close or Cancel): a conflict question
/// cancels its transfer.
pub(crate) fn close_popup(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let conflict = match s.popup.as_ref() {
        Some(Popup::Conflict { id, .. }) => Some(*id),
        _ => None,
    };
    if let Some(id) = conflict {
        cancel_transfer(info, app, s, id);
        return;
    }
    // The join code made for another computer is selectable text on the page: it leaves the
    // clipboard with the dialog if a Cmd-C put it there (X-DELTA-AZDRIVE-KEYS-24).
    #[cfg(feature = "encryption")]
    if let Some(Popup::Encryption(crate::encryption::Dialog::Invite { code, .. })) =
        s.popup.as_ref()
    {
        crate::ui_bridge::clipboard_forget(info, code.as_str());
    }
    match s.popup.as_ref() {
        // A payment shown is abandoned, one waited for is waited for in the background.
        Some(Popup::AddDrive(_)) => crate::add_flow::close(info, app, s),
        // The recovery sheet stays until its groups are typed back: its code shows only now.
        Some(popup) if !popup.may_close() => {}
        // The user's own close: it takes even a dialog that must be seen (they saw it).
        _ => s.popup.user_closed(),
    }
}

// ==== Drives ====

/// Opens the Add drive dialog; with `editing`, the form of that drive again (its keyring entry
/// is gone: its settings filled in, its secrets to type anew).
pub(crate) fn open_drive_form(s: &mut DriveState, editing: Option<usize>) {
    match editing {
        Some(index) => crate::add_flow::open_editing(s, index),
        None => crate::add_flow::open(s),
    }
}

/// The drives on this computer: each one's id and folder.
fn local_roots(s: &DriveState) -> Vec<(String, PathBuf)> {
    (0..s.slots.len())
        .filter_map(|i| Some((s.slots[i].entry.id.clone(), s.local_root(i)?)))
        .collect()
}

/// The drive whose own folder `folder` is (a folder inside a drive is none).
pub(crate) fn drive_of_root(folder: &Path, roots: &[(String, PathBuf)]) -> Option<String> {
    match browse::place_of_path(folder, roots) {
        Some(Place::Folder { drive, prefix }) if prefix.is_empty() => Some(drive),
        _ => None,
    }
}

/// "Add folder as drive": the OS's folder dialog picked one.
extern "C" fn on_local_drive_picked(
    mut data: RefAny,
    mut info: CallbackInfo,
    result: RefAny,
) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let root = PathBuf::from(path.inner.as_str());
    with_state(&mut data, &mut info, |info, app, s| {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        // A folder that is a drive already (Home among them) opens; it is not added twice.
        if let Some(existing) = drive_of_root(&root, &local_roots(s)) {
            s.info(Phrase::new("azdrive-is-a-drive-already").arg("name", name.as_str()));
            go(info, app, s, Place::folder(&existing, ""), true);
            return;
        }
        let id = config::new_drive_id(&name);
        let entry = DriveEntry {
            id: id.clone(),
            name: name.clone(),
            location: DriveLocation::Local {
                root: root.to_string_lossy().into_owned(),
            },
        };
        if let Some(file_path) = s.drives_file.clone() {
            // Under the file's lock, on the list as it is now: a second window's change is kept.
            let saved = DrivesFile::update(&file_path, |file| file.add(entry.clone()));
            if let Err(e) = saved {
                s.error(Phrase::new("azdrive-drive-not-saved").arg("detail", e.to_string()));
                return;
            }
        }
        s.slots.push(Slot::new(entry));
        crate::refresh_disks(s);
        println!("AZDRIVE_ADDED {id}");
        s.success(Phrase::new("azdrive-is-a-drive").arg("name", name.as_str()));
        go(info, app, s, Place::folder(&id, ""), true);
    })
}

/// What "Choose location..."'s folder dialog answers to: the app and whether it moves or copies.
struct TransferPick {
    app: RefAny,
    kind: TransferKind,
}

/// The folder picked for Move to / Copy to: the selected items go there when it is a folder of
/// one of the drives; otherwise AzDrive's own chooser opens with the path and why it is not.
extern "C" fn on_destination_picked(
    mut data: RefAny,
    mut info: CallbackInfo,
    result: RefAny,
) -> Update {
    let Some((mut app, kind)) = data
        .downcast_ref::<TransferPick>()
        .map(|p| (p.app.clone(), p.kind))
    else {
        return Update::DoNothing;
    };
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let path = PathBuf::from(path.inner.as_str());
    with_state(&mut app, &mut info, |info, app, s| {
        match browse::place_of_path(&path, &local_roots(s)) {
            Some(place) => transfer_selection_to(info, app, s, kind, place),
            None => {
                s.popups_opened += 1;
                s.popup.open(Popup::ChooseLocation {
                    kind,
                    text: path.display().to_string(),
                    error: Text::key("azdrive-pick-not-a-drive"),
                });
            }
        }
    })
}

/// "Remove drive" confirmed. A build with the encryption takes the drive off this computer in
/// the background - its session and keys, the copies and indexes with the plain text of its
/// files, the paid months and the calls that guard them, the states of its jobs and its sync
/// pairing, and the drives-file entry LAST, only when the rest is clean
/// ([`crate::encryption::start_forget`]) - and the window finishes when the answer comes
/// ([`drive_forgotten`]). A build without it forgets the entry and the session here.
pub(crate) fn forget_drive(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(Popup::ConfirmForget { drive_id }) = s.popup.take() else {
        return;
    };
    #[cfg(feature = "encryption")]
    crate::encryption::start_forget(info, app, s, &drive_id);
    #[cfg(not(feature = "encryption"))]
    forget_drive_here(info, app, s, &drive_id);
}

/// A removal without the encryption's stores: the drives-file entry, the sync pairing and its
/// state, the session in the keyring.
#[cfg(not(feature = "encryption"))]
fn forget_drive_here(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    if let Some(file_path) = s.drives_file.clone() {
        let saved = DrivesFile::update(&file_path, |file| {
            file.remove(drive_id);
        });
        if let Err(e) = saved {
            s.error(Phrase::new("azdrive-drives-file-failed").arg("detail", e.to_string()));
            return;
        }
    }
    if let Some(setup) = crate::sync_view::setup_of(s, drive_id).cloned() {
        crate::sync_jobs::stop(info, app, s, drive_id);
        if let Some(root) = crate::sync_jobs::state_root(s) {
            let _ = std::fs::remove_dir_all(setup.state_dir(&root));
        }
    }
    let Some(index) = s.slot_index(drive_id) else {
        return;
    };
    let name = s.slots[index].entry.name.clone();
    if s.slots[index].entry.needs_keyring() {
        crate::keyring(
            info,
            app,
            s,
            KeyringOp::Forget,
            KeyringCall::Delete(config::keyring_key(drive_id)),
        );
    }
    drive_forgotten(info, app, s, drive_id, &name, false);
}

/// The window's part of a removal, once the drive is off the computer: its slot, what the window
/// remembers of it, the settings' records of it. `keys_kept`: its keys (and the paid months) stay
/// on this computer because its recovery code was never checked - said, and its recovery state
/// stays with them (the proof of the next removal is made from it).
pub(crate) fn drive_forgotten(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    name: &str,
    keys_kept: bool,
) {
    if let Some(index) = s.slot_index(drive_id) {
        s.slots.remove(index);
        // Its account closes with the last of its drives.
        #[cfg(feature = "encryption")]
        crate::unlock::close_accounts(s);
    }
    // Without its slot: what they refresh is not read from the drive that is gone.
    crate::suspend::drive_gone(info, app, s, drive_id);
    s.info(Phrase::new("azdrive-drive-removed").arg("name", name));
    if keys_kept {
        s.info(Phrase::new("azdrive-forget-keys-kept").arg("name", name));
    }
    s.selected_drive = None;
    s.unlocks.unlocked(drive_id);
    s.tree.expanded.retain(|node| node.0 != drive_id);
    s.tree.loaded.retain(|node, _| node.0 != drive_id);
    s.root_counts.remove(drive_id);
    s.indexes.remove(drive_id);
    // What the window remembered of a locked drive's copy and of its archive is the drive's.
    s.rescues.remove(drive_id);
    s.archives.remove(drive_id);
    s.settings.forget_drive(drive_id, !keys_kept);
    forget_places(s, drive_id);
    save_settings(info, app, s);
    go(info, app, s, Place::ThisPc, false);
}

/// What the window remembers of places on the removed drive `drive_id` goes: the Back and Forward
/// lists, the other tabs, the recent places, what was copied there and what could be undone there -
/// each led to a folder that shows nothing.
pub(crate) fn forget_places(s: &mut DriveState, drive_id: &str) {
    s.history.clear();
    s.tabs.forget_drive(drive_id);
    s.recent
        .retain(|p| !matches!(p, Place::Folder { drive, .. } if drive == drive_id));
    if s.clipboard.as_ref().is_some_and(|c| c.drive == drive_id) {
        s.clipboard = None;
    }
    s.undo.retain(|op| op.drive() != drive_id);
}

/// The "Choose location" dialog's path: the transfer goes there.
pub(crate) fn choose_location_done(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(Popup::ChooseLocation { kind, text, .. }) = s.popup.take() else {
        return;
    };
    match browse::parse_path(&text, &s.drive_names()) {
        Some(place @ Place::Folder { .. }) => transfer_selection_to(info, app, s, kind, place),
        _ => {
            s.popup.open(Popup::ChooseLocation {
                kind,
                error: Phrase::new("azdrive-pick-not-a-folder")
                    .arg("path", text.trim())
                    .into(),
                text,
            });
        }
    }
}

/// The drive "Remove drive" and "Drive properties" are for: the open one, else the one selected on
/// This PC. The selection of This PC stays while another drive is open, and it won: the
/// properties shown, and the drive offered for removal, were the other drive's.
pub(crate) fn drive_in_view(s: &DriveState) -> Option<usize> {
    s.current_drive().or(s.selected_drive)
}

/// A drive tile's or pin's selection (This PC, Quick access).
pub(crate) fn select_drive(s: &mut DriveState, index: usize) {
    s.selected_drive = Some(index);
}

/// Whether `key` is the cut clipboard's item (drawn faded, as Explorer does).
pub(crate) fn is_cut(s: &DriveState, item_key: &str) -> bool {
    s.clipboard.as_ref().is_some_and(|c| {
        c.cut && s.current_drive_id().as_deref() == Some(c.drive.as_str())
            && c.items.iter().any(|i| i.key == item_key)
    })
}
