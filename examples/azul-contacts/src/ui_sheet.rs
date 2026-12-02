//! The phone's quick-action sheets (azul's `ActionSheet`): a contact's actions from a long press on
//! its row - Call, Mail, Share (where the platform has a share sheet), Favourite, Edit and, last and
//! in red, Delete -, the question "Delete <name>?" (Delete in red, Keep) and File's old items from
//! the `...` of the location. The sheet lies over the whole frame; a scrim tap or Escape closes
//! it. A desktop has no sheet (it has the ribbon and the menus).
//!
//! The rows run the same commands the ribbon and the menus run (`actions.rs`) on the contact the
//! long press had selected.

use azul::{
    callbacks::ActionSheetOnEventCallbackType,
    prelude::*,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::{label, t, t_args, Arg};

use crate::{
    actions::{self, Action},
    nav::{self, SheetAction},
    ui::{self, ContactsApp},
    ui_more,
};

/// What a long press (or the location's `...`) opened a phone's sheet on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Sheet {
    /// A contact's actions: its UID.
    Contact(String),
    /// What File held, behind the location's more button.
    File,
}

/// The tags of the two rows of the question.
const DELETE_TAG: usize = 1;
const KEEP_TAG: usize = 2;

/// The command a row of a contact's sheet runs: the first number and the first address are the
/// ones Call and Mail use.
#[must_use]
pub(crate) fn command(action: SheetAction) -> Action {
    match action {
        SheetAction::Call => Action::Call(0),
        SheetAction::Mail => Action::Mail(0),
        SheetAction::Share => Action::Share,
        SheetAction::Favourite => Action::ToggleFavourite,
        SheetAction::Edit => Action::Edit,
        SheetAction::Delete => Action::Delete,
    }
}

/// The command a chosen row runs; `None` for a tag no row has. `confirm`: the question was open.
#[must_use]
pub(crate) fn chosen(open: Option<&Sheet>, confirm: bool, tag: usize) -> Option<Action> {
    if confirm {
        return match tag {
            DELETE_TAG => Some(Action::ConfirmDelete),
            KEEP_TAG => Some(Action::KeepContact),
            _ => None,
        };
    }
    match open? {
        Sheet::Contact(_) => nav::sheet_row_of(tag).map(|row| command(row.action)),
        Sheet::File => nav::more_sheet_rows()
            .get(tag.checked_sub(1)?)
            .map(|(_, _, action)| ui_more::action_of(*action)),
    }
}

/// The sheet over the frame, when a phone has one open.
pub(crate) fn sheet(s: &ContactsApp, app: &RefAny) -> Option<Dom> {
    if !s.phone {
        return None;
    }
    let base = ActionSheet::create()
        .with_open(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType);
    if s.confirm_delete {
        return Some(question(s, base)?.dom());
    }
    let sheet = match s.sheet.as_ref()? {
        Sheet::Contact(uid) => contact_sheet(s, base, uid)?,
        Sheet::File => file_sheet(s, base),
    };
    Some(sheet.dom())
}

/// A contact's actions.
fn contact_sheet(s: &ContactsApp, sheet: ActionSheet, uid: &str) -> Option<ActionSheet> {
    let c = s.book.iter().find(|c| c.uid == uid)?;
    let has_phone = c.phones.iter().any(|p| nav::tel_uri(&p.value).is_some());
    let has_email = c.emails.iter().any(|e| nav::mailto_uri(&e.value).is_some());
    let mut sheet = sheet.with_title(ui::shown_name(c), c.subtitle());
    for (i, row) in nav::SHEET.iter().enumerate() {
        // the platform's share sheet is offered only where there is one
        if row.action == SheetAction::Share && !s.can_share {
            continue;
        }
        let (icon, words) = if row.action == SheetAction::Favourite {
            nav::favourite_row(c.favorite)
        } else {
            (row.icon, row.label)
        };
        let mut item = ActionSheetItem::create(label(words), icon, nav::sheet_tag(i)).with_danger(row.danger);
        if let Some(why) = nav::why_not(nav::need_of(row.action), true, has_phone, has_email) {
            item = item.with_disabled_reason(t(why));
        }
        sheet = sheet.with_item(item);
    }
    Some(sheet)
}

/// "Delete <name>?": Delete in red, and Keep.
fn question(s: &ContactsApp, sheet: ActionSheet) -> Option<ActionSheet> {
    let c = &s.book[s.selected_index()?];
    Some(
        sheet
            .with_title(t_args("azcontacts-delete-ask", &[("name", Arg::from(ui::shown_name(c)))]), "")
            .with_item(ActionSheetItem::create(label("azcontacts-delete"), "delete", DELETE_TAG).with_danger(true))
            .with_item(ActionSheetItem::create(label("azcontacts-keep"), "close", KEEP_TAG)),
    )
}

/// File's old items.
fn file_sheet(s: &ContactsApp, sheet: ActionSheet) -> ActionSheet {
    let mut sheet = sheet.with_title(t("azcontacts-contacts"), "");
    for (i, (words, icon, action)) in nav::more_sheet_rows().into_iter().enumerate() {
        let mut item = ActionSheetItem::create(label(words), icon, i + 1);
        if let Some(why) = ui_more::why_not(s, action) {
            item = item.with_disabled_reason(t(why));
        }
        sheet = sheet.with_item(item);
    }
    sheet
}

/// A row chosen runs its command; a scrim tap, the grab handle or Escape closes the sheet (and
/// takes the question back).
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    let mut action = None;
    let update = ui::with_app(&mut data, &mut info, |s, _info, _| {
        let open = s.sheet.take();
        match event.kind {
            ActionSheetEventKind::ItemChosen => action = chosen(open.as_ref(), s.confirm_delete, event.tag),
            ActionSheetEventKind::Dismissed => s.confirm_delete = false,
        }
    });
    match action {
        Some(action) => actions::run(&mut data, &mut info, action),
        None => update,
    }
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;
