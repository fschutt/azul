//! The band of the Home tab (feature `azul`): the same three lines in every document app, as high as the quadrant of buttons beside them
//! (106 dp).
//!
//! ```text
//! desktop                                                    phone (compact)
//! +----------------------------------------+----+----+      +-----------------------------+----+----+
//! | (pen) B7                               | B  | I  |      | (pen) Lake Sorrel weekend   | B  | I  |
//! | (pen) Lake Sorrel weekend              |    |    |      | (find) Search, or type /... |    |    |
//! | (find) Search, or type /...            | U  | L  |      |                             | U  | L  |
//! +----------------------------------------+----+----+      +-----------------------------+----+----+
//! ```
//!
//! An app says what the lines hold and the band keeps the sizes, the pencils, the quadrant and the room. A line is words, a line that
//! edits, or empty ([`Row`]). The pencil stands in front of a line that can be changed. The third line is the search and command bar
//! (the app's, built with [`crate::command_bar::command_bar`]): the glyph of a magnifier, then a line of italic text with no box.
//! The four buttons of the quadrant have a cell of 48 dp each, with a thin gold cross at their centre.

use azul::{
    callbacks::{
        RefAny, TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    dom::Dom,
    str::String as AzString,
};

use crate::{
    edit_line::{button_grid, headline, home_band, where_line, wrapped_headline, EditLine, Measure},
    edit_line_rules::{band_has_pencils, band_is_compact, grid_cells, title_lines, EditLineSize, BAND_ICON_COLUMN_PX, BAND_ICON_GAP_PX, HEADING_WEIGHT},
    form::touch_platform,
};

/// Whether the two lines of a band have the larger sizes of a phone's lines: no. On a touch platform the buttons and the search bar are 48 dp
/// tall at the least, and the 106 px of the band hold them only with the lines of a desktop's size (a phone's headline of 38 px made the
/// band 111 to 114 px tall on the Pixel 8 emulator). The host's phone form has the same lines, so that a picture of it is what the device shows.
const PHONE_LINES: bool = false;

/// The text of a band does not grow with the system's text size: see [`HomeBand::dom`].
const BAND_TEXT: &str = "--azul-text-scale-max: 1;";

/// The height of the name of a `LocationBar` in a compact band, in px. Its pen and its dots keep their 48 dp for a finger and reach over
/// the line above and below.
const LOCATION_NAME_PX: u32 = 36;

/// The id of a line of the band `band`: the band's id, `_` and `which` (`context` for the small row, `thing` for the big one).
#[must_use]
pub fn band_line_id(band: &str, which: &str) -> String {
    format!("{band}_{which}")
}

/// The width of the band beside the groups of a desktop's Home tab, in pixels: its three lines alone (a desktop band has no quadrant),
/// so the groups keep their icons and labels on a 1280 px window. A phone's band is the whole tab and has no width of its own.
pub const LEAD_PX: f32 = 400.0;

/// What a line that edits needs from its owner: the DOM id of its field, its text, its name for a screen reader, and who hears it.
pub struct Binding {
    id: String,
    text: String,
    name: String,
    on_text: Option<(RefAny, TextInputOnTextInputCallbackType)>,
    on_key: Option<(RefAny, TextInputOnVirtualKeyDownCallbackType)>,
    on_focus_lost: Option<(RefAny, TextInputOnFocusLostCallbackType)>,
    pencil: bool,
    note: String,
    measure: Option<Measure>,
    leading: Vec<Dom>,
}

impl Binding {
    /// A binding for the field with the DOM `id`, showing `text`, named `name` (a key of the resources or words).
    #[must_use]
    pub fn create(id: &str, text: &str, name: &str) -> Self {
        Self {
            id: id.to_string(),
            text: text.to_string(),
            name: name.to_string(),
            on_text: None,
            on_key: None,
            on_focus_lost: None,
            pencil: true,
            note: String::new(),
            measure: None,
            leading: Vec::new(),
        }
    }

    /// Buttons in front of the field, in the pencil's place: see [`EditLine::with_leading`].
    #[must_use]
    pub fn with_leading(mut self, buttons: Vec<Dom>) -> Self {
        self.leading = buttons;
        self
    }

    /// A few words at the end of the line that the person only reads (the sums of the selected cells beside their address).
    #[must_use]
    pub fn with_note(mut self, text: &str) -> Self {
        self.note = text.to_string();
        self
    }

    /// A measure behind the text, one space after it (`220W` behind `1:1pp`): see [`Measure`].
    #[must_use]
    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = Some(measure);
        self
    }

    /// Whether the pencil stands beside the text (it does by default). A line with nothing to change has none.
    #[must_use]
    pub fn with_pencil(mut self, on: bool) -> Self {
        self.pencil = on;
        self
    }

    /// The owner hears every change of the text.
    #[must_use]
    pub fn with_on_text(mut self, data: RefAny, callback: TextInputOnTextInputCallbackType) -> Self {
        self.on_text = Some((data, callback));
        self
    }

    /// The owner hears every key (Enter commits, Escape cancels).
    #[must_use]
    pub fn with_on_key(mut self, data: RefAny, callback: TextInputOnVirtualKeyDownCallbackType) -> Self {
        self.on_key = Some((data, callback));
        self
    }

    /// The owner hears the field lose the keyboard.
    #[must_use]
    pub fn with_on_focus_lost(mut self, data: RefAny, callback: TextInputOnFocusLostCallbackType) -> Self {
        self.on_focus_lost = Some((data, callback));
        self
    }

    /// The line of this binding in `size`.
    fn line(self, size: EditLineSize, monospace: bool, accent: bool, weight: u32, pencils: bool) -> EditLine {
        let mut line = EditLine::create(&self.id, &self.text, &self.name)
            .with_size(size)
            .with_monospace(monospace)
            .with_accent(accent)
            .with_weight(weight)
            .with_pencil(self.pencil && pencils)
            .with_note(&self.note)
            .with_leading(self.leading);
        if let Some(measure) = self.measure {
            line = line.with_measure(measure);
        }
        if let Some((data, callback)) = self.on_text {
            line = line.with_on_text(data, callback);
        }
        if let Some((data, callback)) = self.on_key {
            line = line.with_on_key(data, callback);
        }
        if let Some((data, callback)) = self.on_focus_lost {
            line = line.with_on_focus_lost(data, callback);
        }
        line
    }
}

