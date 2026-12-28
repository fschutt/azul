//! The note editor: azul's shared rich-text editor (`RichTextEditor`, the
//! one AzMail's compose window and AzWriter use too) over the open note's
//! document.
//!
//! The editor folds the engine's edits into its state - typing (the runs
//! keep their formats), Enter / Backspace across blocks, pastes, Markdown
//! shortcuts, formats, the check boxes - and hands every new state to
//! [`on_editor_change`]: the app keeps it (`AppState::editor`) and copies
//! the document into the open note (autosave, search, the list's preview).
//! The ribbon (`ui_ribbon.rs`) runs the editor's commands on that state
//! ([`run`]) and the rail's quick access ([`run_quick`], azlin-appkit's flow
//! editor); Undo / Redo are the editor's ONE history.

use azul::{
    callbacks::{
        CallbackInfo, RefAny, RichTextEditorOnChangeCallbackType,
        RichTextEditorOnLinkCallbackType, Update,
    },
    component::ComponentEventFilter,
    css::{EventFilter, HoverEventFilter},
    dom::{Dom, DomId},
    str::String as AzString,
    svg::{CssPath, CssPathSelector},
    vec::RichTextSpanVec,
    widgets::{RichTextDoc, RichTextEditor, RichTextEditorState, RichTextSpan},
};

use azul_appkit::{
    flow, spelling,
    typeface::{bullet_of, with_bold_words, TextFace},
};

use crate::{ids, model::Note, AppState};

/// The editor state for `doc` (a note just opened): the host's id set, an
/// empty history.
#[must_use]
pub fn state_for(doc: &RichTextDoc) -> RichTextEditorState {
    let mut state = RichTextEditorState::create(doc.clone());
    state.host_id = ids::NOTE_BODY;
    state
}

/// `editor` with the pictures of `note`'s image blocks the app has loaded.
fn with_images(mut editor: RichTextEditor, s: &AppState, note: &Note, doc: &RichTextDoc) -> RichTextEditor {
    for src in doc.image_srcs().iter() {
        let image = crate::store::image_key(&note.notebook, src.as_str()).and_then(|key| s.images.get(&key));
        if let Some(image) = image {
            editor = editor.with_image(src.clone(), image.clone());
        }
    }
    editor
}

/// The editing host of the open note (the note pane draws its own paper
/// around it). Its text takes the theme scope's hand - flora's Garamond, at
/// flora's reading size under `flora` (`TextSize::px_for`).
#[must_use]
pub fn editor_dom(s: &AppState, app: &RefAny, note: &Note, flora: bool) -> Dom {
    let is_view_only = s.shared.built(&note.id);
    let face = TextFace::of_theme(flora);
    let editor = RichTextEditor::create(s.editor.clone())
        .with_id(ids::NOTE_BODY)
        .with_read_only(is_view_only)
        .with_accessibility_name(azul_appkit::l10n::label("aznotes-note-text"))
        .with_font_size(s.settings.text_size.px_for(flora))
        .with_bullet(bullet_of(face))
        .with_on_change(app.clone(), on_editor_change as RichTextEditorOnChangeCallbackType)
        .with_on_link(app.clone(), on_editor_link as RichTextEditorOnLinkCallbackType);
    // Each block takes its direction from its first strong letter (the editor's own
    // `unicode-bidi: plaintext`): an Arabic paragraph stands at the right edge.
    with_bold_words(with_images(editor, s, note, &note.doc).content_dom(), face)
        // a right click (the menu key and the accessibility action come the same way) and a finger that stays
        .with_callback(EventFilter::Hover(HoverEventFilter::RightMouseDown), app.clone(), on_word_menu)
        .with_callback(EventFilter::Hover(HoverEventFilter::LongPress), app.clone(), on_word_menu)
        // the settings stood in the place of the page, perhaps with the first dictionary in them
        .with_callback(EventFilter::Component(ComponentEventFilter::AfterMount), app.clone(), on_page_shown)
}

/// What azlin-appkit's spelling asks of the page.
pub const SPELLING: spelling::Hooks = spelling::Hooks { look: look_at_words, replace: replace_word };

