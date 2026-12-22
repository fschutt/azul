//! The location block of the ribbon's File tab (azul's `LocationBar`): the notebook trail over the
//! title of the page in the main view, big and bold. The page's title is its first line, so there is
//! no pen; a `(?)` after it holds what is ABOUT the page and would be an info dump by default - its
//! info, its tags, its links - one small popover each; `...` holds File's old items (`ui_more.rs`).
//!
//! With no page open the block names the section the sidebar shows (a notebook, a tag, All notes).
//!
//! The Home tab shows the band (azlin-appkit's `HomeBand`), the same rows as in the other document apps:
//!
//! - the title of the page, or the name of the shown section, big (two lines on a phone, the second ending in an ellipsis);
//! - the bar, which searches the pages and takes `/commands` (`ui_bar.rs`).
//!
//! There is no small line over the title: the notebooks above the page are the crumbs of the File tab, and the library's page count is
//! the status line's.
//!
//! At the side of the rows stand four buttons of one size in a grid of two by two: a new page, undo, bold and a checklist.
//! On a desktop the groups of the Home tab follow the band. On a phone the band is the whole tab.

use azul::{
    callbacks::{ButtonOnClickCallbackType, LocationOnEventCallbackType},
    prelude::*,
    widgets::{
        Button, ButtonType, LocationBar, LocationCrumb, LocationEvent, LocationEventKind, PreviewDetail, RichBlockKind, RichCheck,
        RichFormat, RichTextCommand,
    },
};
use azul_appkit::{
    command_bar::command_bar,
    edit_line::band_button,
    home_band::{HomeBand, Row, LEAD_PX},
    l10n::{label, t, t_args, Arg},
};

use crate::{
    actions::{self, action_ref, on_action, Action},
    ids,
    model::{self, Note, Scope},
    nav::{self, NavTarget},
    ui, ui_frame, ui_more, ui_sidebar, with_state, AppState, Sheet,
};

/// The most links the (?) lists; a page with more says how many it leaves out.
pub(crate) const MAX_LINKS: usize = 50;

/// What the block says: the trail (`(name, path)` of each notebook from the outermost) and the
/// big name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub trail: Vec<(String, String)>,
    pub name: String,
}

/// The place of the window: the open page under its notebooks, else the shown section.
#[must_use]
pub(crate) fn place_of(open: Option<(&str, &str)>, scope: &Scope, scope_label: &str) -> Place {
    match (open, scope) {
        // the page: its notebooks, its title
        (Some((title, notebook)), _) => Place {
            trail: nav::path_crumbs(notebook),
            name: title.to_string(),
        },
        // no page: the shown notebook under the ones above it, or the library row / the tag
        (None, Scope::Notebook(path)) => {
            let mut trail = nav::path_crumbs(path);
            let name = trail.pop().map_or_else(|| scope_label.to_string(), |(name, _)| name);
            Place { trail, name }
        }
        (None, _) => Place {
            trail: Vec::new(),
            name: scope_label.to_string(),
        },
    }
}

