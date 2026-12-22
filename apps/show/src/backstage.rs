//! The File pages, inside the frame (`azul_appkit::pages_view`): FILE is the selected pill, the strip and the gold line stay on
//! screen above them, and there is no title bar of their own. Info, New (the theme picker with live previews, colour variant,
//! fonts, slide size), Open (the decks under `show/`, the sample deck, a `.show` file from anywhere), Save, Export (PDF, a `.show`
//! copy, a PowerPoint file, Markdown, the slide as a picture, into `show/exports/`), Template (`ui_template`), Close, Options (azlin-appkit's settings page, the page itself while the
//! settings are open: the app theme and the mode, remembered; the data folder; the shortcuts table) and About (the standard About
//! box). The `...` of the File tab's location opens Info; the sidebar's "New or open" row and the location's "Presentations"
//! crumb open Open. The band's search line narrows the list to the pages (and settings) that hold its words.

use std::collections::HashMap;

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, RefAny, SegmentedOnChangeCallbackType, StandardDialogOnEventCallbackType, Update,
    },
    dom::Dom,
    shells::ShellEmptyState,
    vec::StringVec,
    widgets::{AboutDialog, Button, ButtonType, Segmented, SegmentedState, StandardDialogEvent},
};

use azul_appkit::{
    l10n::{named_key, t_args, Arg},
    pages_view::{found_pages, pages_view, Page, SETTINGS_TERMS},
};

use crate::{
    app::{command, AppState, BackstagePage, Command, Export, Screen},
    ids,
    l10n::word,
    s,
    commands::on_command,
    model::{Deck, FontScheme, PlaceholderRole, SlideSize},
    render::{self, RenderOptions},
    themes,
};

fn strings(items: &[&str]) -> StringVec {
    azul_appkit::l10n::labels(items)
}

pub(crate) fn button(app: &RefAny, label: &str, cmd: Command) -> Dom {
    Button::create(s(label))
        .with_on_click(command(app, cmd), on_command as ButtonOnClickCallbackType)
        .dom()
}

pub(crate) fn primary(app: &RefAny, label: &str, cmd: Command) -> Dom {
    Button::create(s(label))
        .with_button_type(ButtonType::Primary)
        .with_on_click(command(app, cmd), on_command as ButtonOnClickCallbackType)
        .dom()
}

fn heading(text: &str) -> Dom {
    Dom::create_h2_with_text(s(text)).with_css("margin: 0px 0px 16px 0px; font-size: 1.625rem; font-weight: normal;")
}

pub(crate) fn line(text: &str) -> Dom {
    Dom::create_p_with_text(s(text)).with_css("margin: 0px 0px 8px 0px; font-size: 0.8125rem;")
}

/// The content of a page: the pages view gives it its padding and its scroll.
pub(crate) fn pane(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; padding: 0px;")
        .with_children(children)
}

/// What a segmented control in the backstage sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Segment {
    Variant,
    Fonts,
    Size,
}

struct SegmentData {
    app: RefAny,
    segment: Segment,
}

extern "C" fn on_segment(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let (mut app, segment) = match data.downcast_ref::<SegmentData>() {
        Some(d) => (d.app.clone(), d.segment),
        None => return Update::DoNothing,
    };
    let i = state.selected_index;
    let cmd = match segment {
        Segment::Variant => Command::NewVariant(i),
        Segment::Fonts => Command::NewFonts(i),
        Segment::Size => Command::NewSize(if i == 1 { SlideSize::Standard } else { SlideSize::Wide }),
    };
    crate::commands::run(&mut app, cmd, &mut info)
}

fn segmented(app: &RefAny, segment: Segment, labels: &[&str], selected: usize) -> Dom {
    Segmented::create(strings(labels))
        .with_selected_index(selected)
        .with_on_change(
            RefAny::new(SegmentData {
                app: app.clone(),
                segment,
            }),
            on_segment as SegmentedOnChangeCallbackType,
        )
        .dom()
}

/// The About box's OK: back from the File pages.
extern "C" fn on_about_event(mut data: RefAny, mut info: CallbackInfo, _event: StandardDialogEvent) -> Update {
    crate::commands::run(&mut data, Command::CloseBackstage, &mut info)
}

