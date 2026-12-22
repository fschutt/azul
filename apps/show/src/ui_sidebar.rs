//! The window's sidebar (azul's `Sidebar`), the one AzShow shares with the other document apps:
//! the OPEN DECKS (the tabs: a row is marked only when there is news, the sync pie of an unsaved deck and the people glyph of a
//! shared one; a "New or open" row after them) and the SLIDES of the shown deck. Collapsed it is the 18 px rail: the
//! open decks' icons at the top, the tools at the bottom (the view switch and the notes toggle), then the toggle (the slide counter is
//! line 1 of the Home band; the deck's save is the dot on its icon). The expanded sidebar and a phone's drawer add the zoom (out, to
//! the window, in) and the next theme colour in their tools zone. The tools of a phone's rail stay at any height of the window.
//!
//! What the rows are and how their tags are told apart is `nav.rs` and azlin-appkit's `docs`; the
//! tools are `quick.rs`; this file turns them into widgets and runs what the sidebar
//! reports. UI only for the sync and the collaboration: the sync kit that would fill them is a
//! TODO.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny, SidebarOnEventCallbackType, Update},
    widgets::{FormFactor, Sidebar, SidebarEvent, SidebarEventKind, SidebarState, SidebarSurface},
};
use azul_appkit::{
    docs_ui::{self, DocEvent},
    flow::{rail_with_undo, Quick as TextTool},
    l10n::{t, t_args, Arg},
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Tool, ToolPlace, ToolState},
};

use crate::{
    app::{AppState, BackstagePage, Command, View},
    commands,
    editor::Editor,
    ids, nav,
    quick::{next_view, Quick, SHOW_QUICK, TOOLS},
};

/// How many buttons of the sidebar stay at any height of a phone's window: the app's own six, Undo and Redo.
const OWN_QUICK: usize = TOOLS + 2;

/// The icon of an open deck's row: with `azul-appkit/haiku-icons`, flora draws a picture frame for it.
const DECK_ICON: &str = "slideshow";

/// The sidebar of the window, as the app's state asks for it (what the widgets need to know of the
/// window itself is added by [`sidebar`]): the app's plan, built by the one builder of the Azlin apps.
#[must_use]
pub(crate) fn build(st: &AppState, app: &RefAny) -> Sidebar {
    let place = Place { state: st.sidebar, form: FormFactor::Auto, surface: SidebarSurface::Theme };
    let sidebar = kit_sidebar::build(&plan(st), &place, app, on_sidebar as SidebarOnEventCallbackType);
    rail_with_undo(sidebar, st.phone, |tool| crate::ribbon::tool_state(st, tool))
}

/// What the sidebar holds: the open decks, the slides of the shown one, and the tools.
fn plan(st: &AppState) -> Plan {
    let mut sections = vec![docs_ui::documents_plan(&st.doc_rows(), DECK_ICON, &t("azshow-presentation"))];
    if let Some(ed) = st.editor() {
        sections.push(slides_section(ed, still_loading(st, ed)));
    }
    Plan {
        label: "azshow-sidebar-label".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections,
        tools: tools(st),
        ..Plan::default()
    }
}

/// The sidebar of the window now, with the window's width and the room of its controls.
#[must_use]
pub(crate) fn sidebar(st: &AppState, app: &RefAny, info: &LayoutCallbackInfo) -> Sidebar {
    let sidebar = azul_appkit::rail_budget::fit(build(st, app), OWN_QUICK, st.phone, "AzShow", &st.rail_note, info);
    azul_appkit::frame::sidebar_in_window(sidebar, info)
}

/// The state of a tool: dimmed with no deck open, and the zoom also in the flow, which has none. The notes toggle is lit while the pane holds
/// the notes; the others are plain buttons (the view switch names the view it goes to).
#[must_use]
pub(crate) fn quick_state(quick: Quick, st: &AppState) -> ToolState {
    if st.editor().is_none() {
        return ToolState::Disabled;
    }
    match quick {
        Quick::Notes => ToolState::toggle(st.pane_holds_notes()),
        Quick::ZoomOut | Quick::ZoomFit | Quick::ZoomIn if st.view == View::Flow => ToolState::Disabled,
        Quick::ViewSwitch | Quick::ZoomOut | Quick::ZoomFit | Quick::ZoomIn | Quick::ThemeColour => ToolState::Plain,
    }
}

/// Where a tool shows: the view switch and the notes toggle in the rail and in the tools zone, the rest in the tools zone only.
#[must_use]
pub(crate) const fn quick_place(quick: Quick) -> ToolPlace {
    match quick {
        Quick::ViewSwitch | Quick::Notes => ToolPlace::Both,
        Quick::ZoomOut | Quick::ZoomFit | Quick::ZoomIn | Quick::ThemeColour => ToolPlace::Zone,
    }
}

