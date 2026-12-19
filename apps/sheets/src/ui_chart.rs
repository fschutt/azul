//! The view of one chart: the chart on top and below it only the options of this chart. A phone shows it in the drawer that slides up from
//! the bottom (azul's `Preview`, whose header holds the chart types as icons beside the grab handle); a desktop shows it at the top of the
//! sidebar. A bubble on the sheet (`charts`, `ui_frame`) opens it; the quick action of the sidebar or Insert > Chart adds a chart anchored
//! at the bottom right corner of the selected cell and opens it.
//!
//! ```text
//! phone drawer                        desktop sidebar (its top)
//! +--------------------------+        +----------------------+
//! | ====  [~][^][|][/\][O] x |        | [~][^][|][/\][O]  x  |
//! | [   the chart          ] |        | [   the chart      ] |
//! | [/] A2:D6                |        | [/] A2:D6            |
//! | Colors  (o)(o)(o)(o)(o)  |        | Colors  (o)(o)(o)    |
//! | Series  [In columns|rows]|        | Series  [cols|rows]  |
//! | [x] Legend  [x] Gridlines|        | [x] Legend ...       |
//! +--------------------------+        +----------------------+
//! ```
//!
//! Every change is made on the chart's own record (`charts::ChartSpec`), which is saved with the workbook.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, CheckBoxOnToggleCallbackType, RefAny, SegmentedOnChangeCallbackType,
        TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, Update,
    },
    css::ColorU,
    dom::Dom,
    str::String as AzString,
    vec::{ChartPointVec, StringVec},
    widgets::{
        CheckBox, CheckBoxState, Chart, ChartColor, ChartKind, ChartPoint, ChartSeries, Segmented, SegmentedState,
    },
};
use azul_appkit::{
    edit_line::{bare_icon_button, plain_toggle, EditLine, EditLineSize},
    l10n::{label, t, t_args, Arg},
};

use crate::{
    chart_data,
    charts::{self, ChartSpec, KIND_NAMES, PALETTES},
    engine::CellArea,
    ids, with_app, AppState,
};

/// The chart types, in the order of [`KIND_NAMES`]: what each draws, the key of its name and its icon.
pub(crate) static KINDS: [(ChartKind, &str, &str); 7] = [
    (ChartKind::Line, "azsheets-chart-kind-line", "show_chart"),
    (ChartKind::Area, "azsheets-chart-kind-area", "area_chart"),
    (ChartKind::Bar, "azsheets-chart-kind-bar", "bar_chart"),
    (ChartKind::StackedBar, "azsheets-chart-kind-stacked", "stacked_bar_chart"),
    (ChartKind::Scatter, "azsheets-chart-kind-scatter", "scatter_plot"),
    (ChartKind::Pie, "azsheets-chart-kind-pie", "pie_chart"),
    (ChartKind::Donut, "azsheets-chart-kind-donut", "donut_large"),
];

/// The colours of the schemes after the first (which is the chart's own palette): four colours each, then the scheme starts again.
static SCHEMES: [[(u8, u8, u8); 4]; 4] = [
    [(0xb4, 0x53, 0x09), (0xd9, 0x77, 0x06), (0xf5, 0x9e, 0x0b), (0x92, 0x40, 0x0e)],
    [(0x1d, 0x4e, 0xd8), (0x0e, 0x74, 0x90), (0x25, 0x63, 0xeb), (0x0f, 0x76, 0x6e)],
    [(0x4d, 0x7c, 0x0f), (0x65, 0xa3, 0x0d), (0x7c, 0x2d, 0x12), (0x57, 0x53, 0x4e)],
    [(0x1f, 0x29, 0x37), (0x4b, 0x55, 0x63), (0x6b, 0x72, 0x80), (0x9c, 0xa3, 0xaf)],
];

