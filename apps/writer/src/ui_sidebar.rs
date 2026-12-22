//! The window's sidebar (azul's `Sidebar`), the one AzWriter shares with the other document apps:
//! the OPEN DOCUMENTS (the tabs: a row is marked only when there is news, the sync pie of an unsaved document and the people
//! glyph of a shared one; a "New or open" row after them), then the OUTLINE of the shown document and its PAGES (in the page layout).
//! The styles are the Home tab's gallery and are not offered twice. Collapsed it is the 18 px rail:
//! the open documents' icons at the top, the quick access (the view switch, the size, the marker, the
//! ink: what the Home band's quadrant has not) at the bottom, then the status slot (the shown
//! document's save, the page count) and the toggle. A phone's rail holds as many quick buttons as
//! its window's height leaves room for (`azul_appkit::rail_budget`).
//!
//! What the rows are and how their tags are told apart is `nav.rs` and azlin-appkit's `docs`; this
//! file turns it into widgets and runs what the sidebar reports. UI only for the sync and the
//! collaboration: the sync kit that would fill them is a TODO.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny, SidebarOnEventCallbackType, Update},
    widgets::{FormFactor, Sidebar, SidebarEvent, SidebarEventKind, SidebarState, SidebarSurface},
};
use azul_appkit::{
    docs_ui::{self, DocEvent},
    flow::{self, Quick},
    l10n::{t, t_args, Arg},
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Tool, ToolPlace, ToolState},
};

use crate::{
    app::{AppState, BackstagePage, Command, View},
    commands, ids, model, nav,
};

/// How many buttons of the sidebar stay at any height: the app's own seven, Undo and Redo. The rail shows five of them at the most (the view
/// switch, the outline, the settings, Undo, and Redo while there is a step to do again), so a short phone has no tool to leave out.
const OWN_QUICK: usize = 9;

/// The tags of the app's own tools, above the kit's formatting tags.
pub(crate) const VIEW_TAG: usize = flow::TAG_LIMIT;
pub(crate) const OUTLINE_TAG: usize = flow::TAG_LIMIT + 1;
pub(crate) const SETTINGS_TAG: usize = flow::TAG_LIMIT + 2;
pub(crate) const ZOOM_OUT_TAG: usize = flow::TAG_LIMIT + 3;
pub(crate) const ZOOM_RESET_TAG: usize = flow::TAG_LIMIT + 4;
pub(crate) const ZOOM_IN_TAG: usize = flow::TAG_LIMIT + 5;
pub(crate) const ABOUT_TAG: usize = flow::TAG_LIMIT + 6;

/// The view switch: one button that goes between the flowing text and the pages, lit while the pages are shown. It stands for the page
/// layout (or the flow) that the next tap goes to.
#[must_use]
pub(crate) fn view_switch(st: &AppState) -> Tool {
    let (name, icon) = match st.view {
        View::Flow => ("azwriter-page-layout", View::Pages.icon()),
        View::Pages => ("azwriter-flow-layout", View::Flow.icon()),
    };
    Tool {
        tag: VIEW_TAG,
        label: name.to_string(),
        icon,
        state: if st.view == View::Pages { ToolState::On } else { ToolState::Off },
        ..Tool::default()
    }
}

/// The icon of an open document's row: with `azul-appkit/haiku-icons`, flora draws a page of text for it.
const DOC_ICON: &str = "description";

/// The sidebar of the window, as the app's state asks for it (what the widgets need to know of the
/// window itself is added by [`sidebar`]): the app's plan, built by the one builder of the Azlin apps.
#[must_use]
pub(crate) fn build(st: &AppState, app: &RefAny) -> Sidebar {
    let place = Place { state: st.sidebar, form: FormFactor::Auto, surface: SidebarSurface::Theme };
    let sidebar = kit_sidebar::build(&plan(st), &place, app, on_sidebar as SidebarOnEventCallbackType);
    flow::rail_with_undo(sidebar, st.phone, |tool| flow::quick_state(tool, st.doc().map(|doc| &doc.editor)))
}

/// What the sidebar holds: the open documents, the outline and (in the page layout) the pages of the shown document, and the tools.
fn plan(st: &AppState) -> Plan {
    let mut sections = vec![docs_ui::documents_plan(&st.doc_rows(), DOC_ICON, model::UNTITLED)];
    if let Some(doc) = st.doc() {
        if let Some(section) = outline_section(doc) {
            sections.push(section);
        }
        if st.view == View::Pages {
            sections.push(pages_section(doc));
        }
    }
    Plan {
        label: "azwriter-sidebar-label".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections,
        tools: tools(st),
        ..Plan::default()
    }
}

/// The tools of the sidebar. The rail shows the view switch, the outline and the settings; the expanded sidebar adds the zoom and About.
fn tools(st: &AppState) -> Vec<Tool> {
    let tool = |name: &str, icon: &'static str, tag: usize, place: ToolPlace| Tool {
        tag,
        label: name.to_string(),
        icon,
        place,
        ..Tool::default()
    };
    vec![
        Tool { place: ToolPlace::Both, ..view_switch(st) },
        tool("azwriter-outline-title", "toc", OUTLINE_TAG, ToolPlace::Rail),
        tool("azwriter-zoom-out", "zoom_out", ZOOM_OUT_TAG, ToolPlace::Zone),
        tool("100%", "fit_screen", ZOOM_RESET_TAG, ToolPlace::Zone),
        tool("azwriter-zoom-in", "zoom_in", ZOOM_IN_TAG, ToolPlace::Zone),
        tool("azwriter-settings", "settings", SETTINGS_TAG, ToolPlace::Both),
        tool("azwriter-page-about", "info", ABOUT_TAG, ToolPlace::Zone),
    ]
}

