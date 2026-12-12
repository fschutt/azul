use super::{
    fixtures,
    render::{Look, Rendered, Renderer},
    render_test::{coverage, distinct_colors},
};
use crate::docgen::test_support::{api, load};
use crate::settings::ToolSettings;
use azul_layout::widgets::code_view::CodeTokenKind;

#[test]
fn every_widget_that_takes_its_data_from_an_app_has_a_fixture() {
    // A widget with a data hook (`with_data_source`, `with_rows`) draws what the app gives it, so
    // its picture needs sample data: a new such widget wants a fixture, or the page shows an
    // empty frame.
    let api = api();
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    let mut with_hook = Vec::new();
    for (name, class) in &version.api.get("widgets").expect("the widgets module").classes {
        let Some(functions) = class.functions.as_ref() else {
            continue;
        };
        let has = |f: &str| functions.contains_key(f);
        if has("dom") && (has("with_data_source") || has("with_rows")) {
            with_hook.push(name.clone());
        }
    }
    with_hook.sort();
    let mut fixtures: Vec<String> = fixtures::CLASSES.iter().map(|c| (*c).to_string()).collect();
    fixtures.sort();
    assert_eq!(
        with_hook, fixtures,
        "the widgets with a data hook (left) and the classes with a fixture (right) differ"
    );
}

/// A widget of each class with a fixture, as the evaluator holds it before it asks for the DOM.
fn plain_widget(class: &str) -> Box<dyn core::any::Any> {
    use azul_layout::widgets::{
        cell_grid::CellGrid,
        code_view::CodeView,
        data_table::{DataTable, DataTableColumnVec},
        icon_grid::IconGrid,
        list_view::ListView,
        terminal_view::TerminalView,
    };
    use azul_css::StringVec;
    match class {
        "CellGrid" => Box::new(CellGrid::create(10, 6)),
        "CodeView" => Box::new(CodeView::create(40)),
        "DataTable" => Box::new(DataTable::create(DataTableColumnVec::from_vec(Vec::new()), 6)),
        "IconGrid" => Box::new(IconGrid::create(24, 420.0, 220.0)),
        "ListView" => Box::new(ListView::create(StringVec::from_vec(Vec::new()))),
        "TerminalView" => Box::new(TerminalView::create()),
        other => panic!("{other} has no fixture"),
    }
}

#[test]
fn a_fixture_gives_its_widget_the_data_hook_and_leaves_other_widgets_alone() {
    use azul_layout::widgets::{
        cell_grid::CellGrid, code_view::CodeView, data_table::DataTable, icon_grid::IconGrid,
        list_view::ListView, terminal_view::TerminalView,
    };
    let prepared = |class: &str| {
        fixtures::prepare(class, plain_widget(class)).unwrap_or_else(|e| panic!("{class}: {e}"))
    };
    assert!(prepared("CellGrid").downcast::<CellGrid>().expect("a CellGrid").data_source.is_some());
    assert!(prepared("CodeView").downcast::<CodeView>().expect("a CodeView").data_source.is_some());
    assert!(prepared("DataTable").downcast::<DataTable>().expect("a DataTable").data_source.is_some());
    assert!(prepared("IconGrid").downcast::<IconGrid>().expect("an IconGrid").data_source.is_some());
    assert_eq!(
        prepared("ListView").downcast::<ListView>().expect("a ListView").rows.as_ref().len(),
        fixtures::LIST_ROWS.len()
    );
    assert!(prepared("TerminalView")
        .downcast::<TerminalView>()
        .expect("a TerminalView")
        .data_source
        .is_some());
    // Any other class is handed back as it is, and a widget of another type is refused.
    let button = fixtures::prepare("Button", Box::new(7_u32)).expect("a widget with no fixture");
    assert_eq!(*button.downcast::<u32>().expect("the same object"), 7);
    assert!(fixtures::prepare("DataTable", Box::new(7_u32)).is_err());
}

#[test]
fn the_data_the_fixtures_give_is_content() {
    use azul_core::refany::RefAny;
    use azul_layout::widgets::{
        cell_grid::{CellGridCellKind, CellGridCellRef},
        data_table::DataTableCellRef,
        terminal_view::TerminalGridSize,
    };
    // The table: six rows of a name with an icon, a size and a date, then nothing.
    for row in 0..6 {
        for column in 0..3 {
            let cell = fixtures::data_table_cell(RefAny::new(()), DataTableCellRef { row, column });
            assert!(!cell.text.as_str().is_empty(), "table cell {row},{column}");
            assert_eq!(!cell.icon.as_str().is_empty(), column == 0, "icon of {row},{column}");
        }
    }
    let past = fixtures::data_table_cell(RefAny::new(()), DataTableCellRef { row: 6, column: 0 });
    assert!(past.text.as_str().is_empty());
    // The grid: a header, six lines and their totals; numbers are numbers, the rest after is empty.
    let at = |row, column| fixtures::cell_grid_cell(RefAny::new(()), CellGridCellRef { row, column });
    assert_eq!(at(0, 0).text.as_str(), "Budget");
    assert_eq!(at(1, 1).kind, CellGridCellKind::Number);
    assert_eq!(at(7, 0).text.as_str(), "Total");
    let grand_total: u32 = fixtures::BUDGET.iter().map(|(_, months)| months.iter().sum::<u32>()).sum();
    assert_eq!(at(7, 5).text.as_str(), grand_total.to_string());
    assert_eq!(at(8, 0).kind, CellGridCellKind::Empty);
    assert_eq!(at(1, 6).kind, CellGridCellKind::Empty);
    // The icons: eight names, the 9th item has the name of the 1st with its own number.
    let item = |i| fixtures::icon_grid_item(RefAny::new(()), i);
    assert_ne!(item(0).label.as_str(), item(1).label.as_str());
    assert_ne!(item(0).label.as_str(), item(8).label.as_str());
    assert_eq!(item(0).icon.as_str(), item(8).icon.as_str());
    // The code: colored lines, then empty ones up to the count the definition names.
    assert!(!fixtures::code_view_line(RefAny::new(()), 3).spans.as_ref().is_empty());
    assert!(fixtures::code_view_line(RefAny::new(()), 39).text.as_str().is_empty());
    // The list: the four cells of each row.
    for row in fixtures::list_view_rows().as_ref() {
        assert_eq!(row.cells.as_ref().len(), 4);
    }
    // The terminal fills the rows the view has, whatever the number, and shows the build.
    for rows in [1, 4, 12, 40] {
        let screen = fixtures::terminal_screen(RefAny::new(()), TerminalGridSize::create(80, rows));
        assert_eq!(screen.lines.as_ref().len(), rows as usize, "{rows} rows");
    }
    let screen = fixtures::terminal_screen(RefAny::new(()), TerminalGridSize::create(80, 12));
    assert_eq!(screen.lines.as_ref()[0].text().as_str(), "~/my-app $ cargo build");
}

