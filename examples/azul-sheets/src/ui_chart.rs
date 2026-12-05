//! The chart pane: the options of the chart (its type) and a live preview of the selected range, drawn by azul's `Chart` widget from
//! the same snapshot as the grid. A quick action in the sidebar, or Insert > Chart, opens it in the pane on demand.
//!
//! The workbook engine (IronCalc) has no charts, so the chart cannot be placed in the sheet: the Insert button stands there, disabled,
//! and says why. What the pane delivers is the configuration and the preview.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, DropDownOnChoiceChangeCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    vec::{ChartPointVec, StringVec},
    widgets::{Button, Chart, ChartKind, ChartPoint, ChartSeries, DropDown},
};
use azul_appkit::l10n::{label, t, t_args, Arg};

use crate::{action_ref, chart_data, ids, on_action, range_text, strs, with_app, Action, AppState};

/// The chart types the pane offers, in the order of its drop-down: what each draws and the key of its name.
pub(crate) static KINDS: [(ChartKind, &str); 7] = [
    (ChartKind::Line, "azsheets-chart-kind-line"),
    (ChartKind::Area, "azsheets-chart-kind-area"),
    (ChartKind::Bar, "azsheets-chart-kind-bar"),
    (ChartKind::StackedBar, "azsheets-chart-kind-stacked"),
    (ChartKind::Scatter, "azsheets-chart-kind-scatter"),
    (ChartKind::Pie, "azsheets-chart-kind-pie"),
    (ChartKind::Donut, "azsheets-chart-kind-donut"),
];

/// The preview's size in px: the pane of a desktop is 320 px wide by default (less its padding) and a phone is 360 dp.
const PREVIEW_WIDTH: f32 = 280.0;
const PREVIEW_HEIGHT: f32 = 220.0;

/// What the person chose in the pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartDraft {
    /// The index of the type in [`KINDS`].
    pub kind: usize,
}

impl Default for ChartDraft {
    /// Columns, as in every spreadsheet.
    fn default() -> Self {
        Self { kind: 2 }
    }
}

impl ChartDraft {
    /// The type the choice names (a choice past the list is the last one).
    #[must_use]
    pub fn chart_kind(self) -> ChartKind {
        KINDS[self.kind.min(KINDS.len() - 1)].0
    }
}

/// The drop-down's choice.
extern "C" fn on_kind(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, &mut info, |_, _, s| s.chart.kind = index.min(KINDS.len() - 1))
}

/// The chart of `data` as the Chart widget draws it, `width` x `height` px: the preview of the pane and the page of the PDF.
#[must_use]
pub(crate) fn chart_dom(kind: ChartKind, data: &chart_data::ChartData, width: f32, height: f32) -> Dom {
    let mut chart = Chart::create(kind, width, height);
    let names: Vec<AzString> = if data.categories.is_empty() {
        // no text column: the categories are the rows' numbers
        let rows = data.series.first().map_or(0, |s| s.values.len());
        (1..=rows).map(|n| AzString::from(n.to_string())).collect()
    } else {
        data.categories.iter().map(|c| AzString::from(c.as_str())).collect()
    };
    chart = chart.with_categories(StringVec::from_vec(names));
    for (i, series) in data.series.iter().enumerate() {
        let name = if series.name.is_empty() {
            t_args("azsheets-chart-series", &[("n", Arg::from(i + 1))])
        } else {
            series.name.clone()
        };
        let points: Vec<ChartPoint> = series
            .values
            .iter()
            .enumerate()
            .map(|(at, value)| ChartPoint::create(at as f64, f64::from(*value)))
            .collect();
        chart = chart.with_added_series(ChartSeries::create(AzString::from(name), ChartPointVec::from_vec(points)));
    }
    chart.dom()
}

/// The size of the preview in the pane: a desktop's is the pane's default width, a phone's takes the width of the window beside the rail
/// (the room the pane's padding leaves) at the proportions of a wide chart.
fn preview_size(s: &AppState) -> (f32, f32) {
    if s.phone {
        let width = (s.window.0 - 2.0 * PANE_PADDING).clamp(240.0, 520.0);
        (width, (width * 0.6).round())
    } else {
        (PREVIEW_WIDTH, PREVIEW_HEIGHT)
    }
}

/// The room the pane keeps round its content, px.
const PANE_PADDING: f32 = 8.0;

/// The pane's content: the range, the type, the preview (or what is missing for one), the Insert button and why it is disabled. On a phone
/// the preview stands first: the pane is a short sheet, and the chart is what it is opened for.
#[must_use]
pub(crate) fn content(s: &AppState, app: &RefAny) -> Dom {
    let area = s.current_area();
    let data = chart_data::from_range(&s.cache, area);
    let line = |text: String| Dom::create_p_with_text(AzString::from(text)).with_css("font-size: 0.8rem; margin: 2px 0px;");
    let mut pane = Dom::create_div()
        .with_id(ids::SIDE_PANEL)
        .with_css(format!(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; padding: {PANE_PADDING}px; overflow-y: auto;"
        ));
    let range = line(t_args("azsheets-chart-range", &[("range", Arg::from(range_text(area)))]));
    let options = |pane: &mut Dom| {
        pane.add_child(line(t("azsheets-chart-type")));
        pane.add_child(
            DropDown::create(strs(KINDS.iter().map(|(_, key)| *key)))
                .with_selected(s.chart.kind.min(KINDS.len() - 1))
                .with_accessibility_name(label("azsheets-chart-type"))
                .with_on_choice_change(app.clone(), on_kind as DropDownOnChoiceChangeCallbackType)
                .dom(),
        );
    };
    let (width, height) = preview_size(s);
    let preview = |pane: &mut Dom| {
        if data.series.is_empty() {
            pane.add_child(line(t("azsheets-chart-nothing")));
        } else {
            pane.add_child(chart_dom(s.chart.chart_kind(), &data, width, height));
            if data.cut_rows > 0 || data.cut_columns > 0 {
                pane.add_child(line(t_args(
                    "azsheets-chart-cut",
                    &[
                        ("rows", Arg::from(chart_data::MAX_CATEGORIES)),
                        ("columns", Arg::from(chart_data::MAX_SERIES)),
                    ],
                )));
            }
        }
    };
    pane.add_child(range);
    if s.phone {
        preview(&mut pane);
        options(&mut pane);
    } else {
        options(&mut pane);
        preview(&mut pane);
    }
    // the engine has no charts: the Insert button stands where the insert goes and says why it does nothing; what the pane can
    // give the person is the chart itself, as a PDF page
    pane.add_child(
        Button::create(label("azsheets-chart-insert"))
            .with_disabled(label("azsheets-chart-insert-unavailable"))
            .dom()
            .with_css("flex-grow: 0; margin-top: 8px;"),
    );
    let export = Button::create(label("azsheets-chart-export-pdf"));
    let export = if data.series.is_empty() {
        export.with_disabled(label("azsheets-chart-nothing-to-export"))
    } else {
        export.with_on_click(action_ref(app, Action::ExportChartPdf), on_action as ButtonOnClickCallbackType)
    };
    pane.add_child(export.dom().with_css("flex-grow: 0; margin-top: 6px;"));
    pane
}

#[cfg(test)]
#[path = "ui_chart_test.rs"]
mod ui_chart_test;
