//! File > Template: the look and the layouts of the shown deck, picked from the templates the person added (`show/templates/` of the data
//! folder, `template_store`) and the ones the app brings (`template::builtins`). A template file (`.azshowtpl`) is added here, and an added one
//! is saved as a file to pass on.

use std::collections::HashMap;

use azul::{callbacks::RefAny, dom::Dom};

use crate::{
    app::{AppState, Command},
    backstage::{button, line, pane, primary},
    model::{Deck, PlaceholderRole},
    render::{self, RenderOptions},
    s,
    template::{builtins, Template},
    template_store::{Pick, TemplateSummary},
};

/// The scale of a card's title slide.
const CARD_SCALE: f32 = 0.09;

fn heading(key: &str) -> Dom {
    Dom::create_h3_with_text(s(key)).with_css("margin: 16px 0px 10px 0px; font-size: 1rem; font-weight: normal;")
}

/// A template the app brings: its title slide, and its name as the button that applies it.
fn card(app: &RefAny, template: &Template, taken: bool) -> Dom {
    let mut deck = Deck::new("preview", &template.name, template.theme.clone(), template.size);
    if let Some(body) = deck.slides[0]
        .elements
        .iter_mut()
        .find(|e| e.placeholder == Some(PlaceholderRole::Title))
        .and_then(|e| e.body_mut())
    {
        body.set_text(&template.name);
    }
    let picture = render::slide_dom(&deck, &deck.slides[0], &RenderOptions::still(CARD_SCALE, &HashMap::new()));
    let ring = if taken { "border: 3px solid system:accent;" } else { "border: 3px solid transparent;" };
    Dom::create_div()
        .with_css(format!("display: flex; flex-direction: column; align-items: stretch; margin: 0px 12px 12px 0px; {ring}"))
        .with_child(picture)
        .with_child(button(app, &template.name, Command::TakeTemplate(Pick::Built(template.id.clone()))))
}

/// A template the person added: its name, and the buttons that apply it and save it as a file.
fn row(app: &RefAny, template: &TemplateSummary, taken: bool) -> Dom {
    let weight = if taken { "font-weight: bold;" } else { "" };
    let gap = || Dom::create_div().with_css("width: 12px; flex-shrink: 0;");
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 6px 0px; border-bottom: 1px solid system:separator;")
        .with_child(
            Dom::create_p_with_text(template.name.as_str())
                .with_css(format!("margin: 0px; font-size: 0.9375rem; flex-grow: 1; min-width: 0px; {weight}")),
        )
        .with_child(button(app, "azshow-template-use", Command::TakeTemplate(Pick::Saved(template.id.clone()))))
        .with_child(gap())
        .with_child(button(app, "azshow-template-export", Command::ExportTemplate(template.id.clone())))
}

/// The page.
pub fn page(app: &RefAny, st: &AppState) -> Dom {
    let Some(ed) = st.editor() else {
        return pane(vec![line("azshow-no-deck-open")]);
    };
    let taken = ed.deck.template.as_ref().map(|t| t.id.as_str());
    let mut cards =
        Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-content: flex-start;");
    for template in builtins(ed.deck.size) {
        cards.add_child(card(app, &template, taken == Some(template.id.as_str())));
    }
    let mut parts = vec![Dom::create_div()
        .with_css("display: flex; flex-direction: row;")
        .with_child(primary(app, "azshow-template-add", Command::ImportTemplate))];
    if !st.templates.is_empty() {
        parts.push(heading("azshow-templates-own"));
        parts.extend(st.templates.iter().map(|t| row(app, t, taken == Some(t.id.as_str()))));
    }
    parts.push(heading("azshow-templates-app"));
    parts.push(cards);
    pane(parts)
}

#[cfg(test)]
#[path = "ui_template_test.rs"]
mod ui_template_test;
