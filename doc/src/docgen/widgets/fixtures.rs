//! Sample data for the widgets whose content an app hands in through a callback.
//!
//! A data table, a list, an icon grid, a code view, a cell grid and a terminal draw what an app
//! gives them: the cells, the rows, the items, the lines, the screen. The XML of a definition can
//! set the shape (the columns, the counts) but not that data, so their picture was an empty
//! frame. The page asks [`prepare`] for the widget just before its `dom()`: the fixture of the
//! class sets the data hook with the real widget API, and the widget builds its DOM as it does
//! for an app. The code on the page stays the plain widget, and neither the widget nor the
//! engine knows of the fixture.

use core::any::Any;

use azul_core::{
    dom::{Dom, DomVec},
    refany::RefAny,
};
use azul_css::AzString;
use azul_layout::widgets::{
    cell_grid::{
        CellGrid, CellGridCell, CellGridCellKind, CellGridCellRef, CellGridDataSourceCallbackType,
    },
    code_view::{
        CodeTokenKind, CodeView, CodeViewDataSourceCallbackType, CodeViewLine, CodeViewSpan,
        CodeViewSpanVec,
    },
    data_table::{DataTable, DataTableCell, DataTableCellRef, DataTableDataSourceCallbackType},
    icon_grid::{IconGrid, IconGridDataSourceCallbackType, IconGridItem},
    list_view::{ListView, ListViewRow, ListViewRowVec},
    terminal_view::{
        TerminalColor, TerminalCursor, TerminalCursorShape, TerminalGridSize, TerminalLine,
        TerminalLineVec, TerminalRun, TerminalRunVec, TerminalScreen, TerminalStyle, TerminalView,
        TerminalViewDataSourceCallbackType,
    },
};

use super::eval::{take, Value};

/// The classes that have a fixture (api.json names).
pub static CLASSES: [&str; 6] = [
    "CellGrid",
    "CodeView",
    "DataTable",
    "IconGrid",
    "ListView",
    "TerminalView",
];

/// The widget `widget` of the class `class`, with the sample data of the class when it has a
/// fixture; any other widget is returned as it is.
///
/// # Errors
/// `widget` is not the type of `class`.
pub fn prepare(class: &str, widget: Box<dyn Any>) -> Result<Box<dyn Any>, String> {
    match class {
        "CellGrid" => with(widget, |w: CellGrid| {
            w.with_data_source(RefAny::new(()), cell_grid_cell as CellGridDataSourceCallbackType)
        }),
        "CodeView" => with(widget, |w: CodeView| {
            w.with_data_source(RefAny::new(()), code_view_line as CodeViewDataSourceCallbackType)
        }),
        "DataTable" => with(widget, |w: DataTable| {
            w.with_data_source(
                RefAny::new(()),
                data_table_cell as DataTableDataSourceCallbackType,
            )
        }),
        "IconGrid" => with(widget, |w: IconGrid| {
            w.with_data_source(RefAny::new(()), icon_grid_item as IconGridDataSourceCallbackType)
        }),
        "ListView" => with(widget, |w: ListView| w.with_rows(list_view_rows())),
        "TerminalView" => with(widget, |w: TerminalView| {
            w.with_data_source(
                RefAny::new(()),
                terminal_screen as TerminalViewDataSourceCallbackType,
            )
        }),
        _ => Ok(widget),
    }
}

/// The classes whose box comes from the container, and the style that gives them the stage's box.
/// A table and a code view show as many rows as the box they stand in has height, and a box with no
/// height of its own is the 150 px of an empty view. A camera or screen tile has the size of its
/// frames until an app sizes it. An app puts them in a container that fills its window; the picture
/// puts them in the stage.
static FILLS_ITS_CONTAINER: [(&str, &str); 4] = [
    ("CameraWidget", "width: 100%; height: 100%;"),
    ("CodeView", "height: 100%;"),
    ("DataTable", "height: 100%;"),
    ("ScreenCaptureWidget", "width: 100%; height: 100%;"),
];

