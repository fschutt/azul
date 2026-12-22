//! The page view: the pages of the report side by side in one strip that scrolls sideways (`page_layout` cuts the sheet). Every page is a
//! sheet of paper with the cells that fall on it as text and the charts that stand on it as frames; a chart is picked up with the mouse or
//! the finger to move it on its page and pulled by the handles at its edges to size it (the selection adorner of the kit does the
//! pointer work, as on a slide of AzShow). The chart in hand is the chart of the sidebar (a phone's drawer) too.
//!
//! ```text
//!  +-------------------+  +-------------------+  +-------------------+
//!  | Month  Sales      |  |                   |  |                   |
//!  | Jan       10      |  |   +-----------+   |  |                   |
//!  | Feb       20      |  |   | the chart |   |  |                   |
//!  | Mar       30      |  |   +--o-----o--+   |  |                   |
//!  +-------------------+  +-------------------+  +-------------------+
//!        Page 1 of 3            Page 2 of 3            Page 3 of 3
//! ```

use azul::{
    callbacks::{CallbackInfo, RefAny, SelectionAdornerOnEventCallbackType, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{AdornerFrame, AdornerHandle, AdornerItem, SelectionAdorner, SelectionAdornerEvent, SelectionAdornerEventKind},
};
use azul_appkit::l10n::{t_args, Arg};

use crate::{
    chart_data,
    charts::{self, ChartSpec},
    ids,
    page_layout::{self, Frame, Layout, Page, COLUMN_PX, MARGIN, PAGE_HEIGHT, PAGE_WIDTH, ROW_PX},
    ui_chart,
    worker::ValueKind,
    with_app, AppState,
};

/// The room around the strip and between two pages, px.
const PAD: f32 = 16.0;
/// The line under a page that says which page it is, px.
const CAPTION_PX: f32 = 24.0;

/// The desk the pages lie on (the same ground as a slide's canvas in AzShow).
const GROUND: &str = "background: #8f8f8f; @theme(flora) { background: system:under-page-background; }";
/// The ink of the caption under a page on the desk: dark on the grey ground (the white it was is 3.2 to 1 on it, less than the 4.5 to 1
/// that 12 px text needs).
pub(crate) const CAPTION_INK: &str = "#111111";
/// The shadow of a page.
const PAGE_SHADOW: &str = "box-shadow: 0px 2px 8px rgba(0, 0, 0, 0.45); flex-shrink: 0; \
                           @theme(flora) { box-shadow: 0px 2px 8px rgba(48, 45, 38, 0.3); \
                           @media (prefers-color-scheme: dark) { box-shadow: 0px 2px 8px rgba(0, 0, 0, 0.55); } }";

/// px of the screen per px of a page: a page fits the strip's height (a phone's: the window's width) times the zoom of the View tab.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub(crate) fn scale_of(s: &AppState) -> f32 {
    let zoom = s.zoom.max(10) as f32 / 100.0;
    let fit = if s.phone {
        (s.window.0 - 2.0 * PAD) / PAGE_WIDTH
    } else {
        (s.grid_viewport_height() - CAPTION_PX - 2.0 * PAD) / PAGE_HEIGHT
    };
    (fit.max(0.1) * zoom).clamp(0.1, 1.5)
}

/// The charts of the sheet on view, in the order they are drawn.
fn sheet_charts(s: &AppState) -> Vec<&ChartSpec> {
    charts::on_sheet(&s.charts, s.sheet).collect()
}

/// How the sheet on view is cut into pages.
#[must_use]
pub(crate) fn layout_of(s: &AppState) -> Layout {
    page_layout::layout(s.cache.snapshot.extent, &sheet_charts(s))
}

/// What a page's callback needs: the app and which page it is.
struct PageRef {
    app: RefAny,
    page: usize,
}

