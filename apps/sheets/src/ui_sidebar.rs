//! The window's sidebar (azul's `Sidebar`), the one AzSheets shares with the other document apps: the OPEN WORKBOOKS (the tabs: each
//! row is marked only when there is news, the sync pie of an unsaved workbook and the people glyph of a shared one; a "New or open" row after them), then the SHEETS of the shown workbook
//! (each with a pen at its end that opens its quick actions, `ui_worksheet`, and a row with a plus that adds one) and the
//! NAMES defined in it. Collapsed it is the 18 px rail: the open workbooks' icons at the top, the quick access (fill colour, percent,
//! undo, the function catalogue, chart: the chart nearest to the thumb; the sum is in the Home band's quadrant and not offered twice) at
//! the bottom, then the status slot (the shown workbook's save) and the toggle. A phone's rail holds as many quick buttons as its
//! window's height leaves room for (`azul_appkit::rail_budget`).
//!
//! What the rows are and how their tags are told apart is azlin-appkit's `docs` and the tags below; this file turns it into widgets and
//! runs what the sidebar reports. UI only for the sync and the collaboration: the sync kit that would fill them is a TODO.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny, SidebarOnEventCallbackType, Update},
    css::ColorU,
    str::String as AzString,
    widgets::{
        Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarRow, SidebarSection, SidebarState,
        SidebarSurface,
    },
};
use azul_appkit::{
    docs,
    docs_ui::{self, DocEvent},
    l10n::{label, t},
};

use crate::{ids, Action, AppState};

/// The icon of an open workbook's row: with `azul-appkit/haiku-icons`, flora draws a table for it.
const DOC_ICON: &str = "table_chart";

/// The pen at the end of a sheet's row: it opens the sheet's quick actions.
const SHEET_PEN: &str = "edit";

/// What a row of a workbook that has no name says.
const UNTITLED: &str = "Book";

/// The most sheets and the most names the sidebar lists (a workbook may hold far more; the rest is in the Name Manager and the
/// ribbon's sheet buttons).
pub(crate) const MAX_ROWS: usize = 200;

/// The sidebar tag of the row that adds a sheet.
pub(crate) const NEW_SHEET_TAG: usize = docs::APP_TAG_BASE + 2_000;

/// The sidebar tag of the sheet at `index`: the app's own rows start at [`docs::APP_TAG_BASE`].
#[must_use]
pub(crate) const fn sheet_tag(index: usize) -> usize {
    docs::APP_TAG_BASE + index
}

/// The sheet a sidebar tag names.
#[must_use]
pub(crate) const fn sheet_of_tag(tag: usize) -> Option<usize> {
    match tag.checked_sub(docs::APP_TAG_BASE) {
        Some(index) if index < MAX_ROWS => Some(index),
        _ => None,
    }
}

/// The sidebar tag of the defined name at `index`.
#[must_use]
pub(crate) const fn name_tag(index: usize) -> usize {
    docs::APP_TAG_BASE + 1_000 + index
}

/// The defined name a sidebar tag names.
#[must_use]
pub(crate) const fn name_of_tag(tag: usize) -> Option<usize> {
    match tag.checked_sub(docs::APP_TAG_BASE + 1_000) {
        Some(index) if index < MAX_ROWS => Some(index),
        _ => None,
    }
}

/// The rail's quick access, in the order the rail shows it: the most used LAST, nearest to the thumb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quick {
    /// A fill colour for the selection.
    Fill,
    /// The percent number format.
    Percent,
    Undo,
    /// The function catalogue (Insert Function), moved here from the formula band.
    Function,
    /// The chart pane: options and a live preview, then insert.
    Chart,
}

/// The quick access in the rail's order.
pub(crate) static QUICK: [Quick; 5] = [Quick::Fill, Quick::Percent, Quick::Undo, Quick::Function, Quick::Chart];

impl Quick {
    /// The tag a tap reports (below 1000, one per action).
    #[must_use]
    pub(crate) const fn tag(self) -> usize {
        match self {
            Self::Fill => 1,
            Self::Percent => 3,
            Self::Undo => 4,
            Self::Chart => 5,
            Self::Function => 6,
        }
    }

    /// The quick action a tag names.
    #[must_use]
    pub(crate) fn of_tag(tag: usize) -> Option<Self> {
        QUICK.iter().copied().find(|quick| quick.tag() == tag)
    }

