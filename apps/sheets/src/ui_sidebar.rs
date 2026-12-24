//! The window's sidebar (azul's `Sidebar`), the one AzSheets shares with the other document apps: the OPEN WORKBOOKS (the tabs: each
//! row is marked only when there is news, the sync pie of an unsaved workbook and the people glyph of a shared one; a "New or open" row after them), then the SHEETS of the shown workbook
//! (each with a pen at its end that opens its quick actions, `ui_worksheet`, and a row with a plus that adds one) and the
//! NAMES defined in it, and the statistics of the SELECTION. Collapsed it is the rail: the open workbooks' and the sheets' icons, then the
//! status slot (the shown workbook's save) and the toggle. It has no tools: the formatting is the ribbon's, and on a phone the band's
//! quadrant holds the chart, the functions, the percent format and the menu of the rest.
//!
//! What the rows are and how their tags are told apart is azlin-appkit's `docs` and the tags below; this file turns it into widgets and
//! runs what the sidebar reports. UI only for the sync and the collaboration: the sync kit that would fill them is a TODO.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny, SidebarOnEventCallbackType, Update},
    widgets::{FormFactor, Sidebar, SidebarEvent, SidebarEventKind, SidebarState, SidebarSurface},
};
use azul_appkit::{
    docs,
    docs_ui::{self, DocEvent},
    l10n::t,
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Glyph, Plan, Row, Section},
};

use crate::{ids, ui_worksheet::AskedWith, Action, AppState};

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

/// The sidebar of the window, as the app's state asks for it (what the widgets need to know of the window itself is added by
/// [`sidebar`]): the app's plan, built by the one builder of the Azlin apps.
#[must_use]
pub(crate) fn build(s: &AppState, app: &RefAny) -> Sidebar {
    let place = Place { state: s.sidebar, form: FormFactor::Auto, surface: SidebarSurface::Theme };
    kit_sidebar::build(&plan(s), &place, app, on_sidebar as SidebarOnEventCallbackType)
}

/// What the sidebar holds: the open workbooks, then the sheets, the names and the selection's statistics of the shown one.
fn plan(s: &AppState) -> Plan {
    let mut sections = vec![docs_ui::documents_plan(&s.doc_rows(), DOC_ICON, UNTITLED)];
    sections.extend([sheets_section(s), names_section(s), selection_section(s)].into_iter().flatten());
    Plan {
        label: "azsheets-sidebar-label".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections,
        ..Plan::default()
    }
}

/// The sidebar of the window now, with the window's width and the room of its controls.
#[must_use]
pub(crate) fn sidebar(s: &AppState, app: &RefAny, info: &LayoutCallbackInfo) -> Sidebar {
    let sidebar = build(s, app);
    azul_appkit::frame::sidebar_in_window(sidebar, info)
}

/// The SHEETS section: the visible sheets of the shown workbook, the shown one selected, each with its pen; then the row that adds a
/// sheet. `None` before the first snapshot.
fn sheets_section(s: &AppState) -> Option<Section> {
    let rows: Vec<Row> = s
        .cache
        .snapshot
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, info)| !info.hidden)
        .take(MAX_ROWS)
        .map(|(i, info)| Row {
            tag: sheet_tag(i),
            label: info.name.clone(),
            selected: u32::try_from(i).is_ok_and(|i| i == s.sheet),
            glyph: Some(Glyph { icon: SHEET_PEN, tip: t("azsheets-edit-sheet") }),
            ..Row::default()
        })
        .collect();
    let mut rows = rows;
    if !rows.is_empty() {
        rows.push(Row { tag: NEW_SHEET_TAG, label: t("azsheets-new-sheet"), icon: "add", in_rail: false, ..Row::default() });
    }
    (!rows.is_empty()).then(|| Section::fixed(t("azsheets-sheets-title"), rows))
}

/// The NAMES section: the names defined in the shown workbook; a tap goes to what a name points at. `None` without a name.
fn names_section(s: &AppState) -> Option<Section> {
    let rows: Vec<Row> = s
        .cache
        .snapshot
        .names
        .iter()
        .take(MAX_ROWS)
        .enumerate()
        .map(|(i, name)| Row { tag: name_tag(i), label: name.name.clone(), ..Row::default() })
        .collect();
    (!rows.is_empty()).then(|| Section::fixed(t("azsheets-names-title"), rows))
}

/// The SELECTION section: the average, the count and the sum of the selected cells, one in a row. `None` while the selection holds
/// no cell to count.
fn selection_section(s: &AppState) -> Option<Section> {
    let rows: Vec<Row> = crate::model::stats_segments(&s.cache.snapshot.stats, s.cache.snapshot.decimal_comma)
        .into_iter()
        .map(|text| Row { tag: STATS_TAG, label: text, in_rail: false, ..Row::default() })
        .collect();
    (!rows.is_empty()).then(|| Section::fixed(t("azsheets-selection-title"), rows))
}

/// The tag of the rows of the SELECTION section: they show a value and run no command.
const STATS_TAG: usize = usize::MAX;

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
        DocEvent::Menu(index) => s.sheet_book = s.id_at(index),
    })
}

/// A row of the app's own was chosen: a sheet is shown, a name is gone to.
fn on_own_row(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, tag: usize) {
    if tag == STATS_TAG {
        return;
    }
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

/// Every report of the sidebar: a workbook chosen, its collaboration icon or its pie, a long press, a sheet, a name, the toggle.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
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
        kind @ (SidebarEventKind::RowStatusClicked | SidebarEventKind::RowMenuRequested | SidebarEventKind::RowLongPressed) => {
            let asked = if kind == SidebarEventKind::RowStatusClicked {
                AskedWith::Button
            } else {
                AskedWith::Pointer
            };
            crate::with_app(&mut data, &mut info, |info, app, s| {
                if let Some(sheet) = sheet_of_tag(event.tag).and_then(|index| u32::try_from(index).ok()) {
                    crate::ui_worksheet::open(info, app, s, sheet, asked);
                }
            })
        }
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