/// The `Dom` of the widget of `class`, as the stage holds it: a widget that takes its box from
/// its container fills the stage.
///
/// # Errors
/// `dom` is no `Dom`.
pub fn place(class: &str, dom: Value) -> Result<Value, String> {
    let Some((_, style)) = FILLS_ITS_CONTAINER.iter().find(|(name, _)| *name == class) else {
        return Ok(dom);
    };
    match dom {
        Value::Obj(object) => {
            let dom = take::<Dom>(object, "Dom")?;
            Ok(Value::obj(dom.with_css(style)))
        }
        _ => Err("a Dom was expected".to_string()),
    }
}

/// `widget` as a `T`, changed by `change`.
fn with<T: Any>(widget: Box<dyn Any>, change: impl FnOnce(T) -> T) -> Result<Box<dyn Any>, String> {
    let widget = take::<T>(widget, core::any::type_name::<T>())?;
    Ok(Box::new(change(widget)))
}

// ---- the data table ----

/// One row of the table: a file, the text of its cells and the numbers the cells sort by.
pub struct FileRow {
    pub name: &'static str,
    pub icon: &'static str,
    pub size: &'static str,
    pub size_kb: f64,
    pub modified: &'static str,
    pub modified_day: f64,
}

/// The rows of the data table.
pub static FILE_ROWS: [FileRow; 6] = [
    FileRow {
        name: "Quarterly report.docx",
        icon: "description",
        size: "48 KB",
        size_kb: 48.0,
        modified: "Dec 8, 2026",
        modified_day: 20_261_208.0,
    },
    FileRow {
        name: "Budget 2027.xlsx",
        icon: "table_chart",
        size: "212 KB",
        size_kb: 212.0,
        modified: "Dec 5, 2026",
        modified_day: 20_261_205.0,
    },
    FileRow {
        name: "Roadmap.pptx",
        icon: "slideshow",
        size: "1.8 MB",
        size_kb: 1_800.0,
        modified: "Dec 3, 2026",
        modified_day: 20_261_203.0,
    },
    FileRow {
        name: "Invoice 2026-041.pdf",
        icon: "picture_as_pdf",
        size: "96 KB",
        size_kb: 96.0,
        modified: "Nov 28, 2026",
        modified_day: 20_261_128.0,
    },
    FileRow {
        name: "Team photo.jpg",
        icon: "image",
        size: "3.4 MB",
        size_kb: 3_400.0,
        modified: "Nov 21, 2026",
        modified_day: 20_261_121.0,
    },
    FileRow {
        name: "Notes.txt",
        icon: "text_snippet",
        size: "2 KB",
        size_kb: 2.0,
        modified: "Nov 2, 2026",
        modified_day: 20_261_102.0,
    },
];

pub extern "C" fn data_table_cell(_: RefAny, at: DataTableCellRef) -> DataTableCell {
    let Some(row) = FILE_ROWS.get(at.row as usize) else {
        return DataTableCell::empty();
    };
    match at.column {
        0 => DataTableCell::create_text(AzString::from(row.name))
            .with_icon(AzString::from(row.icon)),
        1 => DataTableCell::create(AzString::from(row.size), row.size_kb),
        2 => DataTableCell::create(AzString::from(row.modified), row.modified_day),
        _ => DataTableCell::empty(),
    }
}

// ---- the list ----

/// The rows of the list: a name, a type, a size and a date.
pub static LIST_ROWS: [[&str; 4]; 5] = [
    ["Documents", "Folder", "-", "Dec 8, 2026"],
    ["Report.docx", "Word document", "48 KB", "Dec 8, 2026"],
    ["Budget 2027.xlsx", "Spreadsheet", "212 KB", "Dec 5, 2026"],
    ["Roadmap.pptx", "Presentation", "1.8 MB", "Dec 3, 2026"],
    ["Team photo.jpg", "Image", "3.4 MB", "Nov 21, 2026"],
];

pub fn list_view_rows() -> ListViewRowVec {
    ListViewRowVec::from_vec(
        LIST_ROWS
            .iter()
            .map(|row| ListViewRow {
                cells: DomVec::from_vec(
                    row.iter()
                        .map(|text| Dom::create_text_do_not_use_without_block_level_wrapper(*text))
                        .collect::<Vec<_>>(),
                ),
                height: None.into(),
            })
            .collect::<Vec<_>>(),
    )
}

