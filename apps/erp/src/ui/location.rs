//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): the module (and,
//! on a record's page or in a form, the list the record belongs to) as the parent line of links,
//! the page's name - or the record's - big and bold under it. The old File menu is gone: its
//! pages (the Options and the About, which the kit's settings page holds) are behind the `...`
//! beside the name. There is no pen: a record is renamed in its form, not in the title.

use azul::{
    callbacks::LocationOnEventCallbackType,
    prelude::*,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind},
};
use azul_appkit::{
    l10n::{self, t},
    ui as kit,
};

use super::{detail, with_erp, Erp};
use crate::views::ViewKind;

/// What the location says: the parent line (a crumb each: its words and the tag of the sidebar row
/// of the page it goes to) and the name under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub parents: Vec<(String, usize)>,
    pub name: String,
}

/// The place of a page named `name` in module `module` (its words and the tag of its first page),
/// below `list` (its words and the tag of its page) when the page is a record or a form of a list.
/// A list whose words are the page's own is not said twice.
#[must_use]
pub(crate) fn place_of(module: (&str, usize), list: Option<(&str, usize)>, name: &str) -> Place {
    let mut parents = vec![(module.0.to_string(), module.1)];
    if let Some((words, tag)) = list {
        if !words.is_empty() && words != name && words != module.0 {
            parents.push((words.to_string(), tag));
        }
    }
    Place {
        parents,
        name: name.to_string(),
    }
}

/// The tag of the crumb of the page `at` (an index into the catalog's pages): the crumb is found
/// again whatever the sidebar's filter shows.
const fn crumb_tag(at: usize) -> usize {
    at + 1
}

/// The path of the page a crumb's tag stands for.
pub(crate) fn crumb_path(s: &Erp, tag: usize) -> Option<String> {
    s.state.catalog.pages.get(tag.checked_sub(1)?).map(|page| page.path.clone())
}

/// The place the window shows now.
fn place(s: &Erp) -> Place {
    let catalog = &s.state.catalog;
    let current = catalog.page_of(&s.state.views, &s.state.page);
    let page = current.and_then(|at| catalog.pages.get(at).map(|page| (at, page)));
    // the group's words and its first page the user may see; the page's words
    let (module_words, module_tag, list_words, list_tag) = match page {
        Some((at, page)) => {
            let group = catalog.groups.get(page.group).map_or("", |g| g.id.as_str());
            let first = catalog
                .visible_groups(&s.state.views, s.access.permissions())
                .into_iter()
                .find(|(g, _)| *g == page.group)
                .and_then(|(_, pages)| pages.first().copied())
                .unwrap_or(at);
            (
                l10n::named(crate::ABOUT.name, "group", group),
                crumb_tag(first),
                s.state.labels.get(&page.key),
                crumb_tag(at),
            )
        }
        None => (t("azerp-module-assets"), crumb_tag(0), String::new(), crumb_tag(0)),
    };
    let list = Some((list_words.as_str(), list_tag));
    // a form open over the page: its own title under the list
    if let Some(draft) = &s.state.form {
        if let Some(view) = s.state.views.view(&draft.view) {
            let name = view.title(&s.state.labels, draft.editing);
            return place_of((module_words.as_str(), module_tag), list, &name);
        }
    }
    let Some(route) = s.state.route() else {
        return place_of((module_words.as_str(), module_tag), None, &module_words);
    };
    let name = match route.view.kind {
        ViewKind::Detail if route.view.kind_of_records().is_some() => detail::title_of(s, route.view, &route.params),
        _ => route.view.title(&s.state.labels, false),
    };
    match route.view.kind {
        // a record, the depreciation run and the import start from a list
        ViewKind::Detail | ViewKind::Wizard | ViewKind::Custom => {
            place_of((module_words.as_str(), module_tag), list, &name)
        }
        _ => place_of((module_words.as_str(), module_tag), None, &name),
    }
}

/// The location block of the File tab.
pub(crate) fn location(s: &Erp, app: &RefAny) -> Dom {
    let place = place(s);
    let mut bar = LocationBar::create(place.name.as_str())
        .with_editable(false)
        .with_more(true)
        .with_form(super::frame::form_for(s.phone))
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType);
    for (words, tag) in &place.parents {
        bar = bar.with_parent(LocationCrumb::create(words.as_str(), *tag));
    }
    bar.dom()
}

/// The block's reports: a crumb shows its page, `...` opens File's old pages (the settings).
extern "C" fn on_location(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: LocationEvent,
) -> Update {
    match event.kind {
        LocationEventKind::CrumbClicked => with_erp(&mut data, &mut info, |s, _| {
            if let Some(path) = crumb_path(s, event.tag) {
                s.state.leave_for(&path);
                println!("AZERP_PAGE {}", s.state.page);
            }
        }),
        LocationEventKind::MoreClicked => with_erp(&mut data, &mut info, |s, _| {
            kit::open_settings(&s.kit, None);
        }),
        // no pen: nothing is edited here
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "location_test.rs"]
mod location_test;