/// The tools of the sidebar, in the order of [`SHOW_QUICK`]. The view switch draws the view the next tap goes to; the theme colour's
/// button carries a bar of the deck's accent.
fn tools(st: &AppState) -> Vec<Tool> {
    SHOW_QUICK
        .iter()
        .map(|quick| Tool {
            tag: quick.tag(),
            label: quick.key(st.view).to_string(),
            icon: quick.icon(st.view),
            state: quick_state(*quick, st),
            place: quick_place(*quick),
            group: String::new(),
            swatch: match (quick, st.editor()) {
                (Quick::ThemeColour, Some(ed)) => {
                    let c = ed.deck.theme.colors.accent;
                    Some((c.r, c.g, c.b, c.a))
                }
                _ => None,
            },
        })
        .collect()
}

/// The command a tap on a tool runs: the very command of the ribbon's button.
#[must_use]
pub(crate) fn quick_command(quick: Quick, st: &AppState) -> Command {
    match quick {
        Quick::ViewSwitch => Command::View(next_view(st.view)),
        Quick::Notes => Command::ToggleNotes,
        Quick::ZoomOut => Command::Zoom(-10),
        Quick::ZoomFit => Command::ZoomFit,
        Quick::ZoomIn => Command::Zoom(10),
        Quick::ThemeColour => Command::NextTheme,
    }
}

/// How many slides of the file the shown deck is made from the first slides of are still loading (`crate::opening`); 0 for any other deck.
fn still_loading(st: &AppState, ed: &Editor) -> usize {
    let opening = st.deck().and_then(|d| d.opening).and_then(|id| st.opening.iter().find(|o| o.id == id));
    opening.map_or(0, |o| crate::opening::loading_more(o.total, ed.deck.slides.len()))
}

/// The SLIDES section: "1 Title", "2 Agenda" ..., the shown slide selected; at most
/// [`nav::MAX_SLIDE_ROWS`] of them, and a row that says how many the list leaves out, and a row that says how many are still loading.
fn slides_section(ed: &Editor, loading: usize) -> Section {
    let (shown, hidden) = nav::rows_for(ed.deck.slides.len());
    let untitled = t("azshow-slide-untitled");
    let mut rows: Vec<Row> = ed
        .deck
        .slides
        .iter()
        .take(shown)
        .enumerate()
        .map(|(i, slide)| {
            let title = slide.title();
            let name = if title.is_empty() {
                t_args("azshow-slide-n", &[("n", Arg::from((i + 1).to_string()))])
            } else {
                t_args("azshow-slide-n-title", &[("n", Arg::from((i + 1).to_string())), ("title", Arg::from(&title))])
            };
            Row {
                tag: nav::slide_tag(i),
                label: nav::row_label(i + 1, &title, &untitled),
                badge: if slide.hidden { t("azshow-slide-hidden") } else { String::new() },
                tooltip: name,
                selected: i == ed.current,
                ..Row::default()
            }
        })
        .collect();
    if hidden > 0 {
        // the cap left some out: say how many (a row nobody can choose)
        rows.push(Row { label: t_args("azshow-slides-more", &[("count", Arg::from(hidden))]), ..Row::default() });
    }
    if loading > 0 {
        // the first slides of a file that is still opening: the rest are on their way (a row nobody can choose)
        rows.push(Row { label: t_args("azshow-slides-loading", &[("count", Arg::from(loading))]), ..Row::default() });
    }
    Section::fixed(t("azshow-slides"), rows)
}

/// The drawer of a phone closes once something was chosen in it; a desktop keeps its sidebar.
fn after_choice(st: &mut AppState) {
    if st.phone && st.sidebar == SidebarState::Expanded {
        st.sidebar = SidebarState::Rail;
    }
}

/// What the report of the open decks asks of the app.
fn on_doc_event(data: &mut RefAny, info: &mut CallbackInfo, event: DocEvent) -> Update {
    let update = match event {
        DocEvent::Switch(index) => commands::run(data, Command::SwitchDeck(index), info),
        DocEvent::New => commands::run(data, Command::OpenBackstage(BackstagePage::Open), info),
        DocEvent::Collab { index, on } => commands::run(data, Command::Collab(index, on), info),
        DocEvent::Menu(index) => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return Update::DoNothing;
            };
            if index >= st.open.len() {
                return Update::DoNothing;
            }
            st.sheet_deck = Some(index);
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

/// A row of the app's own was chosen: a slide shows on the canvas.
fn on_own_row(data: &mut RefAny, info: &mut CallbackInfo, tag: usize) -> Update {
    let Some(index) = nav::slide_of_tag(tag) else {
        return Update::DoNothing;
    };
    let update = commands::run(data, Command::GoToSlide(index), info);
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        after_choice(&mut st);
    }
    update
}

/// Every report of the sidebar: a deck chosen, its collaboration icon or its pie, a long press, a
/// slide, the toggle, a quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        return match Quick::of_tag(event.tag) {
            Some(quick) => {
                let command = match data.downcast_ref::<AppState>() {
                    Some(st) => quick_command(quick, &st),
                    None => return Update::DoNothing,
                };
                commands::run(&mut data, command, &mut info)
            }
            None => match TextTool::of_tag(event.tag) {
                Some(tool) => commands::run(&mut data, Command::Text(tool), &mut info),
                None => Update::DoNothing,
            },
        };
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