/// The swatch colour of scheme `index` for its button (the first colour of the scheme; the chart's own palette shows the accent blue).
#[must_use]
pub(crate) fn swatch_of(index: u8) -> (u8, u8, u8) {
    match index {
        0 => (0x2b, 0x57, 0x9a),
        n => SCHEMES[usize::from(n - 1).min(SCHEMES.len() - 1)][0],
    }
}

/// The chart's type as the Chart widget names it.
#[must_use]
pub(crate) fn kind_of(spec: &ChartSpec) -> ChartKind {
    KINDS[spec.kind_index()].0
}

/// The size of the chart in the drawer, in px: the width of the drawer less its padding (a phone's drawer is as wide as the window, a
/// desktop's as wide as the person left it), and three fifths of that for the height.
#[must_use]
pub(crate) fn chart_size(s: &AppState) -> (f32, f32) {
    let room = if s.phone {
        s.window.0
    } else if s.pane_size > 0.0 {
        s.pane_size
    } else {
        DRAWER_WIDTH_DEFAULT
    };
    let width = (room - 2.0 * PANE_PADDING).clamp(240.0, 720.0);
    (width, (width * 0.6).round())
}

/// The width a desktop's drawer opens with, in px (azul's `PREVIEW_WIDTH_DEFAULT`).
const DRAWER_WIDTH_DEFAULT: f32 = 320.0;

/// The room the view keeps around its content, in pixels.
const PANE_PADDING: f32 = 12.0;

/// The range of the chart as the area the engine knows.
#[must_use]
pub(crate) fn area_of(spec: &ChartSpec) -> CellArea {
    CellArea::spanning(spec.sheet, spec.first_row, spec.first_column, spec.last_row, spec.last_column)
}

/// The chart of `data` as the Chart widget draws it, `width` x `height` px: the view and the page of the PDF.
#[must_use]
pub(crate) fn chart_dom(spec: &ChartSpec, title: &str, data: &chart_data::ChartData, width: f32, height: f32) -> Dom {
    let mut chart = Chart::create(kind_of(spec), width, height)
        .with_title(AzString::from(title))
        .with_show_legend(spec.legend)
        .with_show_grid(spec.grid);
    let names: Vec<AzString> = if data.categories.is_empty() {
        // no text column: the categories are the rows' numbers
        let rows = data.series.first().map_or(0, |s| s.values.len());
        (1..=rows).map(|n| AzString::from(n.to_string())).collect()
    } else {
        data.categories.iter().map(|c| AzString::from(c.as_str())).collect()
    };
    chart = chart.with_categories(StringVec::from_vec(names));
    let scheme = spec.palette_index();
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
        let mut one = ChartSeries::create(AzString::from(name), ChartPointVec::from_vec(points));
        if scheme > 0 {
            let colours = &SCHEMES[usize::from(scheme - 1).min(SCHEMES.len() - 1)];
            let (r, g, b) = colours[i % colours.len()];
            one = one.with_color(ChartColor::same(ColorU::rgb(r, g, b)));
        }
        chart = chart.with_added_series(one);
    }
    chart.dom()
}

/// The title of chart `spec` among `charts`: the person's, else "Chart n".
#[must_use]
pub(crate) fn title_of(charts: &[ChartSpec], spec: &ChartSpec) -> String {
    let own = spec.title.trim();
    if own.is_empty() {
        t_args("azsheets-chart-name", &[("n", Arg::from(charts::number_of(charts, spec.id).max(1)))])
    } else {
        own.to_string()
    }
}

/// The title of the open chart as an edit line with a pencil in front: what is typed while it is edited, else the chart's title. Return
/// or leaving the line gives the chart the title (one Undo step); Escape keeps the one it had.
fn title_line(s: &AppState, app: &RefAny, spec: &ChartSpec) -> Dom {
    let text = s.chart_title.clone().unwrap_or_else(|| title_of(&s.charts, spec));
    let reporting = || RefAny::new(crate::FieldRef { app: app.clone(), field: crate::Field::ChartTitle });
    EditLine::create(ids::CHART_TITLE.as_str(), &text, "azsheets-chart-title")
        .with_size(EditLineSize::Small)
        .with_pencil(true)
        .with_on_text(reporting(), crate::on_field_text as TextInputOnTextInputCallbackType)
        .with_on_key(reporting(), crate::on_field_key as TextInputOnVirtualKeyDownCallbackType)
        .with_on_focus_lost(reporting(), crate::on_field_blur as TextInputOnFocusLostCallbackType)
        .dom(s.phone)
}