    /// The icon of its button (a Material name).
    #[must_use]
    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::Fill => "format_color_fill",
            Self::Percent => "percent",
            Self::Undo => "undo",
            Self::Chart => "insert_chart",
            // the kit's fx glyph
            Self::Function => "function",
        }
    }

    /// The colour bar under the icon of a button that applies a colour: the colour it applies.
    #[must_use]
    pub(crate) fn swatch(self) -> Option<ColorU> {
        match self {
            Self::Fill => Some(ColorU::rgb(0xFF, 0xF2, 0xCC)),
            _ => None,
        }
    }

    /// The key of its words (its name and its tooltip).
    #[must_use]
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Fill => "azsheets-quick-fill",
            Self::Percent => "azsheets-quick-percent",
            Self::Undo => "azsheets-quick-undo",
            Self::Chart => "azsheets-quick-chart",
            Self::Function => "azsheets-quick-function",
        }
    }

    /// What a tap runs: the command of the ribbon's button of the same name.
    #[must_use]
    pub(crate) const fn action(self) -> Action {
        match self {
            Self::Fill => Action::FillYellow,
            Self::Percent => Action::FormatPercent,
            Self::Undo => Action::Undo,
            Self::Chart => Action::Chart,
            Self::Function => Action::InsertFunction,
        }
    }
}

/// The rail's buttons.
#[must_use]
pub(crate) fn quick_access() -> Vec<SidebarQuickAction> {
    QUICK
        .iter()
        .map(|quick| {
            let action = SidebarQuickAction::create(label(quick.key()), quick.icon()).with_tag(quick.tag());
            match quick.swatch() {
                Some(swatch) => action.with_swatch(swatch),
                None => action,
            }
        })
        .collect()
}

/// The sidebar of the window, as the app's state asks for it (what the widgets need to know of the window itself is added by
/// [`sidebar`]).
#[must_use]
pub(crate) fn build(s: &AppState, app: &RefAny) -> Sidebar {
    let mut sidebar = Sidebar::create()
        .with_section(docs_ui::documents_section(&s.doc_rows(), DOC_ICON, UNTITLED))
        .with_quick_access(quick_access())
        .with_label(label("azsheets-sidebar-label"))
        .with_state(s.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_dom_id(ids::SIDEBAR)
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    // a desktop shows the open chart at the top of the sidebar (a phone's chart is in the drawer, `ui_pane`)
    if !s.phone {
        if let Some(view) = crate::ui_chart::sidebar_view(s, app) {
            sidebar = sidebar.with_header(view);
        }
    }
    if let Some(section) = sheets_section(s) {
        sidebar = sidebar.with_section(section);
    }
    if let Some(section) = names_section(s) {
        sidebar = sidebar.with_section(section);
    }
    sidebar
}

/// The sidebar of the window now, with the window's width and the room of its controls.
#[must_use]
pub(crate) fn sidebar(s: &AppState, app: &RefAny, info: &LayoutCallbackInfo) -> Sidebar {
    let sidebar = azul_appkit::rail_budget::fit(build(s, app), 0, s.phone, "AzSheets", &s.rail_note, info);
    azul_appkit::frame::sidebar_in_window(sidebar, info)
}

/// The SHEETS section: the visible sheets of the shown workbook, the shown one selected, each with its pen; then the row that adds a
/// sheet. `None` before the first snapshot.
fn sheets_section(s: &AppState) -> Option<SidebarSection> {
    let rows: Vec<SidebarRow> = s
        .cache
        .snapshot
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, info)| !info.hidden)
        .take(MAX_ROWS)
        .map(|(i, info)| {
            SidebarRow::create(info.name.clone())
                .with_tag(sheet_tag(i))
                .with_selected(u32::try_from(i).is_ok_and(|i| i == s.sheet))
                .with_status(AzString::from(SHEET_PEN), label("azsheets-edit-sheet"))
        })
        .collect();
    let mut rows = rows;
    if !rows.is_empty() {
        rows.push(
            SidebarRow::create(label("azsheets-new-sheet"))
                .with_icon(AzString::from("add"))
                .with_in_rail(false)
                .with_tag(NEW_SHEET_TAG),
        );
    }
    (!rows.is_empty()).then(|| SidebarSection::create(label("azsheets-sheets-title")).with_rows(rows))
}