// ---- the icon grid ----

/// The names of the items of the grid, with the icon of each; the grid cycles through them.
pub static ICON_ITEMS: [(&str, &str); 8] = [
    ("Holiday", "image"),
    ("Invoices", "folder"),
    ("Report", "description"),
    ("Recording", "movie"),
    ("Budget", "table_chart"),
    ("Slides", "slideshow"),
    ("Archive", "folder_zip"),
    ("Contract", "picture_as_pdf"),
];

pub extern "C" fn icon_grid_item(_: RefAny, index: usize) -> IconGridItem {
    let (name, icon) = ICON_ITEMS[index % ICON_ITEMS.len()];
    IconGridItem::create(
        AzString::from(format!("{name} {}", index + 1)),
        AzString::from(icon),
    )
}

// ---- the code view ----

/// The lines of the code view.
pub static CODE_LINES: [&str; 17] = [
    "use std::fmt;",
    "",
    "// A point on the plane.",
    "struct Point { x: f64, y: f64 }",
    "",
    "impl Point {",
    "    fn new(x: f64, y: f64) -> Self {",
    "        Point { x, y }",
    "    }",
    "",
    "    fn norm(&self) -> f64 {",
    "        (self.x * self.x + self.y * self.y).sqrt()",
    "    }",
    "}",
    "",
    "fn main() {",
    "    let p = Point::new(3.0, 4.0);",
];

/// The words the code view colors as keywords.
static KEYWORDS: [&str; 14] = [
    "use", "struct", "impl", "fn", "let", "pub", "return", "if", "else", "for", "in", "match",
    "self", "mut",
];

pub extern "C" fn code_view_line(_: RefAny, line: u32) -> CodeViewLine {
    let text = CODE_LINES.get(line as usize).copied().unwrap_or("");
    let spans = tokens(text)
        .into_iter()
        .map(|(start, end, kind)| CodeViewSpan::create(start as u32, end as u32, kind))
        .collect::<Vec<_>>();
    CodeViewLine::create(AzString::from(text), CodeViewSpanVec::from_vec(spans))
}

/// The colored runs of one line of Rust, as byte ranges: keywords, types, calls, numbers and
/// comments. The lines are ASCII, so a byte index is a character index.
pub fn tokens(line: &str) -> Vec<(usize, usize, CodeTokenKind)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if line[i..].starts_with("//") {
            out.push((i, bytes.len(), CodeTokenKind::Comment));
            break;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let mut end = i;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let word = &line[i..end];
            let kind = if KEYWORDS.contains(&word) {
                Some(CodeTokenKind::Keyword)
            } else if bytes.get(end) == Some(&b'(') {
                Some(CodeTokenKind::Function)
            } else if word.starts_with(|ch: char| ch.is_ascii_uppercase()) || word == "f64" {
                Some(CodeTokenKind::Type)
            } else {
                None
            };
            if let Some(kind) = kind {
                out.push((i, end, kind));
            }
            i = end;
        } else if c.is_ascii_digit() {
            let mut end = i;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                end += 1;
            }
            out.push((i, end, CodeTokenKind::Number));
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

// ---- the cell grid ----

/// The months the cell grid shows in its columns after the first.
static MONTHS: [&str; 4] = ["Jan", "Feb", "Mar", "Apr"];

/// The budget lines of the cell grid and what each costs in each month.
pub static BUDGET: [(&str, [u32; 4]); 6] = [
    ("Rent", [1200, 1200, 1200, 1200]),
    ("Salaries", [8400, 8400, 8650, 8650]),
    ("Software", [320, 320, 410, 410]),
    ("Travel", [150, 640, 90, 380]),
    ("Marketing", [900, 750, 1100, 980]),
    ("Supplies", [85, 120, 64, 97]),
];

