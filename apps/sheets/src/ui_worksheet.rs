//! The quick actions of a worksheet: what the pen at the end of its row in the sidebar's SHEETS list opens (a right click or a long press
//! on the row opens the same). Rename, Duplicate, Move left, Move right, Tab color and Delete. A desktop shows them in a menu at the pen;
//! a phone shows them in an action sheet at the bottom (azul's `ActionSheet`, closed by a tap beside it or Escape).
//!
//! ```text
//! desktop (the sidebar)           phone (the drawer)              the action sheet
//! +------------------+            +------------------+            +----------------------+
//! | SHEETS           |            | SHEETS           |            | Monthly              |
//! | Summary       [/]|  [/] pen   | Summary       [/]|            | [/] Rename           |
//! | Monthly       [/]+---------+  | Monthly       [/]|  pen -->   | [+] Duplicate        |
//! | Assumptions   [/]| Rename  |  | Assumptions   [/]|            | [<] Move left        |
//! | + New sheet      | ...     |  | + New sheet      |            | [>] Move right       |
//! +------------------+---------+  +------------------+            | [o] Tab color        |
//!                                                                  | [x] Delete           |
//!                                                                  +----------------------+
//! ```
//!
//! Every quick action runs on the worksheet of the row: it is shown first, then the action of the ribbon's button of the same name runs
//! (`crate::act`). A worksheet that cannot move one way (the first one left, the last one right) and the last worksheet that is left (a
//! workbook keeps one) have no row for that action.

use azul::{
    callbacks::{ActionSheetOnEventCallbackType, CallbackInfo, RefAny, Update},
    dom::Dom,
    menu::{Menu, MenuItem, StringMenuItem},
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::label;

use crate::{Action, AppState};

/// The quick actions of a worksheet, in the order they are offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quick {
    Rename,
    Duplicate,
    Left,
    Right,
    Color,
    Delete,
}

/// Every quick action, in the order they are offered.
pub(crate) static ALL: [Quick; 6] = [
    Quick::Rename,
    Quick::Duplicate,
    Quick::Left,
    Quick::Right,
    Quick::Color,
    Quick::Delete,
];

impl Quick {
    /// The tag of its row in the action sheet (never 0).
    #[must_use]
    pub(crate) const fn tag(self) -> usize {
        match self {
            Self::Rename => 1,
            Self::Duplicate => 2,
            Self::Left => 3,
            Self::Right => 4,
            Self::Color => 5,
            Self::Delete => 6,
        }
    }

    /// The quick action a tag names.
    #[must_use]
    pub(crate) fn of_tag(tag: usize) -> Option<Self> {
        ALL.iter().copied().find(|quick| quick.tag() == tag)
    }

    /// The icon of its row (a Material name).
    #[must_use]
    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::Rename => "drive_file_rename_outline",
            Self::Duplicate => "content_copy",
            Self::Left => "arrow_back",
            Self::Right => "arrow_forward",
            Self::Color => "palette",
            Self::Delete => "delete_forever",
        }
    }

    /// The key of its words: the ribbon's own for the actions the ribbon has.
    #[must_use]
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Rename => "azsheets-rename-sheet",
            Self::Duplicate => "azsheets-duplicate-sheet",
            Self::Left => "azsheets-move-sheet-left",
            Self::Right => "azsheets-move-sheet-right",
            Self::Color => "azsheets-tab-color",
            Self::Delete => "azsheets-delete-sheet",
        }
    }

    /// What a choice runs, once the worksheet is shown.
    #[must_use]
    pub(crate) const fn action(self) -> Action {
        match self {
            Self::Rename => Action::RenameSheet,
            Self::Duplicate => Action::DuplicateSheet,
            Self::Left => Action::SheetLeft,
            Self::Right => Action::SheetRight,
            Self::Color => Action::TabColor,
            Self::Delete => Action::DeleteSheet,
        }
    }
}