#[test]
fn the_picture_of_a_class_with_a_fixture_is_drawn_in_every_look() {
    // The data tests above say what the fixtures hold; this says the widget draws it in each of
    // the four looks: a picture, not a blank, with the many colors of text and of fills.
    let api = api();
    let catalog = load(&api);
    let renderer = Renderer::new(&ToolSettings::default()).expect("renderer");
    let mut report = Vec::new();
    let mut weak = Vec::new();
    for look in Look::ALL {
        for class in fixtures::CLASSES {
            let w = catalog
                .widgets
                .iter()
                .find(|w| w.class == class)
                .unwrap_or_else(|| panic!("{class} has no definition"));
            let module = catalog.module(w, false).expect("lowers");
            let Rendered::Picture(shot) = renderer
                .render(&module, w.stage, w.surface, w.backdrop.as_deref(), w.frame, look)
                .unwrap_or_else(|e| panic!("{class}: {e}"))
            else {
                weak.push(format!("{class} {look:?}: draws nothing"));
                continue;
            };
            let (share, colors) = (coverage(&shot), distinct_colors(&shot));
            report.push(format!("{class} {look:?}: {share:.1}% drawn, {colors} colors"));
            if colors < MIN_COLORS {
                weak.push(format!("{class} {look:?}: {colors} colors"));
            }
        }
    }
    println!("[fixtures] {}", report.join("; "));
    assert!(
        weak.is_empty(),
        "pictures with too little in them: {}\nall: {}",
        weak.join(", "),
        report.join(", ")
    );
}

#[test]
fn a_capture_tile_without_a_frame_is_a_dark_ground_with_a_glyph_in_every_look() {
    // The page opens no camera and captures no screen, so the tiles show what an app shows
    // before the first frame: the ground fills the stage, and the glyph of the device is on it.
    static GROUND: [u8; 3] = [0x1a, 0x1b, 0x1e];
    let api = api();
    let catalog = load(&api);
    let renderer = Renderer::new(&ToolSettings::default()).expect("renderer");
    for look in Look::ALL {
        for class in ["CameraWidget", "ScreenCaptureWidget"] {
            let w = catalog
                .widgets
                .iter()
                .find(|w| w.class == class)
                .unwrap_or_else(|| panic!("{class} has no definition"));
            assert!(w.blank.is_none(), "{class}: the tile has a picture, so no <blank>");
            let module = catalog.module(w, false).expect("lowers");
            let Rendered::Picture(shot) = renderer
                .render(&module, w.stage, w.surface, w.backdrop.as_deref(), w.frame, look)
                .unwrap_or_else(|e| panic!("{class}: {e}"))
            else {
                panic!("{class} {look:?}: draws nothing");
            };
            let total = shot.rgba.len() / 4;
            let ground = shot.rgba.chunks_exact(4).filter(|px| px[..3] == GROUND).count();
            let share = ground as f32 * 100.0 / total as f32;
            assert!(share > 85.0, "{class} {look:?}: the ground fills {share:.1}% of the stage");
            // The glyph is the rest: a shape in a light grey, so its edge has many greys.
            let glyph = total - ground;
            assert!(glyph > total / 200, "{class} {look:?}: the glyph is {glyph} of {total} pixels");
            assert!(distinct_colors(&shot) >= 8, "{class} {look:?}: the glyph has no edge");
        }
    }
}

/// The least number of distinct colors of the picture of a class with a fixture (the smallest
/// measured is 3100).
const MIN_COLORS: usize = 1_000;

/// The text and the kind of each colored run of `line`.
fn spans(line: &str) -> Vec<(&str, CodeTokenKind)> {
    fixtures::tokens(line)
        .into_iter()
        .map(|(start, end, kind)| (&line[start..end], kind))
        .collect()
}

#[test]
fn the_highlighter_colors_keywords_calls_types_numbers_and_comments() {
    assert_eq!(
        spans("fn main() {"),
        [("fn", CodeTokenKind::Keyword), ("main", CodeTokenKind::Function)]
    );
    assert_eq!(
        spans("    let p = Point::new(3.0, 4.0);"),
        [
            ("let", CodeTokenKind::Keyword),
            ("Point", CodeTokenKind::Type),
            ("new", CodeTokenKind::Function),
            ("3.0", CodeTokenKind::Number),
            ("4.0", CodeTokenKind::Number),
        ]
    );
    assert_eq!(
        spans("// A point on the plane."),
        [("// A point on the plane.", CodeTokenKind::Comment)]
    );
    assert!(spans("").is_empty());
}
