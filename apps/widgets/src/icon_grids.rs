//! The "Icon grid" section: the grid of icons with names, once with glyph icons and once with pictures (a thumbnail that has
//! arrived replaces the glyph), for the page's text-size scenario (`e2e/icon_grid_text_size.json`).
//!
//! The engine makes every font size as large as the user's text size says - a glyph's too - and never a box written in px. The
//! grid follows it where it holds text: a glyph's box is the glyph's own em square (so the glyph never covers the name under it),
//! a picture is not text and keeps its px. The cell is the app's - the grid lays its items out in the cells the app asks for - so
//! this page grows its cells the way an app does (`grown`): by what the glyph and the two lines of a name add at the text size the
//! page is shown in, which `layout()` reads from the accessibility preferences (the page is built again when the setting changes).

use azul::{
    callbacks::{IconGridDataSourceCallbackType, IconGridOnEventCallbackType},
    image::{ImageRef, RawImage},
    prelude::*,
    widgets::{IconGrid, IconGridEvent, IconGridItem, IconGridView, UiTheme},
};

use crate::{captioned, keep, section};

/// The items of the glyph grid: a name and the glyph the file type has.
const FILES: [(&str, &str); 4] = [
    ("Documents", "folder"),
    ("report.pdf", "picture_as_pdf"),
    ("budget.xlsx", "table_chart"),
    ("notes.txt", "description"),
];

/// The icon, px, at the default text size.
const ICON_PX: f32 = 48.0;
/// A cell at the default text size, px: the icon, its padding and two lines of a name.
const CELL: (f32, f32) = (96.0, 104.0);
/// What one step of text size above the default adds to a cell, px: the glyph's own size across, and the glyph's and two lines
/// of a name (the name's font is 12 px, its line 1.2 times that) down.
const STEP: (f32, f32) = (ICON_PX, ICON_PX + 30.0);
/// The grid's width, px: three cells at the default text size, two at twice it - a phone's card (327 dp wide) holds it.
const GRID_WIDTH: f32 = 300.0;
/// How many pictures the grid of pictures has.
const PICTURES: usize = 4;

/// The section's state. Lives in `Showcase::icon_grids`.
#[derive(Clone)]
pub(crate) struct IconGridDemo {
    /// The glyph grid's view: its selection and scroll, the app's (every event brings the next one).
    glyph_view: IconGridView,
    /// The grid of pictures' view.
    picture_view: IconGridView,
    /// The pictures, made once (a thumbnail is a picture the app keeps, not one it makes at every build).
    pictures: Vec<ImageRef>,
}

impl IconGridDemo {
    pub(crate) fn create() -> Self {
        Self {
            glyph_view: IconGridView::create(),
            picture_view: IconGridView::create(),
            pictures: (0..PICTURES).filter_map(picture).collect(),
        }
    }
}

/// Picture `index`: a 64 x 64 px diagonal gradient, each in its own pair of colours.
fn picture(index: usize) -> Option<ImageRef> {
    const SIZE: usize = 64;
    const INKS: [([u8; 3], [u8; 3]); PICTURES] = [
        ([244, 162, 97], [231, 111, 81]),
        ([42, 157, 143], [38, 70, 83]),
        ([233, 196, 106], [244, 162, 97]),
        ([131, 197, 190], [0, 109, 119]),
    ];
    let (from, to) = INKS[index % PICTURES];
    let mut pixels: Vec<u8> = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let t = (x + y) as f32 / (2 * SIZE - 2) as f32;
            for channel in 0..3 {
                let (a, b) = (f32::from(from[channel]), f32::from(to[channel]));
                pixels.push((a + (b - a) * t) as u8);
            }
            pixels.push(255);
        }
    }
    ImageRef::create_rawimage(RawImage::create_rgba8(SIZE as u32, SIZE as u32, pixels, false)).into_option()
}

/// `base` px grown for the text size `scale` by `per_step` px for every step above the default: what a cell holds when it stacks a
/// glyph and a name of px sizes (the engine scales the glyph and the text, never a cell written in px). A smaller text keeps the
/// cell; the scale is held to the 3.0 an app lays out for.
fn grown(base: f32, per_step: f32, scale: f32) -> f32 {
    let scale = if scale.is_finite() { scale.clamp(1.0, 3.0) } else { 1.0 };
    base + (scale - 1.0) * per_step
}

