//! The place as a page: the repository's tabs, and under them the view of the screen shown. An
//! app puts this into its own window or editor area and gives it a [`Bound`] whose handler calls
//! [`crate::place::Place::act`].
//!
//! Two states take the views' place. Several fitting accounts are a question with one button per
//! account (the "Choose..." of the Git page, picture 04). A repository that could not be opened is
//! the source strip and the sentence for the error, with a button that looks again.

use azul::{
    dom::AccessibilityRole, prelude::*, str::String as AzString, vec::DomVec, widgets::Button,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{accounts::AccountId, model::ItemKind};

use crate::{
    action::{Action, Bound},
    actions::actions_dom,
    code::{card_css, code_dom, muted, notice},
    compose::compose_dom,
    commit::commit_dom,
    commits::commits_dom,
    errors::error_text,
    items::items_dom,
    page::page_dom,
    place::{Place, Screen},
    strip::strip_dom,
    tabs::RepoTab,
};

/// The tabs this place has screens for (Insights is not built).
static TABS: [RepoTab; 4] = [
    RepoTab::Code,
    RepoTab::Issues,
    RepoTab::Pulls,
    RepoTab::Actions,
];

/// The tabs of a place that reads the copy in the repository's own refs: it holds issues and pull
/// requests only.
static COPY_TABS: [RepoTab; 2] = [RepoTab::Issues, RepoTab::Pulls];

/// The login in an account id (`github.com:mia-k`).
fn login_of(id: &AccountId) -> String {
    id.as_str()
        .split_once(':')
        .map_or_else(|| id.as_str().to_string(), |(_, login)| login.to_string())
}

/// The row of tabs under the title, the selected one filled.
#[must_use]
pub fn tabs_dom(selected: RepoTab, bound: &Bound) -> Dom {
    tabs_of(&TABS, selected, bound)
}

fn tabs_of(tabs: &[RepoTab], selected: RepoTab, bound: &Bound) -> Dom {
    let pills: Vec<Dom> = tabs
        .iter()
        .map(|tab| {
            let on = *tab == selected;
            let css = if on {
                "padding: 6px 14px; margin-right: 6px; border-radius: 8px; font-weight: bold; background: system:accent; color: system:selection-text;"
            } else {
                "padding: 6px 14px; margin-right: 6px; border-radius: 8px;"
            };
            let label = tab.label(None, false);
            let pill = pieces::text(label.clone()).with_css(css);
            bound.clickable(pill, &label, AccessibilityRole::PageTab, Action::Tab(*tab))
        })
        .collect();
    pieces::flex_row("padding: 8px 16px; flex-shrink: 0;", pills)
}

/// The line under the tabs that changes where the lists are read from: "Read the copy in this
/// repository" while the host answers, "Read from the host" while the copy does. Nothing where the
/// app cannot read a copy.
fn mode_dom(place: &Place, bound: &Bound) -> Option<Dom> {
    let (key, action) = if place.use_copy {
        ("azforge-copy-leave", Action::UseHost)
    } else if place.copy_offered {
        ("azforge-copy-use", Action::UseCopy)
    } else {
        return None;
    };
    Some(pieces::flex_row(
        "padding: 0px 16px 6px 16px; flex-shrink: 0;",
        vec![Button::create(AzString::from(t(key)))
            .with_on_click(bound.data_for(action), crate::action::on_click)
            .dom()],
    ))
}

/// The question that several accounts fit: one button per account.
fn ask_dom(place: &Place, ids: &[AccountId], bound: &Bound) -> Dom {
    let repo = format!("{}/{}", place.repo.owner, place.repo.name);
    let mut rows: Vec<Dom> = vec![
        pieces::text(t("azforge-place-ask-title"))
            .with_css("font-weight: bold; font-size: 16px; display: block;"),
        muted(t_args(
            "azforge-place-ask-body",
            &[("repo", Arg::from(repo.as_str()))],
        ))
        .with_css("display: block; margin: 4px 0 12px 0;"),
    ];
    for id in ids {
        let login = login_of(id);
        let label = t_args(
            "azforge-place-ask-use",
            &[("login", Arg::from(login.as_str()))],
        );
        rows.push(
            Button::create(AzString::from(label))
                .with_on_click(
                    bound.data_for(Action::PickAccount(id.clone())),
                    crate::action::on_click,
                )
                .dom()
                .with_css("margin-bottom: 6px;"),
        );
    }
    Dom::create_div()
        .with_css(format!(
            "{} padding: 16px; margin: 16px; max-width: 480px;",
            card_css()
        ))
        .with_children(DomVec::from_vec(rows))
}

/// The tabs and the screen shown. `wide` is the window's width class; `now_ms` is the time the
/// "updated 12 s ago" of the strip counts from.
#[must_use]
pub fn place_dom(place: &Place, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let content = if let Some(ids) = &place.ask {
        ask_dom(place, ids, bound)
    } else if let Some(error) = &place.problem {
        pieces::column(
            "padding: 10px 16px;",
            vec![
                strip_dom(&place.source, now_ms),
                notice(&error_text(error), bound),
            ],
        )
    } else {
        match place.screen {
            Screen::Code => code_dom(&place.code, now_ms, wide, bound),
            Screen::Commits => commits_dom(&place.commits, now_ms, wide, bound),
            Screen::Commit => commit_dom(&place.commit, now_ms, wide, bound),
            Screen::Issues | Screen::Pulls => {
                let here = if matches!(place.screen, Screen::Issues) { ItemKind::Issue } else { ItemKind::Change };
                match &place.compose {
                    Some(form) if form.kind == here => compose_dom(form, &place.source, now_ms, bound),
                    _ => items_dom(&place.items, now_ms, wide, bound),
                }
            }
            Screen::Issue(_) | Screen::Pull(_) => page_dom(&place.page, now_ms, wide, bound),
            Screen::Actions => actions_dom(&place.actions, now_ms, wide, bound),
        }
    };
    let tabs = if place.use_copy {
        tabs_of(&COPY_TABS, place.screen.tab(), bound)
    } else {
        tabs_dom(place.screen.tab(), bound)
    };
    let mut page = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(tabs);
    if let Some(mode) = mode_dom(place, bound) {
        page = page.with_child(mode);
    }
    page.with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto;")
            .with_child(content),
    )
}

#[cfg(test)]
#[path = "place_view_test.rs"]
mod place_view_test;