/// What a control of the view does to its chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Kind(usize),
    Palette(u8),
    ByRows(bool),
    Legend(bool),
    Grid(bool),
    Delete,
    Close,
}

/// What a control carries to its callback.
struct ChangeRef {
    app: RefAny,
    chart: u32,
    change: Change,
}

fn change_ref(app: &RefAny, chart: u32, change: Change) -> RefAny {
    RefAny::new(ChangeRef { app: app.clone(), chart, change })
}

/// Makes `change` on chart `id`; a change is a step of Undo, and the workbook has unwritten changes (the charts are saved with it).
pub(crate) fn apply(s: &mut AppState, id: u32, change: Change) {
    match change {
        Change::Close => {
            s.chart_open = None;
            if s.panel == crate::Panel::Chart {
                s.panel = crate::Panel::None;
            }
        }
        Change::Delete => {
            s.edit_charts(|charts| charts::remove(charts, id));
            s.chart_open = None;
            if s.panel == crate::Panel::Chart {
                s.panel = crate::Panel::None;
            }
        }
        Change::Kind(i) => s.edit_charts(|charts| {
            if let Some(spec) = charts::find_mut(charts, id) {
                spec.kind = KIND_NAMES[i.min(KIND_NAMES.len() - 1)].to_string();
            }
        }),
        Change::Palette(n) => s.edit_charts(|charts| {
            if let Some(spec) = charts::find_mut(charts, id) {
                spec.palette = n.min(PALETTES - 1);
            }
        }),
        Change::ByRows(on) => s.edit_charts(|charts| {
            if let Some(spec) = charts::find_mut(charts, id) {
                spec.by_rows = on;
            }
        }),
        Change::Legend(on) => s.edit_charts(|charts| {
            if let Some(spec) = charts::find_mut(charts, id) {
                spec.legend = on;
            }
        }),
        Change::Grid(on) => s.edit_charts(|charts| {
            if let Some(spec) = charts::find_mut(charts, id) {
                spec.grid = on;
            }
        }),
    }
}

extern "C" fn on_button(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, chart, change)) = data.downcast_ref::<ChangeRef>().map(|r| (r.app.clone(), r.chart, r.change)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |_, _, s| apply(s, chart, change))
}

extern "C" fn on_check(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    let Some((mut app, chart, change)) = data.downcast_ref::<ChangeRef>().map(|r| (r.app.clone(), r.chart, r.change)) else {
        return Update::DoNothing;
    };
    let on = state.checked;
    with_app(&mut app, &mut info, |_, _, s| {
        let change = match change {
            Change::Legend(_) => Change::Legend(on),
            Change::Grid(_) => Change::Grid(on),
            other => other,
        };
        apply(s, chart, change);
    })
}

extern "C" fn on_grouping(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let Some((mut app, chart)) = data.downcast_ref::<ChangeRef>().map(|r| (r.app.clone(), r.chart)) else {
        return Update::DoNothing;
    };
    let by_rows = state.selected_index == 1;
    with_app(&mut app, &mut info, |_, _, s| apply(s, chart, Change::ByRows(by_rows)))
}

