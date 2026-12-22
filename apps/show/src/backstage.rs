//! The File pages, inside the frame (`azul_appkit::pages_view`): FILE is the selected pill, the strip and the gold line stay on
//! screen above them, and there is no title bar of their own. Info, New (the theme picker with live previews, colour variant,
//! fonts, slide size), Open (a file from anywhere, the decks under `show/`), Save, Export (PDF, a PowerPoint file, Markdown, a `.show`
//! copy, the slide as a picture), Template (`ui_template`), Close, Options (azlin-appkit's settings page, the page itself while the
//! settings are open: the mode and the language, remembered; the data folder; the shortcuts table) and About. The `...` of the File tab's location opens Info; the sidebar's "New or open" row and the location's "Presentations"
//! crumb open Open. The band's search line narrows the list to the pages (and settings) that hold its words.

use std::collections::HashMap;

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, RefAny, SegmentedOnChangeCallbackType, Update,
    },
    dom::Dom,
    shells::ShellEmptyState,
    vec::StringVec,
    widgets::{Button, ButtonType, Segmented, SegmentedState},
};

use azul_appkit::{
    edit_line::plain_toggle,
    file_pages::{self, FileRow},
    l10n::{named_key, t_args, Arg},
    pages_view::{found_pages, pages_view, Page, SETTINGS_TERMS},
};

use crate::{
    app::{command, AppState, BackstagePage, Command, Export, Screen, View},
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

pub(crate) use azul_appkit::file_pages::line;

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

/// The first slide of a deck in the look of a card (a theme, a template), `scale` px per slide unit: its title says "Aa".
pub(crate) fn sample_slide(mut deck: Deck, scale: f32) -> Dom {
    let title = deck.slides.first_mut().and_then(|slide| {
        slide.elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Title)).and_then(|e| e.body_mut())
    });
    if let Some(body) = title {
        body.set_text("Aa");
        body.size *= 2.0;
    }
    match deck.slides.first() {
        Some(slide) => render::slide_dom(&deck, slide, &RenderOptions::still(scale, &HashMap::new())),
        None => Dom::create_div(),
    }
}

/// A card with a picture and a name under it that runs `cmd`: the whole card is the button, the chosen one has the ring.
pub(crate) fn picture_card(app: &RefAny, name: &str, picture: Vec<Dom>, chosen: bool, cmd: Command) -> Dom {
    let ring = if chosen { "border: 3px solid system:accent;" } else { "border: 3px solid transparent;" };
    let mut parts = picture;
    parts.push(
        Dom::create_p_with_text(s(name)).with_css("margin: 0px; padding: 6px 8px; font-size: 14px; text-align: center; color: system:text;"),
    );
    plain_toggle(
        &format!(
            "display: flex; flex-direction: column; align-items: stretch; box-sizing: border-box; padding: 0px; margin: 0px 12px 12px 0px; \
             background: transparent; {ring} :hover {{ background: system:selection-background-inactive; }}"
        ),
        s(name),
        Some(chosen),
        command(app, cmd),
        on_command as ButtonOnClickCallbackType,
        parts,
    )
}