/// A theme's card on File > New: a live title slide in the theme, its name.
fn theme_card(app: &RefAny, st: &AppState, index: usize, name: &str) -> Dom {
    let theme = themes::theme(index, st.new_variant, st.new_fonts);
    let mut deck = Deck::new("preview", name, theme, st.new_size);
    if let Some(body) = deck.slides[0]
        .elements
        .iter_mut()
        .find(|e| e.placeholder == Some(PlaceholderRole::Title))
        .and_then(|e| e.body_mut())
    {
        body.set_text(name);
    }
    let media = HashMap::new();
    let scale = 0.1;
    let picture = render::slide_dom(&deck, &deck.slides[0], &RenderOptions::still(scale, &media));
    // The theme's accents under its title slide (as PowerPoint's New shows
    // them): the grounds of the paper variants alone look alike.
    let colors = &deck.theme.colors;
    let mut accents = render::content(Dom::create_div().with_css("display: flex; flex-direction: row; height: 6px;"));
    for c in [colors.accent, colors.accent2, colors.accent3, colors.title] {
        accents.add_child(Dom::create_div().with_css(format!("flex-grow: 1; background: {};", render::css_color(c))));
    }
    // The chosen theme's ring: PowerPoint's orange; under flora the stone (AzShow's red spin).
    let ring = if st.new_theme == index {
        "border: 3px solid #d24726; @theme(flora) { border: 3px solid system:accent; }"
    } else {
        "border: 3px solid transparent;"
    };
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; align-items: stretch; margin: 0px 16px 16px 0px; {ring}"
        ))
        .with_child(picture)
        .with_child(accents)
        .with_child(button(app, name, Command::NewTheme(index)))
}

fn new_page(app: &RefAny, st: &AppState) -> Dom {
    let mut cards = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-content: flex-start;");
    for (i, name) in themes::names().iter().enumerate() {
        cards.add_child(theme_card(app, st, i, name));
    }
    let fonts: Vec<String> = FontScheme::all().into_iter().map(|f| f.name).collect();
    let font_labels: Vec<&str> = fonts.iter().map(String::as_str).collect();
    let row = |label: &str, control: Dom| {
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; margin: 0px 0px 10px 0px;")
            .with_child(Dom::create_p_with_text(s(label)).with_css("margin: 0px 12px 0px 0px; width: 90px; font-size: 0.8125rem;"))
            .with_child(control)
    };
    pane(vec![
        cards,
        row("azshow-variant", segmented(app, Segment::Variant, &themes::VARIANTS, st.new_variant)),
        row("azshow-fonts", segmented(app, Segment::Fonts, &font_labels, st.new_fonts)),
        row(
            "azshow-slide-size",
            segmented(
                app,
                Segment::Size,
                &["azshow-size-widescreen-16-9", "azshow-size-standard-4-3"],
                usize::from(st.new_size == SlideSize::Standard),
            ),
        ),
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin: 8px 0px 0px 0px;")
            .with_child(primary(app, "azshow-create", Command::NewDeck))
            .with_child(Dom::create_div().with_css("width: 12px;"))
            .with_child(button(app, "azshow-open-sample", Command::OpenSample)),
    ])
}