/// What the cell at `row`, `column` of the cell grid holds: the header row, a budget line, or the
/// row of totals under the lines.
fn budget_cell(row: usize, column: usize) -> Option<(String, CellGridCellKind)> {
    let text = |s: &str| Some((s.to_string(), CellGridCellKind::Text));
    let number = |n: u32| Some((n.to_string(), CellGridCellKind::Number));
    let month = |column: usize| column - 1;
    if row == 0 {
        return match column {
            0 => text("Budget"),
            1..=4 => text(MONTHS[month(column)]),
            5 => text("Total"),
            _ => None,
        };
    }
    if row == BUDGET.len() + 1 {
        return match column {
            0 => text("Total"),
            1..=4 => number(BUDGET.iter().map(|(_, months)| months[month(column)]).sum()),
            5 => number(BUDGET.iter().map(|(_, months)| months.iter().sum::<u32>()).sum()),
            _ => None,
        };
    }
    let (name, months) = BUDGET.get(row - 1)?;
    match column {
        0 => text(name),
        1..=4 => number(months[month(column)]),
        5 => number(months.iter().sum()),
        _ => None,
    }
}

pub extern "C" fn cell_grid_cell(_: RefAny, at: CellGridCellRef) -> CellGridCell {
    match budget_cell(at.row as usize, at.column as usize) {
        Some((text, kind)) => CellGridCell::create(AzString::from(text), kind),
        None => CellGridCell::empty(),
    }
}

// ---- the terminal ----

/// How a run of the terminal output is colored.
#[derive(Clone, Copy)]
enum Tone {
    Plain,
    Prompt,
    Good,
    Warn,
    Path,
}

impl Tone {
    fn style(self) -> TerminalStyle {
        let color = |index: u8| {
            TerminalStyle::colored(TerminalColor::Indexed(index), TerminalColor::Background)
        };
        match self {
            Self::Plain => TerminalStyle::create(),
            Self::Prompt | Self::Path => color(4),
            Self::Good => color(2),
            Self::Warn => color(3),
        }
    }
}

/// The output of the terminal: a build with a warning, and the prompt after it.
static OUTPUT: [&[(&str, Tone)]; 7] = [
    &[("~/my-app", Tone::Prompt), (" $ ", Tone::Plain), ("cargo build", Tone::Plain)],
    &[("   Compiling", Tone::Good), (" serde v1.0.215", Tone::Plain)],
    &[("   Compiling", Tone::Good), (" my-app v0.1.0", Tone::Plain)],
    &[("warning", Tone::Warn), (": unused variable: `x`", Tone::Plain)],
    &[("  --> ", Tone::Path), ("src/main.rs:4:9", Tone::Path)],
    &[("    Finished", Tone::Good), (" dev profile in 2.31s", Tone::Plain)],
    &[("~/my-app", Tone::Prompt), (" $ ", Tone::Plain)],
];

pub extern "C" fn terminal_screen(_: RefAny, size: TerminalGridSize) -> TerminalScreen {
    let line = |runs: &[(&str, Tone)]| {
        TerminalLine::create(TerminalRunVec::from_vec(
            runs.iter()
                .map(|(text, tone)| {
                    TerminalRun::create(
                        AzString::from(*text),
                        text.chars().count() as u32,
                        tone.style(),
                    )
                })
                .collect::<Vec<_>>(),
        ))
    };
    // The view shows `rows` lines: the last of the output when it is longer, blank ones after it
    // when it is shorter. The cursor sits after the prompt, the last line of the output.
    let rows = (size.rows as usize).max(1);
    let shown = OUTPUT.len().min(rows);
    let first = OUTPUT.len() - shown;
    let mut lines = OUTPUT[first..].iter().map(|runs| line(runs)).collect::<Vec<_>>();
    lines.resize_with(rows, || line(&[]));
    let prompt = OUTPUT.len() - 1;
    let prompt_columns = OUTPUT[prompt]
        .iter()
        .map(|(text, _)| text.chars().count() as u32)
        .sum();
    let mut screen = TerminalScreen::create(TerminalLineVec::from_vec(lines));
    if let Some(row) = prompt.checked_sub(first) {
        screen.cursor =
            TerminalCursor::create(row as u32, prompt_columns, TerminalCursorShape::Block);
    }
    screen
}
