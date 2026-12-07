//! The window's sidebar (azul's `Sidebar`), the one AzShow shares with the other document apps:
//! the OPEN DECKS (the tabs: each row with its sync pie and its collaboration icon, a "New or
//! open" row after them) and the SLIDES of the shown deck. Collapsed it is the 18 px rail: the
//! open decks' icons at the top, the quick access (a new slide, the next layout, the next theme
//! colour, the show, undo LAST, nearest to the thumb) at the bottom, then the status slot (the
//! shown deck's save, its slide count) and the toggle.
//!
//! What the rows are and how their tags are told apart is `nav.rs` and azul-appkit's `docs`; the
//! quick access is `quick.rs`; this file turns it into widgets and runs what the sidebar
//! reports. UI only for the sync and the collaboration: the sync kit that would fill them is a
//! TODO.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny, SidebarOnEventCallbackType, Update},
    css::ColorU,
    widgets::{
        PieTone, Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarQuickState, SidebarRow,
        SidebarSection, SidebarState, SidebarStatus, SidebarSurface,
    },
};
use azul_appkit::{
    docs_ui::{self, DocEvent},
    l10n::{label, t, t_args, Arg},
};

use crate::{
    app::{AppState, BackstagePage, Command, NEW_SLIDE_LAYOUT},
    commands,
    editor::Editor,
    ids, limits, nav,
    quick::{Quick, SHOW_QUICK},
};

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
        for status in statuses(st, ed) {
            sidebar = sidebar.with_status(status);
        }
    }
    sidebar
}

/// The sidebar of the window now, with the window's width and the room of its controls.
#[must_use]
pub(crate) fn sidebar(st: &AppState, app: &RefAny, info: &LayoutCallbackInfo) -> Sidebar {
    azul_appkit::frame::sidebar_in_window(build(st, app), info)
}

/// The state of a quick button: a plain button that waits for what it needs (a deck to add a slide
/// to, an edit to undo), disabled with no deck open.
#[must_use]
pub(crate) fn quick_state(quick: Quick, st: &AppState) -> SidebarQuickState {
    let Some(ed) = st.editor() else {
        return SidebarQuickState::Disabled;
    };
    let ready = match quick {
        Quick::NewSlide => limits::can_add_slides(ed.deck.slides.len(), 1),
        Quick::Undo => ed.can_undo(),
        Quick::Layout | Quick::ThemeColour | Quick::Play => true,
    };
    if ready {
        SidebarQuickState::Plain
    } else {
        SidebarQuickState::Disabled
    }
}

/// The rail's quick-access buttons, in the order of [`SHOW_QUICK`] (the last is the nearest to the
/// thumb). The theme colour's button carries a bar of the deck's accent.
fn quick_access(st: &AppState) -> Vec<SidebarQuickAction> {
    SHOW_QUICK
        .iter()
        .map(|quick| {
            let action = SidebarQuickAction::create(label(quick.key()), quick.icon())
                .with_tag(quick.tag())
                .with_state(quick_state(*quick, st));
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

/// The command a tap on a quick button runs: the very command of the ribbon's button.
#[must_use]
pub(crate) fn quick_command(quick: Quick) -> Command {
    match quick {
        Quick::NewSlide => Command::NewSlide(NEW_SLIDE_LAYOUT),
        Quick::Layout => Command::NextLayout,
        Quick::ThemeColour => Command::NextTheme,
        Quick::Play => Command::StartShow { from_current: false },
        Quick::Undo => Command::Undo,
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

/// What the status slot holds: the shown deck's save (a pie) and its slide count (a badge). The
/// slot is the app's data: nothing here is the widget's.
fn statuses(st: &AppState, ed: &Editor) -> Vec<SidebarStatus> {
    let count = ed.deck.slides.len();
    vec![
        docs_ui::sync_status(st.sync_of(st.active)),
        SidebarStatus::badge(label("azshow-status-slides-label"), count.to_string(), PieTone::Accent)
            .with_detail(t_args("azshow-status-slides-detail", &[("count", Arg::from(count))])),
    ]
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
        DocEvent::Status(index) => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return Update::DoNothing;
            };
            let Some(d) = st.open.get(index) else {
                return Update::DoNothing;
            };
            let said = docs_ui::status_notice(&d.editor.deck.title, d.sync(), d.collab);
            st.message = said;
            Update::RefreshDom
        }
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
            Some(quick) => commands::run(&mut data, quick_command(quick), &mut info),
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