fn open_page(app: &RefAny, st: &AppState) -> Dom {
    let mut list = Dom::create_div().with_css("display: flex; flex-direction: column;");
    if st.decks.is_empty() {
        list.add_child(
            ShellEmptyState::create(s("azshow-no-decks"))
                .with_icon(s("slideshow"))
                .with_detail(s(&t_args(
                    "azshow-decks-saved-under",
                    &[("folder", Arg::from(st.data_root.join("show").display().to_string()))],
                )))
                .with_action_label(s("azshow-open-sample"))
                .with_on_action(command(app, Command::OpenSample), on_command as ButtonOnClickCallbackType)
                .dom(),
        );
    }
    for deck in &st.decks {
        list.add_child(
            Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: row; align-items: center; padding: 6px 0px; \
                     border-bottom: 1px solid #c8c8c8; @theme(flora) { border-bottom: 1px solid \
                     system:separator; }",
                )
                .with_child(
                    Dom::create_div()
                        .with_css("display: flex; flex-direction: column; flex-grow: 1;")
                        .with_child(Dom::create_p_with_text(deck.title.as_str()).with_css("margin: 0px; font-size: 0.9375rem;"))
                        .with_child(
                            Dom::create_p_with_text(t_args(
                                "azshow-deck-row",
                                &[("count", Arg::from(deck.slides)), ("path", Arg::from(format!("show/{}", deck.id)))],
                            ))
                                .with_css("margin: 0px; font-size: 0.6875rem;"),
                        ),
                )
                .with_child(button(app, "azshow-open", Command::OpenDeck(deck.id.clone()))),
        );
    }
    pane(vec![
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin: 0px 0px 12px 0px;")
            .with_child(button(app, "azshow-refresh", Command::RefreshDecks))
            .with_child(Dom::create_div().with_css("width: 12px;"))
            .with_child(button(app, "azshow-sample-deck", Command::OpenSample))
            .with_child(Dom::create_div().with_css("width: 12px;"))
            .with_child(button(app, "azshow-open-file", Command::ImportDeck)),
        list,
    ])
}

fn info_page(app: &RefAny, st: &AppState) -> Dom {
    let Some(ed) = st.editor() else {
        return pane(vec![
            line("azshow-no-deck-open"),
            button(app, "azshow-backstage-new", Command::OpenBackstage(BackstagePage::New)),
        ]);
    };
    let path = st.data_root.join("show").join(&ed.deck.id).join("deck.json");
    pane(vec![
        heading(&ed.deck.title),
        line(&t_args(
            "azshow-info-slides",
            &[("count", Arg::from(ed.deck.slides.len())), ("size", Arg::from(word("size", ed.deck.size.label())))],
        )),
        line(&t_args(
            "azshow-info-theme",
            &[("theme", Arg::from(&ed.deck.theme.name)), ("fonts", Arg::from(&ed.deck.theme.fonts.name))],
        )),
        line(&t_args("azshow-info-file", &[("file", Arg::from(path.display().to_string()))])),
        line(if ed.dirty { "azshow-info-changed" } else { "azshow-info-saved" }),
        Dom::create_div().with_css("height: 8px;"),
        primary(app, "azshow-backstage-save", Command::Save),
    ])
}

fn export_page(app: &RefAny, st: &AppState) -> Dom {
    pane(vec![
        line("azshow-export-pdf-about"),
        primary(app, "azshow-create-pdf", Command::ExportPdf),
        Dom::create_div().with_css("height: 20px;"),
        line("azshow-export-deck-about"),
        button(app, "azshow-save-copy", Command::ExportOf(st.active, Export::Deck)),
        Dom::create_div().with_css("height: 20px;"),
        line("azshow-export-pptx-about"),
        button(app, "azshow-export-pptx", Command::ExportOf(st.active, Export::Pptx)),
        button(app, "azshow-save-copy-pptx", Command::SaveCopyPptx),
        Dom::create_div().with_css("height: 20px;"),
        line("azshow-export-markdown-about"),
        button(app, "azshow-export-markdown", Command::ExportOf(st.active, Export::Markdown)),
        Dom::create_div().with_css("height: 20px;"),
        line("azshow-export-picture-about"),
        button(app, "azshow-save-picture", Command::ExportImages),
    ])
}

/// Save: what the deck's file says and the button. A click on the Save row of a desktop saves at once; the page is what a phone shows.
fn save_page(app: &RefAny, st: &AppState) -> Dom {
    let Some(ed) = st.editor() else {
        return pane(vec![line("azshow-no-deck-open")]);
    };
    pane(vec![
        line(if ed.dirty { "azshow-info-changed" } else { "azshow-info-saved" }),
        Dom::create_div().with_css("height: 8px;"),
        primary(app, "azshow-backstage-save", Command::Save),
    ])
}

/// Close: the button that closes the shown deck (the Close row of a desktop does it at once).
fn close_page(app: &RefAny, st: &AppState) -> Dom {
    if st.editor().is_none() {
        return pane(vec![line("azshow-no-deck-open")]);
    }
    pane(vec![button(app, "azshow-close-deck", Command::CloseDeck)])
}