/// What one of the two upper rows holds.
pub enum Row {
    /// Words the person only reads: a page, a title.
    Text(String),
    /// A line the person can change: an address, a formula.
    Edit(Binding),
    /// Nothing: the row is left out and takes no room, no id. The small line over a title (the name of the app or the section) is one an app
    /// leaves out; it keeps one only where the line says something the title does not (a page, a cell, a folder).
    Hidden,
}

/// What stands over the search bar: two rows the band builds, or one block the app built.
enum Top {
    Rows(Row, Row),
    Block(Dom),
}

/// The band: two lines of where and what, the search bar under them, and the quadrant of four buttons at their side.
pub struct HomeBand {
    id: String,
    top: Top,
    buttons: Vec<Dom>,
    search: Dom,
    phone: bool,
    width: Option<f32>,
}

/// A line with no pencil, moved in by the icon column, so that its text starts where the text of a line with a pencil starts.
fn indented(line: Dom) -> Dom {
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; min-width: 0px; padding-left: {}px; box-sizing: border-box;",
            BAND_ICON_COLUMN_PX + BAND_ICON_GAP_PX
        ))
        .with_child(line)
}

/// The side padding azul's `LocationBar` keeps inside itself (`padding: 8px 16px`, `0.25rem 1rem` compact).
const LOCATION_BAR_INSET_PX: u32 = 16;

/// The room it keeps inside itself above and below its lines.
const LOCATION_BAR_ROOM_PX: u32 = 8;

/// `block` (a `LocationBar`) with its first letters on the band's text edge: the icon column and its gap, less the padding the bar
/// keeps inside itself, so its crumbs and its name start where the search placeholder starts (R-010). The bar is made for a band it has to
/// itself: here the search stands under it, so its text does not grow, and in a `compact` band it gives up its room above and below.
fn indented_block(mut block: Dom, compact: bool) -> Dom {
    let lines: &mut [Dom] = block.children.as_mut();
    for (row, line) in lines.iter_mut().enumerate() {
        // the bar's own style (a cap of 1.3, its padding) wins over one given from outside, so this one stands on its lines
        line.set_css(BAND_TEXT);
        if compact && row == 1 {
            line.set_css(format!("height: {LOCATION_NAME_PX}px;"));
        }
    }
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; min-width: 0px; padding-left: {}px; box-sizing: border-box; margin: -{}px 0px;",
            (BAND_ICON_COLUMN_PX + BAND_ICON_GAP_PX).saturating_sub(LOCATION_BAR_INSET_PX),
            if compact { LOCATION_BAR_ROOM_PX } else { 0 }
        ))
        .with_child(block)
}

