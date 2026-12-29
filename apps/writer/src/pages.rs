//! The document area and the status bar.
//!
//! The text FLOWS by default (the flow editor of azlin-appkit: one column of a comfortable measure
//! on the window's own ground, like a mobile Markdown editor): one editing host with every block.
//! The page layout is a View option: the A4 sheets on the canvas, each sheet ONE page of the
//! shared editor (`RichTextEditor::page_doms_at`; a paragraph a page cuts shows its head on one
//! sheet and its tail on the next) - every page edits the one document and its one history. A
//! phone shows the same sheets as a read-only preview scaled to its width: a tap on a sheet
//! goes back to the flow. Any other window narrower than a sheet shows the flow whatever the view
//! says. The paper follows the mode (the mode's background and text colors, as the editor's own
//! content colors do); the PDF is black on white.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, RefAny, RichTextEditorOnChangeCallbackType,
        RichTextEditorOnLinkCallbackType, Update,
    },
    dom::Dom,
    shells::ShellEmptyState,
    str::String as AzString,
    widgets::{
        RichTextEditor, RichTextEditorState, StatusBarSegment,
    },
};
use azul_appkit::{
    flow::{self, FlowOptions, FlowPaper},
    typeface::{bullet_of, with_bold_words},
};

use crate::{
    app::{command, AppState, Command, View},
    commands::on_command,
    ids, paginate,
};

/// A key of the resources said, or words as they are (a document's title).
fn s(text: &str) -> AzString {
    azul_appkit::l10n::label(text)
}

/// The empty state: no document is open.
fn empty_state(app: &RefAny) -> Dom {
    ShellEmptyState::create(s("azwriter-empty"))
        .with_icon(AzString::from("description"))
        .with_detail(s("azwriter-empty-what"))
        .with_action_label(s("azwriter-blank-document"))
        .with_on_action(
            command(app, Command::NewDocument),
            on_command as ButtonOnClickCallbackType,
        )
        .dom()
        .with_id(ids::EMPTY)
}

/// The least height of a phone's page, px: an empty page is a page, not one line of text, and a
/// tap anywhere on it is a tap into the text.
const PHONE_PAGE_MIN_HEIGHT: f32 = 480.0;

/// Whether the document is blank: no word and at most the one empty block a new document is made of. Only then the
/// page says where to write.
#[must_use]
pub fn shows_placeholder(words: usize, blocks: usize) -> bool {
    words == 0 && blocks <= 1
}

/// The room inside the flow's column at each side on a phone, px. A phone's width is the text's: the kit's default for a
/// phone (20 px, which with the rail's 18 px is a tenth of a 412 dp window) is more margin than a person writing there wants.
/// A desktop keeps the kit's (its page is a column of a comfortable measure).
pub const PHONE_GUTTER: f32 = 10.0;

/// The margin the flow asks the kit for: the phone's own gutter, else 0 (the kit's default of the form factor).
#[must_use]
pub const fn flow_gutter(phone: bool) -> f32 {
    if phone {
        PHONE_GUTTER
    } else {
        0.0
    }
}

/// The canvas's room beside a sheet, both sides together, px.
const CANVAS_SIDES: f32 = 48.0;

/// Whether a window `window_width` wide holds an A4 sheet at `zoom`. A phone's 411 dp do not: its page layout is the preview, which
/// scales the sheet to the width.
#[must_use]
pub fn holds_a_sheet(window_width: f32, zoom: f32) -> bool {
    window_width >= paginate::A4_W * zoom + CANVAS_SIDES
}

/// The room beside a sheet in the page preview of a phone, on each side, in pixels.
pub const PREVIEW_SIDE: f32 = 6.0;

/// The zoom at which an A4 sheet fills a window `width` pixels wide, keeping [`PREVIEW_SIDE`] free on each side.
/// The preview of a phone uses it. The result stays between 20 % and 100 %.
#[must_use]
pub fn fit_zoom(width: f32) -> f32 {
    ((width - 2.0 * PREVIEW_SIDE) / paginate::A4_W).clamp(0.2, 1.0)
}

/// How the document area lays the text out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Layout {
    /// The text flows in one column.
    Flow,
    /// A4 sheets at `zoom`. A `preview` is a phone's. Its sheets fit the width and are read-only, and a tap leaves it for the flow.
    Sheets { zoom: f32, preview: bool },
}

/// The layout of the document area. The text flows unless the page layout was chosen.
/// A phone then gets the preview. Any other window gets the sheets at its own zoom when it holds one, else the flow.
#[must_use]
pub fn layout_for(view: View, phone: bool, width: f32, zoom: f32) -> Layout {
    if view != View::Pages {
        Layout::Flow
    } else if phone {
        Layout::Sheets { zoom: fit_zoom(width), preview: true }
    } else if holds_a_sheet(width, zoom) {
        Layout::Sheets { zoom, preview: false }
    } else {
        Layout::Flow
    }
}