fn look_at_words(app: &mut RefAny, info: &mut CallbackInfo, _which: u32, typing: bool) -> bool {
    let Some(s) = app.downcast_ref::<AppState>() else { return false };
    if s.may_only_read() {
        s.editor.set_marks(*info, RichTextSpanVec::from_vec(Vec::new()));
        return false;
    }
    spelling::look(&s.spelling, info, 0, &s.editor, typing);
    true
}

fn replace_word(app: &mut RefAny, info: &mut CallbackInfo, _which: u32, change: &spelling::Change) -> Update {
    let Some(mut s) = app.downcast_mut::<AppState>().filter(|s| !s.may_only_read()) else { return Update::DoNothing };
    let before = s.editor.revision;
    let update = spelling::replace(&mut s.editor, info, change);
    if s.editor.revision != before {
        adopt_doc(&mut s);
    }
    update
}

/// The page is in the window (again): its words are looked at.
extern "C" fn on_page_shown(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(s) = data.downcast_ref::<AppState>() {
        spelling::shown(&s.spelling, &mut info, 0);
    }
    Update::DoNothing
}

/// The menu on a misspelled word; a press anywhere else stays what it was.
extern "C" fn on_word_menu(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(s) = data.downcast_ref::<AppState>() {
        if !s.may_only_read() && spelling::menu_on_word(&s.spelling, &mut info, 0, &s.editor) {
            info.stop_propagation();
            info.prevent_default();
        }
    }
    Update::DoNothing
}

/// Whether `title` stands over the text of `doc`: not when it is the first line of the text already (`markdown::derived_title`).
fn title_stands_over(doc: &RichTextDoc, title: &str) -> bool {
    crate::markdown::derived_title(doc) != title
}

/// `doc` read-only (a version in the history, the PDF export), in the theme's
/// hand (`look::paper_font`: flora's Garamond, flat's sans); `title` over it
/// when the text does not begin with it.
#[must_use]
pub fn print_dom(s: &AppState, note: &Note, doc: &RichTextDoc, title: &str, font_px: f32, flora: bool) -> Dom {
    let family = crate::look::paper_font(flora);
    let mut view = state_for(doc);
    view.host_id = ids::NOTE_PRINT;
    let editor = RichTextEditor::create(view)
        .with_read_only(true)
        .with_accessibility_name(title)
        .with_font_size(font_px)
        .with_bullet(bullet_of(TextFace::Family(family)));
    let mut page =
        Dom::create_div().with_css(format!("display: block; font-size: {font_px}px; font-family: {family};"));
    if title_stands_over(doc, title) {
        page.add_child(
            Dom::create_h1_with_text(title)
                .with_css(format!("margin: 0px; margin-bottom: 14px; font-size: {}px;", (font_px * 2.0).round())),
        );
    }
    page.with_child(with_images(editor, s, note, doc).content_dom())
}

/// `on_change`: the editor's new state is kept; its document is the open
/// note's (edited now: dated, searchable, due a save).
extern "C" fn on_editor_change(mut data: RefAny, mut info: CallbackInfo, state: RichTextEditorState) -> Update {
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    // Others may have changed the page since the window was built.
    let (state, both) = s.shared.adopt(s.open.as_deref().unwrap_or_default(), &s.editor, state, &info);
    let changed = s.open_note().is_some_and(|note| note.doc != state.doc);
    let update = flow::after_change(&s.editor, &state);
    s.editor = state;
    if changed {
        adopt_doc(s);
        spelling::typed(&s.spelling, &mut info, 0, &s.editor);
    }
    if both == Update::RefreshDom { both } else { update }
}

/// Ctrl/Cmd + click on a link in the text: open it.
extern "C" fn on_editor_link(mut data: RefAny, _info: CallbackInfo, url: AzString) -> Update {
    data.downcast_mut::<AppState>().map_or(Update::DoNothing, |mut s| open_url(&mut s, url.as_str()))
}

/// The editor's document becomes the open note's.
fn adopt_doc(s: &mut AppState) {
    let doc = s.editor.doc.clone();
    if let Some(note) = s.open_note_mut() {
        note.doc = doc;
    }
    s.edited();
}

