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
    css::ColorU,
    widgets::{
        Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarQuickState, SidebarRow, SidebarSection, SidebarState,
        SidebarSurface, SidebarToolPlace,
    },
};
use azul_appkit::{
    docs_ui::{self, DocEvent},
    l10n::{label, t, t_args, Arg},
};

use crate::{
    app::{AppState, BackstagePage, Command, View},
    commands,
    editor::Editor,
    ids, nav,
    quick::{next_view, Quick, SHOW_QUICK, TOOLS},
};

/// How many buttons of the sidebar are the app's own and stay at any height of a phone's window: all six.
const OWN_QUICK: usize = TOOLS;

/// The icon of an open deck's row: with `azul-appkit/haiku-icons`, flora draws a picture frame for it.
const DECK_ICON: &str = "slideshow";

/// The sidebar of the window, as the app's state asks for it (what the widgets need to know of the
/// window itself is added by [`sidebar`]).
#[must_use]
pub(crate) fn build(st: &AppState, app: &RefAny) -> Sidebar {
    let mut sidebar = Sidebar::create()
        .with_section(docs_ui::documents_section(&st.doc_rows(), DECK_ICON, &t("azshow-presentation")))
        .with_quick_access(quick_access(st))
        .with_label(label("azshow-sidebar-label"))
        .with_state(st.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_dom_id(ids::SIDEBAR)
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    if let Some(ed) = st.editor() {
        sidebar = sidebar.with_section(slides_section(ed, still_loading(st, ed)));
    }
    sidebar
}

/// The sidebar of the window now, with the window's width and the room of its controls.
#[must_use]
pub(crate) fn sidebar(st: &AppState, app: &RefAny, info: &LayoutCallbackInfo) -> Sidebar {
    let sidebar = azul_appkit::rail_budget::fit(build(st, app), OWN_QUICK, st.phone, "AzShow", &st.rail_note, info);
    azul_appkit::frame::sidebar_in_window(sidebar, info)
}

/// The state of a tool: dimmed with no deck open. The view switch is lit while a view other than Normal is shown, the notes toggle
/// while the pane holds the notes; the others are plain buttons.
#[must_use]
pub(crate) fn quick_state(quick: Quick, st: &AppState) -> SidebarQuickState {
    if st.editor().is_none() {
        return SidebarQuickState::Disabled;
    }
    let lit = |on: bool| if on { SidebarQuickState::On } else { SidebarQuickState::Off };
    match quick {
        Quick::ViewSwitch => lit(st.view != View::Normal),
        Quick::Notes => lit(st.pane_holds_notes()),
        Quick::ZoomOut | Quick::ZoomFit | Quick::ZoomIn | Quick::ThemeColour => SidebarQuickState::Plain,
    }
}

/// Where a tool shows: the view switch and the notes toggle in the rail and in the tools zone, the rest in the tools zone only.
#[must_use]
pub(crate) const fn quick_place(quick: Quick) -> SidebarToolPlace {
    match quick {
        Quick::ViewSwitch | Quick::Notes => SidebarToolPlace::Both,
        Quick::ZoomOut | Quick::ZoomFit | Quick::ZoomIn | Quick::ThemeColour => SidebarToolPlace::Zone,
    }
}

/// The tools of the sidebar, in the order of [`SHOW_QUICK`]. The view switch draws the view the next tap goes to; the theme colour's
/// button carries a bar of the deck's accent.
fn quick_access(st: &AppState) -> Vec<SidebarQuickAction> {
    SHOW_QUICK
        .iter()
        .map(|quick| {
            let action = SidebarQuickAction::create(label(quick.key(st.view)), quick.icon(st.view))
                .with_tag(quick.tag())
                .with_state(quick_state(*quick, st))
                .with_place(quick_place(*quick));
            match (quick, st.editor()) {
                (Quick::ThemeColour, Some(ed)) => {
                    let c = ed.deck.theme.colors.accent;
                    action.with_swatch(ColorU {
                        r: c.r,
                        g: c.g,
                        b: c.b,
                        a: c.a,
                    })
                }
                _ => action,
            }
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
fn slides_section(ed: &Editor, loading: usize) -> SidebarSection {
    let (shown, hidden) = nav::rows_for(ed.deck.slides.len());
    let untitled = t("azshow-slide-untitled");
    let mut rows: Vec<SidebarRow> = ed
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
            let mut row = SidebarRow::create(nav::row_label(i + 1, &title, &untitled))
                .with_tag(nav::slide_tag(i))
                .with_selected(i == ed.current)
                .with_tooltip(name);
            if slide.hidden {
                row = row.with_badge(t("azshow-slide-hidden"));
            }
            row
        })
        .collect();
    if hidden > 0 {
        // the cap left some out: say how many (a row nobody can choose)
        rows.push(SidebarRow::create(t_args("azshow-slides-more", &[("count", Arg::from(hidden))])));
    }
    if loading > 0 {
        // the first slides of a file that is still opening: the rest are on their way (a row nobody can choose)
        rows.push(SidebarRow::create(t_args("azshow-slides-loading", &[("count", Arg::from(loading))])));
    }
    SidebarSection::create(label("azshow-slides")).with_rows(rows)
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
            None => Update::DoNothing,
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