/// The settings key of the view a person chose, kept per device: it is applied at the start, and written when a person chooses, only
/// where the window holds a sheet. A phone's page layout is a preview, not a choice to keep: it always starts in the flow.
pub const VIEW_KEY: &str = "writer.view";

/// The settings value of a view.
#[must_use]
pub const fn view_name(view: View) -> &'static str {
    match view {
        View::Flow => "flow",
        View::Pages => "pages",
    }
}

/// The view a settings value names; `None` when nothing is stored or the value is no view.
#[must_use]
pub fn view_named(value: Option<&str>) -> Option<View> {
    match value? {
        "flow" => Some(View::Flow),
        "pages" => Some(View::Pages),
        _ => None,
    }
}

/// What the document area needs to know about its window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// The width the area has, px.
    pub width: f32,
    /// Whether this is a phone's layout (narrower margins, the keyboard comes with the first tap).
    pub phone: bool,
    /// The room the soft keyboard takes at the bottom, px (the last line scrolls above it).
    pub lift: f32,
}

/// The shared editor of the shown document at `scale`, where 1.0 is the text at its size on a sheet of 794 pixels.
/// The preview passes `exact`. Its sheets are the print layout scaled, and sizes rounded to whole pixels would break lines elsewhere.
/// Without `exact` the font size and the paragraph spacing are rounded to whole pixels.
fn editor_at(app: &RefAny, st: &AppState, doc: &crate::model::DocumentModel, scale: f32, exact: bool) -> RichTextEditor {
    let is_view_only = st.shared.built(&doc.id);
    let px = |value: f32| if exact { value * scale } else { (value * scale).round() };
    RichTextEditor::create(doc.editor.clone())
        .with_id(ids::DOC_HOST)
        .with_accessibility_name(s("azwriter-document"))
        .with_font_size(px(paginate::FONT_PX))
        // The body is 11 pt (FONT_PX at 100 %): a run's own size in points scales with it.
        .with_body_points(crate::ribbon::DEFAULT_FONT_SIZE)
        .with_paragraph_spacing(px(paginate::SPACING_PX))
        .with_bullet(bullet_of(paginate::PAPER_FACE))
        // the first page of a file that is still opening cannot be typed into (`crate::opening`)
        // nor a document whose host lets this person read it only
        .with_read_only(doc.is_read_only() || is_view_only)
        .with_on_change(app.clone(), on_editor_change as RichTextEditorOnChangeCallbackType)
        .with_on_link(app.clone(), azul_appkit::notice::on_link::<AppState> as RichTextEditorOnLinkCallbackType)
}

/// What a tap on a page of the preview needs: the app, and the first and the last block the page shows.
/// A paragraph that a page cuts is the last block of one page and the first block of the next.
struct PageTap {
    app: RefAny,
    first: usize,
    last: usize,
}

/// A tap on a page of a phone's preview leaves it for the flow, scrolled to the block that was tapped.
extern "C" fn on_page_tap(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, first, last)) = data.downcast_ref::<PageTap>().map(|t| (t.app.clone(), t.first, t.last)) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    // The top edge and the height of each block, measured from the top of the tapped page.
    let tops: Vec<(f32, f32)> = info.get_hit_node_rect().into_option().map_or_else(Vec::new, |page| {
        (first..=last)
            .filter_map(|block| block_rect(&info, block).map(|r| (r.origin.y - page.origin.y, r.size.height)))
            .collect()
    });
    let y = info.get_cursor_relative_to_node().into_option().map_or(0.0, |p| p.y);
    let block = crate::place::block_at(y, first, &tops);
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    st.view = View::Flow;
    if let Some(doc) = st.doc_mut() {
        doc.editor.caret_block = block;
        doc.editor.caret_byte = 0;
    }
    crate::place::reveal_later(st, &mut info, &handle, block);
    Update::RefreshDom
}

/// The rectangle of block `block` in the window.
fn block_rect(info: &CallbackInfo, block: usize) -> Option<azul::svg::LogicalRect> {
    crate::place::block_node(info, block).and_then(|node| info.get_node_rect(node).into_option())
}