/// Folds what was typed and not reported yet into the editor and the open
/// note (before the app reads or changes the note). Returns whether the
/// note changed.
pub fn sync(s: &mut AppState, info: &mut CallbackInfo) -> bool {
    if !s.editor.sync(*info) {
        return false;
    }
    adopt_doc(s);
    true
}

/// A tool of the text was pressed (the ribbon, the rail, the band, a `/command`): what was typed and not reported yet is folded in first.
/// Returns whether the page changed.
pub fn run_quick(s: &mut AppState, info: &mut CallbackInfo, quick: flow::Quick) -> bool {
    if s.may_only_read() && quick != flow::Quick::Copy {
        return false;
    }
    let _ = sync(s, info);
    let changed = flow::press(&mut s.editor, info, quick);
    if changed {
        adopt_doc(s);
        spelling::typed(&s.spelling, info, 0, &s.editor);
    }
    changed
}

/// The editor's selection now, as `(block, start, end)` (the link sheet
/// takes the focus, so it keeps them).
#[must_use]
pub fn selection(s: &AppState, info: &CallbackInfo) -> Vec<(usize, usize, usize)> {
    s.editor
        .get_selection(*info)
        .iter()
        .map(|span| (span.block, span.start, span.end))
        .collect()
}

/// Links `spans` to `url` (`None`: unlinks them); with nothing selected the
/// address goes in at the caret as its own linked text.
pub fn link(s: &mut AppState, info: &mut CallbackInfo, spans: &[(usize, usize, usize)], url: Option<String>) -> Update {
    let spans: Vec<RichTextSpan> = spans
        .iter()
        .map(|&(block, start, end)| RichTextSpan { block, start, end })
        .collect();
    let before = s.editor.revision;
    let update = s
        .editor
        .set_link_on(*info, RichTextSpanVec::from_vec(spans), url.unwrap_or_default());
    if s.editor.revision != before {
        adopt_doc(s);
        spelling::typed(&s.spelling, info, 0, &s.editor);
    }
    update
}

/// The address as it was typed into the link sheet, with the scheme people leave out: `example.org`
/// is a web page and `me@example.org` a mail address; anything else stays as it is.
#[must_use]
pub fn web_address(typed: &str) -> String {
    let typed = typed.trim();
    let host = typed.split(['/', '?', '#']).next().unwrap_or_default();
    let plain = !typed.is_empty() && !typed.contains(char::is_whitespace) && !typed.contains("://");
    let named = host.contains('.') && !host.starts_with('.') && !host.ends_with('.');
    // `mailto:`, `tel:`, `geo:`: a word without a dot before the colon (`example.org:8080` has a port).
    let schemed = host
        .split_once(':')
        .is_some_and(|(scheme, _)| !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric()));
    if !plain || !named || schemed {
        typed.to_string()
    } else if host.contains('@') && host == typed {
        format!("mailto:{typed}")
    } else {
        format!("https://{typed}")
    }
}

/// The address the link sheet gives: what is typed ([`web_address`]), or the link's own address `was`
/// as it stands when nobody changed it.
#[must_use]
pub fn link_address(typed: &str, was: &str) -> String {
    if typed.trim() == was.trim() {
        was.trim().to_string()
    } else {
        web_address(typed)
    }
}

/// Opens the link `url`; the status line says why when it did not open.
pub fn open_url(s: &mut AppState, url: &str) -> Update {
    match azul_appkit::files::open_link(url) {
        Ok(()) => {
            println!("AZNOTES_OPENED_LINK {url}");
            Update::DoNothing
        }
        Err(why) => {
            s.notice = why;
            Update::RefreshDom
        }
    }
}

/// Puts the keyboard focus back into the editor (after a toolbar button
/// took it).
pub fn focus_editor(info: &mut CallbackInfo) {
    info.set_focus_to_path(
        root_dom(),
        CssPath {
            selectors: vec![CssPathSelector::Id(ids::NOTE_BODY)].into(),
        },
    );
}

/// The DOM of the root window (the host lives there).
#[must_use]
pub const fn root_dom() -> DomId {
    DomId { inner: 0 }
}

#[cfg(test)]
#[path = "editor_test.rs"]
mod editor_test;