/// A theme's card on File > New: a title slide in the theme, its accents, its name.
fn theme_card(app: &RefAny, st: &AppState, index: usize, name: &str) -> Dom {
    let theme = themes::theme(index, st.new_variant, st.new_fonts);
    // The theme's accents under its title slide (as PowerPoint's New shows
    // them): the grounds of the paper variants alone look alike.
    let colors = theme.colors.clone();
    let mut accents = render::content(Dom::create_div().with_css("display: flex; flex-direction: row; height: 6px;"));
    for c in [colors.accent, colors.accent2, colors.accent3, colors.title] {
        accents.add_child(Dom::create_div().with_css(format!("flex-grow: 1; background: {};", render::css_color(c))));
    }
    let picture = sample_slide(Deck::new("preview", name, theme, st.new_size), 0.09);
    picture_card(app, name, vec![picture, accents], st.new_theme == index, Command::NewTheme(index))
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

/// A command of the app as a row of a page.
fn command_row(app: &RefAny, icon: &str, title: &str, cmd: Command) -> FileRow {
    FileRow::create(icon, title, command(app, cmd), on_command as ButtonOnClickCallbackType)
}

/// Open: a file of any folder, then the presentations of the data folder.
fn open_page(app: &RefAny, st: &AppState) -> Dom {
    let mut parts = vec![file_pages::actions(vec![primary(app, file_pages::OPEN_FILE_KEY, Command::ImportDeck)])];
    if st.decks.is_empty() {
        parts.push(
            ShellEmptyState::create(s("azshow-no-decks"))
                .with_icon(s("slideshow"))
                .with_action_label(s("azshow-open-sample"))
                .with_on_action(command(app, Command::OpenSample), on_command as ButtonOnClickCallbackType)
                .dom(),
        );
    } else {
        let rows = st.decks.iter().map(|deck| {
            command_row(app, "slideshow", &deck.title, Command::OpenDeck(deck.id.clone()))
                .with_detail(&t_args("azshow-deck-row", &[("count", Arg::from(deck.slides))]))
        });
        parts.push(file_pages::rows(rows.collect()));
    }
    file_pages::page(parts)
}

fn info_page(app: &RefAny, st: &AppState) -> Dom {
    let Some(ed) = st.editor() else {
        return file_pages::page(vec![
            line("azshow-no-deck-open"),
            file_pages::actions(vec![button(app, "azshow-backstage-new", Command::OpenBackstage(BackstagePage::New))]),
        ]);
    };
    file_pages::page(vec![
        file_pages::title(&ed.deck.title),
        line(&t_args(
            "azshow-info-slides",
            &[("count", Arg::from(ed.deck.slides.len())), ("size", Arg::from(word("size", ed.deck.size.label())))],
        )),
        line(&t_args("azshow-info-theme", &[("theme", Arg::from(&ed.deck.theme.name))])),
        line(&t_args("azshow-info-fonts", &[("fonts", Arg::from(&ed.deck.theme.fonts.name))])),
        saved_line(ed.dirty),
        file_pages::actions(vec![primary(app, "azshow-backstage-save", Command::Save)]),
    ])
}

/// Whether the deck has changes its file does not.
fn saved_line(dirty: bool) -> Dom {
    line(if dirty { file_pages::CHANGED_KEY } else { file_pages::SAVED_KEY })
}

/// Export: a row for each format; the person chooses where the file goes.
fn export_page(app: &RefAny, st: &AppState) -> Dom {
    if st.editor().is_none() {
        return file_pages::page(vec![line("azshow-no-deck-open")]);
    }
    let of = |kind| Command::ExportOf(st.active, kind);
    let mut rows = vec![
        command_row(app, "picture_as_pdf", "azshow-format-pdf", of(Export::Pdf)),
        command_row(app, "slideshow", "azshow-format-pptx", of(Export::Pptx)),
        command_row(app, "description", "azshow-format-markdown", of(Export::Markdown)),
        command_row(app, "folder_zip", "azshow-format-show", of(Export::Deck)),
    ];
    if st.view == View::Slides {
        rows.push(command_row(app, "image", "azshow-format-picture", Command::ExportImages));
    }
    file_pages::page(vec![file_pages::rows(rows)])
}

/// Save: what the deck's file says and the button. A click on the Save row of a desktop saves at once; the page is what a phone shows.
fn save_page(app: &RefAny, st: &AppState) -> Dom {
    let Some(ed) = st.editor() else {
        return file_pages::page(vec![line("azshow-no-deck-open")]);
    };
    file_pages::page(vec![saved_line(ed.dirty), file_pages::actions(vec![primary(app, "azshow-backstage-save", Command::Save)])])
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

/// About: what the app is and what is in it.
fn about_page() -> Dom {
    file_pages::about_app(&crate::ABOUT, "slideshow", "azshow-copyright", &[("azul", "MIT")])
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
        BackstagePage::About => about_page(),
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
    let (mut pages, selected) = found_pages(rows, selected_row(st), azul_appkit::pages_view::needle_of(&st.bar, phone));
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
