//! The band of the Home tab (feature `azul`): the same three rows in every document app.
//!
//! ```text
//! +----------------------------------------+------+
//! | Page 2 of 5                            | [B]  |  row 1: where am I, small
//! | Lake Sorrel weekend               [pen]| [I]  |  row 2: the thing, big, and the four buttons in a 2x2 grid
//! | (search) Search, or type / for commands|      |  row 3: the search bar
//! +----------------------------------------+------+
//! ```
//!
//! An app says what the rows hold and the band keeps the sizes, the pencil, the grid and the room. A row is words, or a line that edits
//! ([`Row`]). Row 3 is the app's search bar, built with [`crate::edit_line::search_line`] and its table of commands.

use azul::{
    callbacks::{
        RefAny, TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    dom::Dom,
    str::String as AzString,
};

use crate::{
    edit_line::{button_grid, headline, home_band, where_line, EditLine},
    edit_line_rules::{band_in_one_row, grid_cells, EditLineSize},
    form::touch_platform,
};

/// Whether the two lines of a band have the larger sizes of a phone's lines: no. On a touch platform the buttons and the search bar are 48 dp
/// tall at the least, and the 106 px of the band hold them only with the lines of a desktop's size (a phone's headline of 38 px made the
/// band 111 to 114 px tall on the Pixel 8 emulator). The host's phone form has the same lines, so that a picture of it is what the device shows.
const PHONE_LINES: bool = false;

/// The id of a line of the band `band`: the band's id, `_` and `which` (`context` for the small row, `thing` for the big one).
#[must_use]
pub fn band_line_id(band: &str, which: &str) -> String {
    format!("{band}_{which}")
}

/// The width of the band beside the groups of a desktop's Home tab, in pixels. A phone's band is the whole tab and has no width of its own.
pub const LEAD_PX: f32 = 440.0;

/// What a line that edits needs from its owner: the DOM id of its field, its text, its name for a screen reader, and who hears it.
pub struct Binding {
    id: String,
    text: String,
    name: String,
    on_text: Option<(RefAny, TextInputOnTextInputCallbackType)>,
    on_key: Option<(RefAny, TextInputOnVirtualKeyDownCallbackType)>,
    on_focus_lost: Option<(RefAny, TextInputOnFocusLostCallbackType)>,
    pencil: bool,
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
        }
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
    fn line(self, size: EditLineSize, monospace: bool, accent: bool, weight: u32, one_row: bool) -> EditLine {
        let mut line = EditLine::create(&self.id, &self.text, &self.name)
            .with_size(size)
            .with_monospace(monospace)
            .with_accent(accent)
            .with_weight(weight)
            .with_pencil(self.pencil && !one_row);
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
}

/// What stands over the search bar: two rows the band builds, or one block the app built.
enum Top {
    Rows(Row, Row),
    Block(Dom),
}

/// The band: two rows of what and where, the grid of four buttons at their side, and the search bar under them.
pub struct HomeBand {
    id: String,
    top: Top,
    buttons: Vec<Dom>,
    search: Dom,
    phone: bool,
    width: Option<f32>,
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

    /// The buttons of the grid, built with [`crate::edit_line::band_button`]. The grid holds four: more are left out.
    #[must_use]
    pub fn with_buttons(mut self, buttons: Vec<Dom>) -> Self {
        self.buttons = buttons;
        self
    }

    /// Whether the band is a phone's: its buttons are larger, it has no padding, and its four buttons stand in one row.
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
        let one_row = band_in_one_row(phone, touch_platform());
        let rows = match self.top {
            Top::Rows(context, thing) => {
                let context = match context {
                    Row::Text(text) => where_line(&text, PHONE_LINES),
                    Row::Edit(binding) => binding.line(EditLineSize::Small, true, true, 600, one_row).dom(PHONE_LINES),
                };
                let thing = match thing {
                    Row::Text(text) => headline(&text, PHONE_LINES),
                    Row::Edit(binding) => binding.line(EditLineSize::Big, false, false, 700, one_row).dom(PHONE_LINES),
                };
                vec![
                    context.with_id(AzString::from(band_line_id(&self.id, "context"))),
                    thing.with_id(AzString::from(band_line_id(&self.id, "thing"))),
                ]
            }
            Top::Block(block) => vec![block],
        };
        let mut cells = self.buttons;
        cells.truncate(grid_cells(cells.len()));
        let band = home_band(&self.id, rows, button_grid(&self.id, cells, one_row), self.search);
        // A phone's band has no room to spare: its rows and the bar fill the 106 px, so the band keeps no padding
        // above and below (the tab strip spaces it already).
        let band = if phone { band.with_css("padding: 0px 12px;") } else { band };
        match self.width {
            Some(px) => band.with_css(format!("width: {px}px; flex-grow: 0; flex-shrink: 0;")),
            None => band,
        }
    }
}

#[cfg(test)]
#[path = "home_band_test.rs"]
mod home_band_test;