/// A button of the types row: the icon of a chart type, in the accent color while it is the chart's type.
fn type_button(app: &RefAny, spec: &ChartSpec, index: usize, phone: bool) -> Dom {
    let (_, key, icon) = KINDS[index];
    let on = spec.kind_index() == index;
    // a finger needs 48 dp; a pointer needs less, and the seven types share the width of a narrow drawer, each cell shrinking to a least
    let size = if phone {
        "flex: 0 0 auto; min-width: 48px; min-height: 48px; margin: 0px;"
    } else {
        "flex: 1 1 28px; min-width: 22px; max-width: 34px; min-height: 34px; margin: 0px;"
    };
    bare_icon_button(
        icon,
        label(key),
        change_ref(app, spec.id, Change::Kind(index)),
        on_button as ButtonOnClickCallbackType,
        Some(on),
        None,
        20,
        size,
    )
}

/// The chart types as icon buttons, the selected one marked.
fn types_row(app: &RefAny, spec: &ChartSpec, phone: bool) -> Dom {
    let mut row = Dom::create_div()
        .with_id(ids::CHART_TYPES)
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 1; flex-shrink: 1; min-width: 0px; overflow: hidden;");
    for index in 0..KINDS.len() {
        row.add_child(type_button(app, spec, index, phone));
    }
    row
}

/// The cross that closes the view.
fn close_key(app: &RefAny, spec: &ChartSpec, phone: bool) -> Dom {
    azul_appkit::drawer::close_button("azsheets-close", change_ref(app, spec.id, Change::Close), on_button as ButtonOnClickCallbackType, phone)
}

/// The title of the view as a row of its own that keeps its height: the edit line at the left and, on a phone, the cross at the right.
/// The row neither grows nor shrinks, so the drawer's spare height goes under the options and not around the title.
fn title_row(s: &AppState, app: &RefAny, spec: &ChartSpec) -> Dom {
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 0; flex-shrink: 0; min-width: 0px;")
        .with_child(Dom::create_div().with_css("flex-grow: 1; min-width: 0px;").with_child(title_line(s, app, spec)));
    if s.phone {
        row.add_child(close_key(app, spec, true));
    }
    row
}

/// The header of the view: on a desktop the chart types (the selected one marked) and the cross that closes it. A phone's bottom drawer
/// has the grip alone in its header bar: the title and the cross are the first row of the body, under the grip, and the types the second
/// (`None`: no header of the app's).
#[must_use]
pub(crate) fn header(s: &AppState, app: &RefAny) -> Option<Dom> {
    let spec = charts::find(&s.charts, s.chart_open?)?;
    if s.phone {
        return None;
    }
    Some(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px;")
            .with_child(types_row(app, spec, false))
            .with_child(close_key(app, spec, s.phone)),
    )
}

/// A check box in a line of its own: the words at the left, the box at the right end.
fn check(app: &RefAny, spec: &ChartSpec, change: Change, name: &str, on: bool, phone: bool) -> Dom {
    azul_appkit::drawer::option_row(
        name,
        CheckBox::create(on)
            .with_on_toggle(change_ref(app, spec.id, change), on_check as CheckBoxOnToggleCallbackType)
            .with_accessibility_name(label(name))
            .dom(),
        phone,
    )
}

/// The buttons of the colour schemes, the chosen one ringed.
fn palette_row(app: &RefAny, spec: &ChartSpec) -> Dom {
    let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; align-items: center;");
    for index in 0..PALETTES {
        let (r, g, b) = swatch_of(index);
        let chosen = spec.palette_index() == index;
        // the ring is the ink of the text, so it shows on a light and on a dark ground
        let ring = if chosen { "2px solid system:text" } else { "2px solid transparent" };
        let swatch = plain_toggle(
            &format!(
                "width: 22px; height: 22px; min-width: 22px; flex-shrink: 0; margin: 0px 4px 0px 0px; padding: 0px; border-radius: 11px; \
                 background: rgb({r}, {g}, {b}); border: {ring};"
            ),
            AzString::from(t_args("azsheets-chart-palette", &[("n", Arg::from(usize::from(index) + 1))])),
            Some(chosen),
            change_ref(app, spec.id, Change::Palette(index)),
            on_button as ButtonOnClickCallbackType,
            Vec::new(),
        );
        row.add_child(swatch);
    }
    row
}