/// The links of a page's text, in order, each once; one more than [`MAX_LINKS`] at most (so that the
/// (?) can say there are more).
#[must_use]
pub(crate) fn links_of(note: &Note) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for block in note.doc.blocks.iter() {
        for run in block.runs.iter() {
            if let Some(link) = run.link.clone().into_option() {
                let url = link.as_str();
                if !out.iter().any(|u| u == url) {
                    out.push(url.to_string());
                    if out.len() > MAX_LINKS {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// The window's place now.
fn place(s: &AppState) -> Place {
    let title = s.open_note().map(model::Note::shown_title);
    let open = title.as_deref().zip(s.open_note().map(model::Note::home_notebook));
    place_of(open, &s.query.scope, &s.query.scope.label())
}

/// The location block of the File tab; while File's page is the body of the window (`window_width` wide) the bar's line stands under it
/// and searches the page's settings.
pub(crate) fn location(s: &AppState, app: &RefAny, window_width: f32) -> Dom {
    let place = place(s);
    let notebooks = ui_sidebar::notebook_rows(s);
    let mut bar = LocationBar::create(place.name.as_str())
        .with_editable(false)
        .with_more(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType);
    for (name, path) in &place.trail {
        // a crumb that is no notebook of the library any more (the path of a trashed page) goes nowhere
        let tag = notebooks
            .iter()
            .position(|n| &n.path == path)
            .map_or(0, |i| nav::tag_of(NavTarget::Notebook(i)));
        let name = if path == model::DEFAULT_NOTEBOOK { model::notebook_label(path) } else { name.clone() };
        bar = bar.with_parent(LocationCrumb::create(name.as_str(), tag));
    }
    if let Some(note) = s.open_note() {
        bar = bar
            .with_detail(PreviewDetail::create(label("aznotes-page-info"), info_dom(note)).with_icon("info"))
            .with_detail(PreviewDetail::create(label("aznotes-page-tags"), tags_dom(note, app)).with_icon("sell"))
            .with_detail(PreviewDetail::create(label("aznotes-page-links"), links_dom(note, app)).with_icon("link"));
    }
    let block = bar.dom();
    if !ui::pages_shown(s) {
        return block;
    }
    // while File's page is the body, the band's line searches the names of the pages and of their settings
    azul_appkit::pages_view::location_with_search(block, command_bar::<AppState>(app, s, window_width))
}

/// One button of the band: it runs `action`. With no page open the ones that need a page say why they are idle.
fn band_action(app: &RefAny, icon: &str, name: &str, action: Action, toggled: Option<bool>, needs_page: Option<&str>, phone: bool) -> Dom {
    band_button(icon, name, action_ref(app, action), on_action as ButtonOnClickCallbackType, toggled, needs_page, phone)
}

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
#[must_use]
pub(crate) fn band(s: &AppState, app: &RefAny, phone: bool, window_width: f32) -> Dom {
    let place = place(s);
    let has_page = s.open_note().is_some();
    let idle = (!has_page).then_some("aznotes-no-note-open");
    let bold = has_page && s.editor.is_current_format(RichFormat::Bold);
    let checklist = has_page && s.editor.is_current_kind(RichBlockKind::Check(RichCheck { indent: 0, checked: false }));
    let band = HomeBand::create(
        ids::BAND.as_str(),
        Row::Hidden,
        Row::Text(place.name),
        command_bar::<AppState>(app, s, window_width),
    )
    .with_buttons(vec![
        band_action(app, "note_add", "aznotes-new-page", Action::NewPage, None, None, phone),
        band_action(app, "undo", "aznotes-undo", Action::Command(RichTextCommand::Undo), None, idle, phone),
        band_action(app, "format_bold", "aznotes-tool-bold", actions::format(RichFormat::Bold), Some(bold), idle, phone),
        band_action(app, "checklist", "aznotes-tool-checklist", actions::checklist(), Some(checklist), idle, phone),
    ])
    .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

/// A line of a popover: a name and what it says.
fn fact(name: &str, value: &str) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; gap: 8px; font-size: 0.75rem;")
        .with_child(
            Dom::create_span_with_text(name).with_css("flex-shrink: 0; min-width: 4.5rem; color: system:secondary-text;"),
        )
        .with_child(Dom::create_span_with_text(value).with_css("flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;"))
}

/// Behind the first (?): when the page was made and edited, where it is, how long it is.
fn info_dom(note: &Note) -> Dom {
    let offset = AppState::utc_offset();
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px;")
        .with_child(fact(&t("aznotes-info-edited"), &model::long_date(note.meta.modified, offset)))
        .with_child(fact(&t("aznotes-info-created"), &model::long_date(note.meta.created, offset)))
        .with_child(fact(&t("aznotes-info-in"), &model::place_label(note.home_notebook())))
        .with_child(fact(&t("aznotes-info-size"), &model::status_text(note)));
    if note.meta.pinned {
        column.add_child(fact(&t("aznotes-info-pinned"), &t("aznotes-yes")));
    }
    if note.is_trashed() {
        column.add_child(fact(&t("aznotes-info-trash"), &t("aznotes-yes")));
    }
    column
}

/// Behind the second (?): the page's tags, each a link to the tag's pages; where there are none,
/// how to make one.
fn tags_dom(note: &Note, app: &RefAny) -> Dom {
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; align-items: flex-start; gap: 2px;");
    if note.meta.tags.is_empty() {
        column.add_child(Dom::create_span_with_text(t("aznotes-no-tags")).with_css("font-size: 0.75rem;"));
        return column;
    }
    for tag in &note.meta.tags {
        column.add_child(
            Button::with_type(format!("#{tag}"), ButtonType::Link)
                .with_on_click(action_ref(app, Action::ShowTag(tag.clone())), on_action as ButtonOnClickCallbackType)
                .dom(),
        );
    }
    column
}

/// Behind the third (?): the page's links, each opens in the system's handler; where there are
/// none, how to make one.
fn links_dom(note: &Note, app: &RefAny) -> Dom {
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; align-items: flex-start; gap: 2px;");
    let links = links_of(note);
    if links.is_empty() {
        column.add_child(Dom::create_span_with_text(t("aznotes-no-links")).with_css("font-size: 0.75rem;"));
        return column;
    }
    let shown = links.len().min(MAX_LINKS);
    for url in &links[..shown] {
        column.add_child(
            Button::with_type(url.as_str(), ButtonType::Link)
                .with_on_click(action_ref(app, Action::OpenLink(url.clone())), on_action as ButtonOnClickCallbackType)
                .dom(),
        );
    }
    if links.len() > MAX_LINKS {
        column.add_child(
            Dom::create_span_with_text(t_args("aznotes-more-links", &[("count", Arg::from(links.len() - MAX_LINKS))]))
                .with_css("font-size: 0.75rem;"),
        );
    }
    column
}

/// The block's reports: a notebook's crumb shows that notebook, `...` opens File's old items.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    match event.kind {
        LocationEventKind::CrumbClicked => with_state(&mut data, &mut info, |s, info, app| {
            let Some(NavTarget::Notebook(i)) = nav::target_of(event.tag) else {
                return Update::DoNothing;
            };
            let Some(path) = ui_sidebar::notebook_rows(s).get(i).map(|n| n.path.clone()) else {
                return Update::DoNothing;
            };
            ui::show_scope(info, app, s, Scope::Notebook(path));
            Update::RefreshDom
        }),
        // File's old items, as the File tab opened them
        LocationEventKind::MoreClicked => with_state(&mut data, &mut info, |s, info, app| {
            if ui_frame::phone_now(s) {
                s.sheet = Some(Sheet::File);
            } else {
                ui_more::open_menu(info, app, s);
            }
            Update::RefreshDom
        }),
        // no pen: nothing is edited here
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;