/// The data callback of the glyph grid: item `index`.
extern "C" fn glyph_item(_data: RefAny, index: usize) -> IconGridItem {
    let (name, glyph) = FILES[index % FILES.len()];
    let item = IconGridItem::create(name, glyph);
    // one file is on the cloud only: the badge at the corner of its box
    if index == 1 {
        item.with_badge("cloud_done")
    } else {
        item
    }
}

/// The data callback of the grid of pictures: item `index`, its picture the demo's (`data`).
extern "C" fn picture_item(mut data: RefAny, index: usize) -> IconGridItem {
    let item = IconGridItem::create(format!("Photo {}.jpg", index + 1), "image");
    let item = match data.downcast_ref::<Vec<ImageRef>>() {
        Some(pictures) => match pictures.get(index) {
            Some(picture) => item.with_image(picture.clone()),
            None => item,
        },
        None => item,
    };
    if index == 1 {
        item.with_badge("cloud_done")
    } else {
        item
    }
}

/// The glyph grid's event: its next view is the app's.
extern "C" fn on_glyph_event(mut data: RefAny, _info: CallbackInfo, event: IconGridEvent) -> Update {
    keep(&mut data, |s| s.icon_grids.glyph_view = event.view)
}

/// The grid of pictures' event.
extern "C" fn on_picture_event(mut data: RefAny, _info: CallbackInfo, event: IconGridEvent) -> Update {
    keep(&mut data, |s| s.icon_grids.picture_view = event.view)
}

/// The section's card: the grid of glyphs and the grid of pictures, each under its caption, at the text size `scale`.
pub(crate) fn icon_grid_section(data: &RefAny, demo: &IconGridDemo, theme: UiTheme, scale: f32) -> Dom {
    // a glyph grid's cell holds the glyph's box and two lines of a name; the grid of pictures only grows for the names
    let (glyph_w, glyph_h) = (grown(CELL.0, STEP.0, scale), grown(CELL.1, STEP.1, scale));
    let picture_h = grown(CELL.1, STEP.1 - ICON_PX, scale);
    let rows = |cell_w: f32, items: usize| {
        let columns = ((GRID_WIDTH / cell_w).floor() as usize).max(1);
        items.div_ceil(columns)
    };
    // the viewport holds the rows whole (a px more: a float that comes out just under a whole row would make a scroll bar)
    let glyph_rows = rows(glyph_w, FILES.len());
    let picture_rows = rows(CELL.0, PICTURES);
    let glyphs = IconGrid::create(FILES.len(), GRID_WIDTH, glyph_h * glyph_rows as f32 + 1.0)
        .with_id("icon-grid-glyphs")
        .with_accessibility_name("Files with glyph icons")
        .with_cell_size(glyph_w, glyph_h, ICON_PX)
        .with_view(demo.glyph_view.clone())
        .with_data_source(RefAny::new(()), glyph_item as IconGridDataSourceCallbackType)
        .with_on_event(data.clone(), on_glyph_event as IconGridOnEventCallbackType)
        .with_theme(theme)
        .dom();
    let pictures = IconGrid::create(PICTURES, GRID_WIDTH, picture_h * picture_rows as f32 + 1.0)
        .with_id("icon-grid-pictures")
        .with_accessibility_name("Photos")
        .with_cell_size(CELL.0, picture_h, ICON_PX)
        .with_view(demo.picture_view.clone())
        .with_data_source(RefAny::new(demo.pictures.clone()), picture_item as IconGridDataSourceCallbackType)
        .with_on_event(data.clone(), on_picture_event as IconGridOnEventCallbackType)
        .with_theme(theme)
        .dom();
    section(
        "Icon grid",
        vec![
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 24px;")
                .with_child(captioned("Glyph icons: the box grows with the text size", glyphs))
                .with_child(captioned("Pictures: the box stays", pictures)),
        ],
    )
}