/// The body of the view: the chart, then the options that belong to it.
#[must_use]
pub(crate) fn body(s: &AppState, app: &RefAny) -> Option<Dom> {
    let spec = charts::find(&s.charts, s.chart_open?)?;
    let data = chart_data::from_range_by(&s.cache, area_of(spec), spec.by_rows);
    let line = |text: String| Dom::create_p_with_text(AzString::from(text)).with_css("font-size: 0.8rem; margin: 2px 0px;");
    let mut view = Dom::create_div().with_id(ids::SIDE_PANEL).with_css(format!(
        "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; padding: {PANE_PADDING}px; overflow-y: auto;"
    ));
    let (width, height) = chart_size(s);
    view.add_child(title_row(s, app, spec));
    if s.phone {
        view.add_child(types_row(app, spec, true));
    }
    if data.series.is_empty() {
        view.add_child(line(t("azsheets-chart-nothing")));
    } else {
        view.add_child(chart_dom(spec, &title_of(&s.charts, spec), &data, width, height));
        if data.cut_rows > 0 || data.cut_columns > 0 {
            view.add_child(line(t_args(
                "azsheets-chart-cut",
                &[("rows", Arg::from(chart_data::MAX_CATEGORIES)), ("columns", Arg::from(chart_data::MAX_SERIES))],
            )));
        }
    }
    view.add_child(azul_appkit::drawer::option_row("azsheets-chart-colors", palette_row(app, spec), s.phone));
    view.add_child(azul_appkit::drawer::option_row(
        "azsheets-chart-grouping",
        Segmented::create(crate::strs(["azsheets-chart-by-columns", "azsheets-chart-by-rows"]))
            .with_selected_index(usize::from(spec.by_rows))
            .with_on_change(change_ref(app, spec.id, Change::ByRows(false)), on_grouping as SegmentedOnChangeCallbackType)
            .dom(),
        s.phone,
    ));
    view.add_child(check(app, spec, Change::Legend(!spec.legend), "azsheets-chart-legend", spec.legend, s.phone));
    // the axes belong to the types that have them: a pie has none, so it has no gridlines to switch
    if spec.has_axes() {
        view.add_child(check(app, spec, Change::Grid(!spec.grid), "azsheets-chart-gridlines", spec.grid, s.phone));
    }
    view.add_child(azul_appkit::drawer::delete_button(
        "azsheets-chart-delete",
        change_ref(app, spec.id, Change::Delete),
        on_button as ButtonOnClickCallbackType,
    ));
    Some(view)
}

/// The chart view on `sheet` anchored where the person stands: what the quick action and Insert > Chart do. The chart anchored at the active
/// cell opens; with none there, a new one is anchored at the cell's bottom right corner, drawing the selected range (the block of filled
/// cells around a single cell).
pub(crate) fn open_or_add(s: &mut AppState) -> Option<u32> {
    let at = s.active();
    if let Some(spec) = charts::on_sheet(&s.charts, s.sheet).find(|c| c.row == at.row && c.column == at.column) {
        return Some(spec.id);
    }
    let selected = s.current_area();
    let area = if selected.width <= 1 && selected.height <= 1 {
        chart_data::region_around(&s.cache, s.sheet, at.row, at.column)
    } else {
        selected
    };
    let sheet = s.sheet;
    s.edit_charts(|charts| {
        let id = charts::add(charts, sheet, (at.row, at.column), (area.row, area.column, area.last_row(), area.last_column()))?;
        // the default title is written in, so the chart keeps its name when charts before it go
        let title = t_args("azsheets-chart-name", &[("n", Arg::from(charts::number_of(charts, id)))]);
        if let Some(spec) = charts::find_mut(charts, id) {
            spec.title = title;
        }
        Some(id)
    })
}

#[cfg(test)]
#[path = "ui_chart_test.rs"]
mod ui_chart_test;