/// The quick actions the worksheet at `sheet` has now.
#[must_use]
pub(crate) fn offered(s: &AppState, sheet: u32) -> Vec<Quick> {
    let count = s.cache.snapshot.sheets.len();
    let position = usize::try_from(sheet).unwrap_or(usize::MAX);
    ALL.iter()
        .copied()
        .filter(|quick| match quick {
            Quick::Left => position > 0,
            Quick::Right => position + 1 < count,
            Quick::Delete => count > 1,
            _ => true,
        })
        .collect()
}

/// The name of the worksheet at `sheet` (empty when there is none).
fn name_of(s: &AppState, sheet: u32) -> String {
    s.cache
        .snapshot
        .sheets
        .get(usize::try_from(sheet).unwrap_or(usize::MAX))
        .map(|info| info.name.clone())
        .unwrap_or_default()
}

/// What a row of the menu carries to its callback.
struct QuickRef {
    app: RefAny,
    sheet: u32,
    quick: Quick,
}

/// The menu of a desktop: one entry for each quick action of the worksheet.
fn menu(s: &AppState, app: &RefAny, sheet: u32) -> Menu {
    Menu::create(
        offered(s, sheet)
            .into_iter()
            .map(|quick| {
                MenuItem::String(
                    StringMenuItem::create(label(quick.key())).with_callback(
                        RefAny::new(QuickRef {
                            app: app.clone(),
                            sheet,
                            quick,
                        }),
                        on_menu_entry,
                    ),
                )
            })
            .collect::<Vec<MenuItem>>(),
    )
}

/// What the quick actions of a worksheet were asked for with: where a desktop's menu opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskedWith {
    /// The pen of its row, or a key: the menu hangs under it.
    Button,
    /// A right click or a long press on its row: the menu opens where the pointer is.
    Pointer,
}

/// Opens the quick actions of the worksheet at `sheet`: the action sheet on a phone, a menu on a desktop.
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, sheet: u32, asked: AskedWith) {
    if offered(s, sheet).is_empty() {
        return;
    }
    if s.phone {
        s.sheet_menu = Some(sheet);
        return;
    }
    let menu = menu(s, app, sheet);
    let hangs = match asked {
        AskedWith::Button => info.open_menu_for_hit_node(menu.clone()),
        AskedWith::Pointer => false,
    };
    if !hangs {
        info.open_menu(menu);
    }
}

/// A choice of the menu: it runs on the worksheet the menu was opened for.
extern "C" fn on_menu_entry(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, sheet, quick)) = data.downcast_ref::<QuickRef>().map(|r| (r.app.clone(), r.sheet, r.quick)) else {
        return Update::DoNothing;
    };
    crate::with_app(&mut app, &mut info, |info, app, s| run(info, app, s, sheet, quick))
}

/// The quick action `quick` on the worksheet at `sheet`: the worksheet is shown, then the action runs.
pub(crate) fn run(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, sheet: u32, quick: Quick) {
    crate::switch_sheet(info, app, s, sheet);
    crate::act(info, app, s, quick.action());
}

/// The action sheet over the frame, while a phone has the quick actions of a worksheet open.
#[must_use]
pub(crate) fn sheet(s: &AppState, app: &RefAny, phone: bool) -> Option<Dom> {
    let sheet = s.sheet_menu.filter(|_| phone)?;
    let name = name_of(s, sheet);
    if name.is_empty() {
        return None;
    }
    let mut actions = ActionSheet::create()
        .with_title(name, String::new())
        .with_open(true)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType);
    for quick in offered(s, sheet) {
        actions = actions.with_item(ActionSheetItem::create(label(quick.key()), quick.icon(), quick.tag()));
    }
    Some(actions.dom())
}

/// A row of the action sheet chosen runs on the worksheet it was opened for; a tap beside the sheet closes it.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    crate::with_app(&mut data, &mut info, |info, app, s| {
        let Some(sheet) = s.sheet_menu.take() else {
            return;
        };
        if !matches!(event.kind, ActionSheetEventKind::ItemChosen) {
            return;
        }
        if let Some(quick) = Quick::of_tag(event.tag) {
            run(info, app, s, sheet, quick);
        }
    })
}

#[cfg(test)]
#[path = "ui_worksheet_test.rs"]
mod ui_worksheet_test;