/// The NAMES section: the names defined in the shown workbook; a tap goes to what a name points at. `None` without a name.
fn names_section(s: &AppState) -> Option<SidebarSection> {
    let rows: Vec<SidebarRow> = s
        .cache
        .snapshot
        .names
        .iter()
        .take(MAX_ROWS)
        .enumerate()
        .map(|(i, name)| SidebarRow::create(name.name.clone()).with_tag(name_tag(i)))
        .collect();
    (!rows.is_empty()).then(|| SidebarSection::create(label("azsheets-names-title")).with_rows(rows))
}

/// The drawer of a phone closes once something was chosen in it; a desktop keeps its sidebar.
fn after_choice(s: &mut AppState) {
    if s.phone && s.sidebar == SidebarState::Expanded {
        s.sidebar = SidebarState::Rail;
    }
}

/// What the report of the open workbooks asks of the app.
fn on_doc_event(data: &mut RefAny, info: &mut CallbackInfo, event: DocEvent) -> Update {
    crate::with_app(data, info, |info, app, s| match event {
        DocEvent::Switch(index) => {
            if let Some(id) = s.id_at(index) {
                crate::switch_book(info, app, s, &id);
                after_choice(s);
            }
        }
        // "New or open": the File pages, on Open
        DocEvent::New => {
            crate::backstage_pane(info, app, s, 2);
            after_choice(s);
        }
        DocEvent::Collab { index, on } => {
            if let Some(id) = s.id_at(index) {
                s.set_collab(&id, on);
                s.message = if on { t(docs::COLLAB_NOTE_KEY) } else { String::new() };
            }
        }
        DocEvent::Status(index) => {
            if let Some((title, sync, collab)) = s.id_at(index).and_then(|id| s.row_of(&id)) {
                s.message = docs_ui::status_notice(&title, sync, collab);
            }
        }
        DocEvent::Menu(index) => s.sheet_book = s.id_at(index),
    })
}

/// A row of the app's own was chosen: a sheet is shown, a name is gone to.
fn on_own_row(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, tag: usize) {
    if tag == NEW_SHEET_TAG {
        crate::act(info, app, s, Action::InsertSheet);
        after_choice(s);
        return;
    }
    if let Some(index) = sheet_of_tag(tag) {
        if let Ok(sheet) = u32::try_from(index) {
            crate::switch_sheet(info, app, s, sheet);
            after_choice(s);
        }
        return;
    }
    if let Some(index) = name_of_tag(tag) {
        let sheets = s.cache.snapshot.sheets.clone();
        let target = s
            .cache
            .snapshot
            .names
            .get(index)
            .and_then(|name| crate::name_target(&name.formula, &sheets, s.sheet));
        match target {
            Some((sheet, range)) => {
                crate::go_to(s, sheet, range);
                crate::fetch_if_needed(info, app, s);
                after_choice(s);
            }
            // a name of a formula, not of a range: it has nowhere to go to
            None => s.message = t("azsheets-name-no-target"),
        }
    }
}

/// Every report of the sidebar: a workbook chosen, its collaboration icon or its pie, a long press, a sheet, a name, the toggle, a
/// quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        return match Quick::of_tag(event.tag) {
            Some(quick) => crate::with_app(&mut data, &mut info, |info, app, s| crate::act(info, app, s, quick.action())),
            None => Update::DoNothing,
        };
    }
    if let Some(doc_event) = docs_ui::doc_event(&event) {
        return on_doc_event(&mut data, &mut info, doc_event);
    }
    match event.kind {
        SidebarEventKind::RowClicked => {
            crate::with_app(&mut data, &mut info, |info, app, s| on_own_row(info, app, s, event.tag))
        }
        // the toggle, the handle, a swipe from the rail, a tap on the pushed-aside view
        SidebarEventKind::StateChanged => crate::with_app(&mut data, &mut info, |_, _, s| s.sidebar = event.state),
        // the pen of a sheet's row, a right click on it or a long press: its quick actions
        SidebarEventKind::RowStatusClicked | SidebarEventKind::RowMenuRequested | SidebarEventKind::RowLongPressed => {
            crate::with_app(&mut data, &mut info, |info, app, s| {
                if let Some(sheet) = sheet_of_tag(event.tag).and_then(|index| u32::try_from(index).ok()) {
                    crate::ui_worksheet::open(info, app, s, sheet);
                }
            })
        }
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