/// Options: azlin-appkit's settings page while the settings are open (it reads the kit's snapshot of the settings, so it is built
/// only where it shows); else the button that opens it, or the words that say there are no settings (no kit).
fn options_page(app: &RefAny, st: &AppState) -> Dom {
    match st.kit.as_ref() {
        Some(kit_ref) if azul_appkit::ui::settings_open(kit_ref) => azul_appkit::ui::settings_page(kit_ref, Vec::new()),
        Some(_) => pane(vec![button(app, "azshow-options", Command::OpenBackstage(BackstagePage::Options))]),
        None => pane(vec![line("azshow-no-settings")]),
    }
}

/// About: the standard About box (DEDUP_OFFICE D12); OK goes back.
fn about_page(app: &RefAny) -> Dom {
    pane(vec![AboutDialog::create(s(crate::ABOUT.name), s(crate::ABOUT.version))
        .with_icon(s("slideshow"))
        .with_description(s(&azul_appkit::l10n::app_word(crate::ABOUT.name, "about-summary", crate::ABOUT.summary)))
        .with_copyright(s("azshow-copyright"))
        .with_credit(s("azul"), s("MIT"))
        .with_on_event(app.clone(), on_about_event as StandardDialogOnEventCallbackType)
        .dom()])
}

/// Whether the File pages are the body of the frame: File was asked for, or the settings are open (they are a page of File).
#[must_use]
pub fn shown(st: &AppState) -> bool {
    st.screen == Screen::Backstage || st.kit.as_ref().is_some_and(azul_appkit::ui::settings_open)
}

/// The row of the pages that is selected: Options while the settings are open, else the page the person chose.
fn selected_row(st: &AppState) -> usize {
    if st.kit.as_ref().is_some_and(azul_appkit::ui::settings_open) {
        BackstagePage::Options.index()
    } else {
        st.page.index()
    }
}

/// The key of the name of a page: its row's words, and on a phone its heading.
fn name_of(page: BackstagePage) -> String {
    named_key(crate::ABOUT.name, "backstage", page.label())
}

/// The content of `page`, with the stable id of the page (`__azshow_backstage-<name>`).
fn content_of(app: &RefAny, st: &AppState, page: BackstagePage) -> Dom {
    let content = match page {
        BackstagePage::Info => info_page(app, st),
        BackstagePage::New => new_page(app, st),
        BackstagePage::Open => open_page(app, st),
        BackstagePage::Save => save_page(app, st),
        BackstagePage::Export => export_page(app, st),
        BackstagePage::Template => crate::ui_template::page(app, st),
        BackstagePage::Close => close_page(app, st),
        BackstagePage::Options => options_page(app, st),
        BackstagePage::About => about_page(app),
    };
    content.with_id(ids::backstage_page(page.label()))
}

/// The row of `page` with `content` beside it: a click on the row runs the page's command (Save saves, Close closes the deck, Options
/// opens the settings, any other page is shown).
fn page_of(app: &RefAny, page: BackstagePage, content: Dom) -> Page {
    let cmd = if page == BackstagePage::Close { Command::CloseDeck } else { Command::OpenBackstage(page) };
    let row = Page::create(&name_of(page), page.icon(), content, command(app, cmd), on_command as ButtonOnClickCallbackType);
    if page == BackstagePage::Options {
        row.with_gap_before().with_terms(SETTINGS_TERMS)
    } else {
        row
    }
}

/// The File pages for the app's state, as the body of the frame: the list of the pages and the selected one on a desktop, every page
/// under its name on a phone. A desktop builds the content of the selected page only (the New page draws a card for every theme).
#[must_use]
pub fn backstage(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let rows = BackstagePage::NAV.iter().map(|&p| page_of(app, p, Dom::create_div())).collect();
    // the band's search line finds pages by their names and the names of their settings
    let (mut pages, selected) = found_pages(rows, selected_row(st), st.bar.needle());
    for (index, page) in pages.iter_mut().enumerate() {
        if !phone && index != selected {
            continue;
        }
        if let Some(&shown) = BackstagePage::NAV.iter().find(|p| name_of(**p) == page.name) {
            page.content = content_of(app, st, shown);
        }
    }
    pages_view(pages, selected, phone)
}

#[cfg(test)]
#[path = "backstage_test.rs"]
mod backstage_test;