/// The strip of pages.
#[must_use]
pub(crate) fn strip(s: &AppState, app: &RefAny) -> Dom {
    let layout = layout_of(s);
    let scale = scale_of(s);
    let on_sheet = sheet_charts(s);
    let count = layout.count();
    let mut row = Dom::create_div().with_id(ids::PAGES).with_css(format!(
        "display: flex; flex-direction: row; align-items: flex-start; flex-grow: 1; min-width: 0px; min-height: 0px; \
         overflow-x: auto; overflow-y: hidden; padding: {PAD}px; gap: {PAD}px; {GROUND}"
    ));
    for page in layout.pages() {
        let placed = page_layout::charts_on(&on_sheet, &layout, page.index);
        let caption = t_args(
            "azsheets-page-caption",
            &[("n", Arg::from((page.index + 1).to_string())), ("count", Arg::from(count.to_string()))],
        );
        let items: Vec<AdornerItem> = placed
            .iter()
            .map(|(i, frame)| AdornerItem {
                frame: AdornerFrame { x: frame.x, y: frame.y, width: frame.width, height: frame.height, rotation: 0.0 },
                selected: s.chart_open == Some(on_sheet[*i].id),
            })
            .collect();
        let adorner = SelectionAdorner::create(page_dom(s, &page, &on_sheet, &placed, scale), PAGE_WIDTH, PAGE_HEIGHT)
            .with_scale(scale)
            .with_items(items)
            .with_nudge(1.0)
            .with_accessibility_name(AzString::from(caption.clone()))
            .with_on_event(
                RefAny::new(PageRef { app: app.clone(), page: page.index }),
                on_event as SelectionAdornerOnEventCallbackType,
            );
        row.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-shrink: 0; align-items: center;")
                .with_child(Dom::create_div().with_css(PAGE_SHADOW).with_child(adorner.dom()))
                .with_child(
                    Dom::create_p_with_text(AzString::from(caption)).with_css(format!(
                        "margin: 0px; height: {CAPTION_PX}px; padding-top: 6px; box-sizing: border-box; font-size: 12px; \
                         color: {CAPTION_INK}; @theme(flora) {{ color: system:secondary-text; }}"
                    )),
                ),
        );
    }
    row
}

/// The columns of a page that a text in column `j` covers: its own and every empty cell to its right on the page (`is_empty(k)` asks column `k` of the page).
fn columns_covered(page_columns: i32, j: i32, is_empty: impl Fn(i32) -> bool) -> usize {
    1 + (j + 1..page_columns).take_while(|k| is_empty(*k)).count()
}

/// One page as paper: the cells that fall on it as text (an empty cell has no node), then its charts.
fn page_dom(s: &AppState, page: &Page, on_sheet: &[&ChartSpec], placed: &[(usize, Frame)], scale: f32) -> Dom {
    let mut paper = Dom::create_div().with_css(format!(
        "position: relative; width: {:.2}px; height: {:.2}px; background: #ffffff; color: #1d1d1d; overflow: hidden; \
         font-size: {:.2}px;",
        PAGE_WIDTH * scale,
        PAGE_HEIGHT * scale,
        (11.0 * scale).max(5.0)
    ));
    for i in 0..page.rows {
        for j in 0..page.columns {
            let (row, column) = (page.first_row + i, page.first_column + j);
            let text = s.cache.shown(row, column);
            if text.is_empty() {
                continue;
            }
            let numeric = s.cache.cell(row, column).is_some_and(|v| v.kind == ValueKind::Number);
            // A text runs on over the empty cells to its right (as it does in print), a number stays in its column.
            let span = if numeric { 1 } else { columns_covered(page.columns, j, |k| s.cache.shown(row, page.first_column + k).is_empty()) };
            #[allow(clippy::cast_precision_loss)]
            let (x, y, width) = (MARGIN + j as f32 * COLUMN_PX, MARGIN + i as f32 * ROW_PX, span as f32 * COLUMN_PX);
            paper.add_child(
                Dom::create_div()
                    .with_css(format!(
                        "position: absolute; left: {:.2}px; top: {:.2}px; width: {:.2}px; height: {:.2}px; padding: 0px {:.2}px; \
                         box-sizing: border-box; overflow: hidden; white-space: nowrap; text-align: {};",
                        x * scale,
                        y * scale,
                        width * scale,
                        ROW_PX * scale,
                        4.0 * scale,
                        if numeric { "right" } else { "left" }
                    ))
                    .with_child(Dom::create_p_with_text(AzString::from(text)).with_css("margin: 0px;")),
            );
        }
    }
    for (i, frame) in placed {
        let spec = on_sheet[*i];
        let data = chart_data::from_range_by(&s.cache, ui_chart::area_of(spec), spec.by_rows);
        paper.add_child(
            Dom::create_div()
                .with_css(format!(
                    "position: absolute; left: {:.2}px; top: {:.2}px; width: {:.2}px; height: {:.2}px; background: #ffffff; \
                     overflow: hidden;",
                    frame.x * scale,
                    frame.y * scale,
                    frame.width * scale,
                    frame.height * scale
                ))
                .with_child(ui_chart::chart_dom(spec, &ui_chart::title_of(&s.charts, spec), &data, frame.width * scale, frame.height * scale)),
        );
    }
    paper
}

