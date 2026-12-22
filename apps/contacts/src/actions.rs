//! What AzContacts does: every command of the ribbon, of File's `...` (a menu on a desktop, the
//! phone's sheet), of the rail's quick-access buttons, of a contact's action sheet and of the keys
//! is an [`Action`], run by [`run`] on the state. The ribbon's buttons, the menus' items and the
//! sheets' rows carry their action ([`action_ref`]) and report it to [`on_action`].

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    menu::{Menu, MenuItem, MenuItemState, MenuPopupPosition, StringMenuItem},
    widgets::SidebarState,
};
use azul_appkit::{
    handover::Handed,
    l10n::{label, t, t_args, Arg},
    ui as kit,
};

use crate::{
    book::SortBy,
    contact::Contact,
    nav::{self, Shown},
    print, share,
    ui::{self, ContactsApp, Reading},
};

/// A command of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// The edit form for a new contact.
    New,
    /// The edit form for the selected contact.
    Edit,
    /// The selected contact's favorite flag, the other way.
    ToggleFavorite,
    /// The selected contact's phone number number `n` (0 is the first), in the platform's dialer.
    Call(usize),
    /// A mail to the selected contact's address number `n`, in the platform's mail program.
    Mail(usize),
    /// The selected contact to the platform's share sheet (where it has one).
    Share,
    /// The selected contact as vCard text on the clipboard.
    CopyVcard,
    /// The selected contact as a `.vcf` file in `exports/`.
    ExportContact,
    /// The contacts of the list as one `.vcf` file in `exports/`.
    ExportList,
    /// The selected contact's card as a PDF in `exports/`.
    PrintContact,
    /// The list as a PDF in `exports/`.
    PrintList,
    /// Delete the selected contact: asks first.
    Delete,
    /// The answer yes of that question.
    ConfirmDelete,
    /// The answer no.
    KeepContact,
    /// The import preview.
    Import,
    /// The import window: the export of another service.
    ImportOther,
    /// The merge screen.
    Duplicates,
    Settings,
    Shortcuts,
    About,
    /// The window closes once the contact files on their way have landed.
    CloseWindow,
    /// The list's order.
    Sort(SortBy),
    /// The Preview shown or hidden.
    TogglePreview,
    /// The sidebar open (expanded) or shut to its rail.
    ToggleSidebar,
    /// All contacts (the location's crumb).
    ShowAll,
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

/// A ribbon button, a menu item, a sheet row or the card's pen was activated.
pub(crate) extern "C" fn on_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, action)) = data.downcast_ref::<ActionRef>().map(|r| (r.app.clone(), r.action)) else {
        return Update::DoNothing;
    };
    run(&mut app, &mut info, action)
}

/// Runs `action` on the app `data`.
pub(crate) fn run(data: &mut RefAny, info: &mut CallbackInfo, action: Action) -> Update {
    // A PDF is rendered with the state let go: it runs through the app handle, not inside the borrow.
    if matches!(action, Action::PrintContact | Action::PrintList) {
        return print::run(data, info, action == Action::PrintList);
    }
    ui::with_app(data, info, |s, info, app| run_on(s, info, app, action))
}