/// The document area for the app's state.
#[must_use]
pub fn document_area(app: &RefAny, st: &AppState, area: Area) -> Dom {
    let Some(doc) = st.doc() else {
        return empty_state(app);
    };
    let zoom = st.zoom_percent / 100.0;
    // A desktop's text takes the keyboard when it opens. A phone's keyboard comes with the first tap.
    let autofocus = !area.phone;
    if let Layout::Sheets { zoom: scale, preview } = layout_for(st.view, area.phone, area.width, zoom) {
        let editor = editor_at(app, st, doc, scale, preview);
        // The preview is read-only. A tap on it leaves it.
        let editor = if preview { editor.with_read_only(true) } else { editor };
        let starts = doc.pages.starts_for(doc.doc().block_count());
        let count = starts.len();
        let last_block = doc.doc().block_count().saturating_sub(1);
        let pages: Vec<Dom> = editor
            .page_doms_at(paginate::Pages::page_starts(&starts), 0, count)
            .as_slice()
            .iter()
            .map(|page| with_bold_words(page.clone(), paginate::PAPER_FACE))
            .collect();
        let o = FlowOptions {
            dom_id: ids::CANVAS.as_str().to_string(),
            paper_class: ids::SHEET.as_str().to_string(),
            paper: FlowPaper::Sheet,
            font_css: format!("{}{}", paginate::PAPER_TEXT_CSS, st.typography.css()),
            width: if preview { paginate::A4_W * scale } else { (paginate::A4_W * scale).round() },
            min_height: if preview { paginate::A4_H * scale } else { (paginate::A4_H * scale).round() },
            margin: if preview { paginate::MARGIN * scale } else { (paginate::MARGIN * scale).round() },
            lift: area.lift,
            phone: false,
            blank: false,
            placeholder: String::new(),
            autofocus: autofocus && !preview,
        };
        if !preview {
            return flow::canvas_pages(pages.into_iter().map(|page| crate::spelling::with_menu(page, app)).collect(), &o);
        }
        // A tap on a sheet of the preview leaves it. The sheet's box, margins included, takes the tap.
        let data_of = |index: usize| {
            let first = starts.get(index).map_or(0, |start| start.0 as usize);
            let last = starts.get(index + 1).map_or(last_block, |start| start.0 as usize);
            RefAny::new(PageTap { app: app.clone(), first, last: last.max(first) })
        };
        return flow::canvas_pages_clickable(pages, &o, &data_of, on_page_tap);
    }
    let pages = editor_at(app, st, doc, zoom, false).page_doms(vec![0u32], 0, 1);
    let page = pages.as_slice().first().cloned().map_or_else(Dom::create_div, |page| {
        crate::spelling::with_menu(with_bold_words(page, paginate::PAPER_FACE), app)
    });
    let o = FlowOptions {
        dom_id: ids::CANVAS.as_str().to_string(),
        paper_class: ids::SHEET.as_str().to_string(),
        paper: FlowPaper::Plain,
        font_css: format!("{}{}", paginate::PAPER_TEXT_CSS, st.typography.css()),
        width: flow::DEFAULT_MEASURE,
        min_height: if area.phone { PHONE_PAGE_MIN_HEIGHT } else { 0.0 },
        margin: flow_gutter(area.phone),
        lift: area.lift,
        phone: area.phone,
        blank: shows_placeholder(doc.word_count(), doc.doc().block_count()),
        placeholder: azul_appkit::l10n::t("azwriter-placeholder"),
        autofocus,
    };
    flow::canvas(page, &o)
}

/// The shared editor's new state (typing, a structural edit, a key
/// command, an undo): the shown document's. The status bar's word count
/// follows at once; the window is rebuilt only when the document's sync pie changes
/// (its "unsaved" state appears).
pub extern "C" fn on_editor_change(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: RichTextEditorState,
) -> Update {
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let index = st.active;
    let Some(doc) = st.open.get_mut(index) else {
        return Update::DoNothing;
    };
    let was_dirty = doc.is_dirty();
    let before = doc.generation;
    // Others may have changed the document since the window was built (`crate::together`).
    let (state, both) = st.shared.adopt(&doc.id, &doc.editor, state, &info);
    let update = azul_appkit::flow::after_change(&doc.editor, &state);
    doc.adopt(state);
    let changed = doc.generation != before;
    let dirty = doc.is_dirty();
    // the measure behind line 1 of the band says the words while the person types
    let words = azul_appkit::edit_line_rules::measure(doc.word_count(), "W");
    if let Some(node) = info.get_node_id_by_marker(st.word_count_marker.clone()).into_option() {
        info.change_node_text(node, AzString::from(words));
    }
    if changed {
        st.quiet_ticks = 0;
        crate::spelling::follow(st, &mut info);
    }
    paginate::ensure_when_due(st, &mut info, &handle);
    if dirty != was_dirty || both == Update::RefreshDom {
        Update::RefreshDom
    } else {
        update
    }
}

/// The frame's footer: what the app has to say right now (a document that is being saved, a job that runs with its Cancel, a notice).
/// With none of them the window has no bar at its foot: the place of the caret is line 1 of the band, the view switch and the zoom are
/// the sidebar's.
#[must_use]
pub fn status_bar(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let _ = phone;
    let mut segments = Vec::new();
    if st.is_saving() {
        segments.push(StatusBarSegment::create(s("azwriter-status-saving")).with_icon(AzString::from("cloud_upload")));
    }
    segments.extend(crate::jobs::job_segments(app, st));
    if let Some(words) = st.doc().and_then(|d| st.shared.status(&d.id)) {
        segments.push(StatusBarSegment::create(s(&words)).with_icon(AzString::from("group")));
    }
    if !st.notice.is_empty() {
        segments.push(StatusBarSegment::create(s(&st.notice)));
    }
    azul_appkit::notice::strip(segments)
}

#[cfg(test)]
#[path = "pages_test.rs"]
mod pages_test;