impl HomeBand {
    /// A band with the DOM `id`. `context` says where the person is (small, row 1), `thing` holds what the band is about (big, row 2),
    /// `search` is the bar of row 3.
    #[must_use]
    pub fn create(id: &str, context: Row, thing: Row, search: Dom) -> Self {
        Self { id: id.to_string(), top: Top::Rows(context, thing), buttons: Vec::new(), search, phone: false, width: None }
    }

    /// A band whose two upper rows are one block the app built (a file manager's `LocationBar`: the parents of the place over the name of
    /// the open folder). The band keeps the grid, the room and the search bar.
    #[must_use]
    pub fn around(id: &str, block: Dom, search: Dom) -> Self {
        Self { id: id.to_string(), top: Top::Block(block), buttons: Vec::new(), search, phone: false, width: None }
    }

    /// The buttons of the grid, built with [`crate::edit_line::band_button`]. The band has exactly four slots (the quadrant). An app with more
    /// than four commands hands in three and, as the fourth, the button of a menu that holds the rest ([`crate::edit_line_rules::band_slots`]
    /// says the split; the menu's slot is the bottom right, [`crate::edit_line_rules::MENU_SLOT`]). Buttons past the fourth are left out.
    #[must_use]
    pub fn with_buttons(mut self, buttons: Vec<Dom>) -> Self {
        self.buttons = buttons;
        self
    }

    /// Whether the band is a phone's: the compact form (the title and the search bar over the whole height beside the quadrant of four
    /// buttons, each in a cell of 48 dp, drawn 40 dp), with the larger text of a phone.
    #[must_use]
    pub fn with_phone(mut self, phone: bool) -> Self {
        self.phone = phone;
        self
    }

    /// The width of the band in pixels ([`LEAD_PX`] on a desktop). A band that leads the groups of a ribbon tab declares it, so that the
    /// ribbon leaves it its room.
    #[must_use]
    pub fn with_width(mut self, px: f32) -> Self {
        self.width = Some(px);
        self
    }

    /// The band as DOM.
    #[must_use]
    pub fn dom(self) -> Dom {
        let phone = self.phone;
        let touch = touch_platform();
        let compact = band_is_compact(phone, touch);
        let pencils = band_has_pencils(phone, touch);
        let rows = match self.top {
            Top::Rows(context, thing) => {
                let context = match context {
                    Row::Text(text) => Some(indented(where_line(&text, PHONE_LINES))),
                    Row::Edit(binding) => Some(binding.line(EditLineSize::Small, false, true, HEADING_WEIGHT, pencils).dom(PHONE_LINES)),
                    Row::Hidden => None,
                };
                // a title of a compact band wraps to two lines (one when a small line stands over it)
                let lines = title_lines(context.is_some());
                let thing = match thing {
                    Row::Text(text) if compact => Some(indented(wrapped_headline(&text, lines))),
                    Row::Text(text) => Some(indented(headline(&text, PHONE_LINES))),
                    Row::Edit(binding) => Some(binding.line(EditLineSize::Big, false, false, HEADING_WEIGHT, pencils).dom(PHONE_LINES)),
                    Row::Hidden => None,
                };
                let mut rows = Vec::new();
                if let Some(context) = context {
                    rows.push(context.with_id(AzString::from(band_line_id(&self.id, "context"))));
                }
                if let Some(thing) = thing {
                    rows.push(thing.with_id(AzString::from(band_line_id(&self.id, "thing"))));
                }
                rows
            }
            Top::Block(block) => vec![indented_block(block, compact)],
        };
        // the quadrant is a phone's: a desktop has the same commands as buttons of the tab's groups
        let side = compact.then(|| {
            let mut cells = self.buttons;
            cells.truncate(grid_cells(cells.len()));
            button_grid(&self.id, cells)
        });
        let band = home_band(&self.id, rows, side, self.search);
        // A band is 106 dp whatever the system's text size: its lines and its four buttons keep the size that fits, or
        // the lower two buttons and the search bar would stand below its edge.
        let band = band.with_css(BAND_TEXT);
        match self.width {
            Some(px) => band.with_css(format!("width: {px}px; flex-grow: 0; flex-shrink: 0;")),
            None => band,
        }
    }
}

#[cfg(test)]
#[path = "home_band_test.rs"]
mod home_band_test;