/// The sidebar of the window now, with the window's width and the room of its controls.
#[must_use]
pub(crate) fn sidebar(st: &AppState, app: &RefAny, info: &LayoutCallbackInfo) -> Sidebar {
    let sidebar = azul_appkit::rail_budget::fit(build(st, app), OWN_QUICK, st.phone, "AzWriter", &st.rail_note, info);
    azul_appkit::frame::sidebar_in_window(sidebar, info)
}

/// The OUTLINE section: the headings of the shown document, a click scrolls to one. `None`
/// without a heading.
fn outline_section(doc: &model::DocumentModel) -> Option<Section> {
    let outline = nav::outline(doc.doc(), model::UNTITLED);
    if outline.rows.is_empty() {
        return None;
    }
    let mut rows: Vec<Row> = outline
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| Row { tag: nav::outline_tag(i), depth: row.depth, label: row.text.clone(), ..Row::default() })
        .collect();
    if outline.hidden > 0 {
        // the cap left some out: say how many (a row nobody can choose)
        rows.push(Row {
            label: t_args("azwriter-outline-more", &[("count", Arg::from(outline.hidden))]),
            ..Row::default()
        });
    }
    Some(Section::fixed(t("azwriter-outline-title"), rows))
}

/// The PAGES section (the page layout): "Page 1", "Page 2" ..., the caret's page selected.
fn pages_section(doc: &model::DocumentModel) -> Section {
    let starts = doc.pages.starts_for(doc.doc().block_count());
    let shown = doc
        .pages
        .page_of(doc.editor.caret_block, doc.editor.caret_byte)
        .min(starts.len().saturating_sub(1));
    let rows: Vec<Row> = (0..starts.len().min(nav::MAX_PAGE_ROWS))
        .map(|i| Row {
            tag: nav::page_tag(i),
            label: t_args("azwriter-page-row", &[("page", Arg::from(i + 1))]),
            selected: i == shown,
            ..Row::default()
        })
        .collect();
    Section::fixed(t("azwriter-pages-title"), rows)
}

/// The drawer of a phone closes once something was chosen in it; a desktop keeps its sidebar.
fn after_choice(st: &mut AppState) {
    if st.phone && st.sidebar == SidebarState::Expanded {
        st.sidebar = SidebarState::Rail;
    }
}

/// What the report of the open documents asks of the app.
fn on_doc_event(data: &mut RefAny, info: &mut CallbackInfo, event: DocEvent) -> Update {
    let update = match event {
        DocEvent::Switch(index) => commands::run(data, Command::Switch(index), info),
        DocEvent::New => commands::run(data, Command::OpenBackstage(BackstagePage::Open), info),
        DocEvent::Collab { index, on } => commands::run(data, Command::Collab(index, on), info),
        DocEvent::Menu(index) => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return Update::DoNothing;
            };
            if index >= st.open.len() {
                return Update::DoNothing;
            }
            st.sheet_doc = Some(index);
            Update::RefreshDom
        }
    };
    if matches!(event, DocEvent::Switch(_) | DocEvent::New) {
        if let Some(mut st) = data.downcast_mut::<AppState>() {
            after_choice(&mut st);
        }
    }
    update
}

/// A row of the app's own was chosen: an outline row or a page scrolls the text there.
fn on_own_row(data: &mut RefAny, info: &mut CallbackInfo, tag: usize) -> Update {
    let block = match data.downcast_ref::<AppState>() {
        Some(st) => match st.doc() {
            Some(doc) => {
                if let Some(index) = nav::outline_of_tag(tag) {
                    nav::outline(doc.doc(), model::UNTITLED).rows.get(index).map(|row| row.block)
                } else if let Some(index) = nav::page_of_tag(tag) {
                    let starts = doc.pages.starts_for(doc.doc().block_count());
                    nav::page_block(&starts, index)
                } else {
                    None
                }
            }
            None => None,
        },
        None => None,
    };
    let Some(block) = block else {
        return Update::DoNothing;
    };
    crate::place::scroll_to_block(info, block);
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        after_choice(&mut st);
    }
    Update::RefreshDom
}

/// Every report of the sidebar: a document chosen, its collaboration icon or its pie, a long press,
/// an outline row, the toggle, a quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        let command = match event.tag {
            VIEW_TAG => Command::View(data.downcast_ref::<AppState>().map_or(View::Pages, |st| st.view.other())),
            // the outline is a section of the expanded sidebar: the rail's button opens it
            OUTLINE_TAG => {
                if let Some(mut st) = data.downcast_mut::<AppState>() {
                    st.sidebar = SidebarState::Expanded;
                }
                return Update::RefreshDom;
            }
            SETTINGS_TAG => Command::Settings,
            ZOOM_OUT_TAG => Command::Zoom(-10),
            ZOOM_RESET_TAG => Command::Zoom(0),
            ZOOM_IN_TAG => Command::Zoom(10),
            ABOUT_TAG => Command::About,
            tag => match Quick::of_tag(tag) {
                Some(tool) => Command::Quick(tool),
                None => return Update::DoNothing,
            },
        };
        return commands::run(&mut data, command, &mut info);
    }
    if let Some(doc_event) = docs_ui::doc_event(&event) {
        return on_doc_event(&mut data, &mut info, doc_event);
    }
    match event.kind {
        SidebarEventKind::RowClicked => on_own_row(&mut data, &mut info, event.tag),
        // the toggle, the handle, a swipe from the rail, a tap on the pushed-aside view
        SidebarEventKind::StateChanged => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return Update::DoNothing;
            };
            st.sidebar = event.state;
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