/// `action` on the state; the window is built again afterwards.
#[allow(clippy::too_many_lines)] // one match: a command, its effect
pub(crate) fn run_on(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, action: Action) {
    // whatever a phone's sheet showed is answered now
    s.sheet = None;
    let changes = matches!(action, Action::Edit | Action::ToggleFavorite | Action::Delete | Action::ConfirmDelete);
    if changes && s.selected.as_ref().is_some_and(|uid| crate::server_book::is_read_only(s, uid)) {
        s.notice = t("azcontacts-server-read-only");
        return;
    }
    match action {
        Action::New => {
            if ui::leave_reading(s) {
                s.reading = Reading::edit(None);
                s.close_drawer();
            }
        }
        Action::Edit => {
            if let Some(i) = s.selected_index() {
                // Pressed again in the form (Mod+E), it stays as it is; a new contact's form with
                // something in it asks first.
                let here = matches!(&s.reading, Reading::Edit(form)
                    if form.original.as_ref().is_some_and(|c| c.uid == s.book[i].uid));
                if here || !ui::leave_reading(s) {
                    return;
                }
                s.reading = Reading::edit(Some(&s.book[i]));
                s.server.forget_base();
                s.close_drawer();
            }
        }
        Action::ToggleFavorite => {
            if let Some(i) = s.selected_index() {
                let mut c = s.book[i].clone();
                c.favorite = !c.favorite;
                ui::save_contact(s, info, app, c);
            }
        }
        Action::Call(n) => reach(s, "AZCONTACTS_CALL", "azcontacts-no-phone", |c| {
            c.phones.get(n).and_then(|p| nav::tel_uri(&p.value))
        }),
        Action::Mail(n) => reach(s, "AZCONTACTS_MAIL", "azcontacts-no-email", |c| {
            c.emails.get(n).and_then(|e| nav::mailto_uri(&e.value))
        }),
        Action::Share => share_selected(s, info, app),
        Action::CopyVcard => {
            if let Some(i) = s.selected_index() {
                ui::copy_to_clipboard(info, &s.book[i].to_vcf(s.export_version));
                s.notice = t_args(
                    "azcontacts-copied-vcard",
                    &[("name", Arg::from(ui::shown_name(&s.book[i]))), ("version", Arg::from(s.export_version.label()))],
                );
            }
        }
        Action::ExportContact => {
            let indices: Vec<usize> = s.selected_index().into_iter().collect();
            ui::export_contacts(s, info, app, &indices);
        }
        Action::ExportList => {
            let indices = s.view();
            ui::export_contacts(s, info, app, &indices);
        }
        // rendered in `run`
        Action::PrintContact | Action::PrintList => {}
        Action::Delete => {
            if s.selected_index().is_some() {
                s.confirm_delete = true;
            }
        }
        Action::ConfirmDelete => ui::delete_selected(s, info, app),
        Action::KeepContact => s.confirm_delete = false,
        Action::ImportOther => crate::import_other::open(info, app, s),
        Action::Import => {
            if ui::leave_reading(s) {
                s.reading = Reading::Import(ui::empty_import());
                s.close_drawer();
            }
        }
        Action::Duplicates => {
            if ui::leave_reading(s) {
                ui::open_duplicates(s);
                s.close_drawer();
            }
        }
        Action::Settings => {
            kit::open_settings(&s.kit, None);
            println!("AZCONTACTS_SCREEN settings");
        }
        Action::Shortcuts => {
            kit::open_settings(&s.kit, Some("Shortcuts"));
            println!("AZCONTACTS_SCREEN settings");
        }
        Action::About => {
            kit::open_settings(&s.kit, Some("About"));
            kit::set_about_open(&s.kit, true);
            println!("AZCONTACTS_SCREEN settings");
        }
        Action::CloseWindow => ui::request_close(s, info),
        Action::Sort(by) => {
            s.sort = by;
            kit::set_value(&s.kit, info, "sort", by.key());
            s.scroll.reset();
        }
        Action::TogglePreview => {
            s.preview_open = !s.preview_open;
            kit::set_value(&s.kit, info, "preview", if s.preview_open { "shown" } else { "hidden" });
        }
        Action::ToggleSidebar => {
            s.sidebar = if s.sidebar == SidebarState::Expanded {
                SidebarState::Rail
            } else {
                SidebarState::Expanded
            };
            ui::remember_sidebar(s, info);
        }
        Action::ShowAll => ui::set_shown(s, Shown::All),
    }
}

/// Opens the link `link_of` makes of the selected contact (Call, Mail), or says why it cannot:
/// `missing` is the key of the words for a contact that has none.
fn reach(s: &mut ContactsApp, marker: &str, missing: &str, link_of: impl FnOnce(&Contact) -> Option<String>) {
    let Some(i) = s.selected_index() else {
        s.notice = t("azcontacts-select-first");
        return;
    };
    match link_of(&s.book[i]) {
        Some(link) if share::open_link(&link) => println!("{marker} {link}"),
        Some(_) => s.notice = t("azcontacts-link-failed"),
        None => s.notice = t(missing),
    }
}

/// Share: the contact as a vCard file (written into `exports/`) to the platform's share sheet; where there is none, the export file in
/// `exports/` and the status line says where. Where the platform has a sheet and it could not be shown, the status line says why.
fn share_selected(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny) {
    let Some(i) = s.selected_index() else {
        return;
    };
    if s.can_share {
        let name = ui::shown_name(&s.book[i]);
        let vcard = s.book[i].to_vcf(s.export_version);
        match share::share_vcard(&s.data_root, info, &name, &vcard) {
            Ok((path, handed)) => {
                println!("AZCONTACTS_SHARED {} {} {}", s.book[i].uid, path.display(), handed.word());
                match handed {
                    // the system's sheet is up: it says the rest
                    Handed::Shown => return,
                    Handed::Problem(why) => {
                        s.notice = t_args("azcontacts-share-failed", &[("why", Arg::from(why))]);
                        return;
                    }
                    // no sheet after all: the export file stands in for it
                    Handed::Unavailable(_) => {}
                }
            }
            Err(e) => {
                eprintln!("[azcontacts] the card of {name} could not be written to share it: {e}");
                s.notice = t_args("azcontacts-share-failed", &[("why", Arg::from(e.to_string()))]);
                return;
            }
        }
    }
    ui::export_contacts(s, info, app, &[i]);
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

/// Opens `items` as a drop-down under the button that asked for it; where the pointer is when there
/// is no button.
pub(crate) fn open_menu_below(info: &mut CallbackInfo, items: Vec<MenuItem>) {
    let menu = Menu::create(items).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}