/// What the person did on a page (the adorner's event, without the widget's types).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Gesture {
    /// A chart was pressed (or opened with Enter).
    Pick,
    /// A chart is being moved or sized: its new frame; `done` when the pointer was let go (or an arrow key moved it).
    Frame { frame: Frame, done: bool },
    /// Delete was pressed on a chart.
    Remove,
}

/// What `gesture` on the `n`th chart of `page` does to the workbook. A turn of the rotate handle leaves the workbook as it is: a chart stands upright.
pub(crate) fn act(s: &mut AppState, page: usize, n: usize, gesture: Gesture) {
    let layout = layout_of(s);
    let on_sheet = sheet_charts(s);
    let placed = page_layout::charts_on(&on_sheet, &layout, page);
    let Some(id) = placed.get(n).map(|(i, _)| on_sheet[*i].id) else {
        return;
    };
    let page = layout.page(page);
    match gesture {
        Gesture::Pick => crate::show_chart(s, id),
        Gesture::Frame { frame, done } => {
            // a drag is one step of Undo: the charts as they were when the chart was picked up
            if s.chart_drag.is_none() {
                s.chart_drag = Some(s.charts.clone());
            }
            if let Some(chart) = charts::find_mut(&mut s.charts, id) {
                page_layout::place(chart, &page, frame);
            }
            if done {
                s.charts_changed();
                if let Some(before) = s.chart_drag.take() {
                    s.chart_log.charts_step(before, s.charts.clone());
                }
            }
        }
        Gesture::Remove => ui_chart::apply(s, id, ui_chart::Change::Delete),
    }
}

/// The adorner's event as what it means here.
fn gesture_of(event: &SelectionAdornerEvent) -> Option<(usize, Gesture)> {
    let n = usize::try_from(*event.indices.as_ref().first()?).ok()?;
    let frame = event.frames.as_ref().first().map(|f| Frame { x: f.x, y: f.y, width: f.width, height: f.height });
    match event.kind {
        SelectionAdornerEventKind::Select | SelectionAdornerEventKind::Activate => Some((n, Gesture::Pick)),
        SelectionAdornerEventKind::Transform | SelectionAdornerEventKind::Commit | SelectionAdornerEventKind::Nudge => {
            if event.handle == AdornerHandle::Rotate {
                return None;
            }
            let done = event.kind != SelectionAdornerEventKind::Transform;
            frame.map(|frame| (n, Gesture::Frame { frame, done }))
        }
        SelectionAdornerEventKind::Delete => Some((n, Gesture::Remove)),
        _ => None,
    }
}

/// The pointer and keys on a page.
extern "C" fn on_event(mut data: RefAny, mut info: CallbackInfo, event: SelectionAdornerEvent) -> Update {
    let Some((mut app, page)) = data.downcast_ref::<PageRef>().map(|r| (r.app.clone(), r.page)) else {
        return Update::DoNothing;
    };
    let Some((n, gesture)) = gesture_of(&event) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |_, _, s| act(s, page, n, gesture))
}

#[cfg(test)]
#[path = "ui_pages_test.rs"]
mod ui_pages_test;
