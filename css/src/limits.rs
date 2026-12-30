//! How much of a page, a mail or a stylesheet is read and drawn.
//!
//! A page can be written so that a few kilobytes of it ask for gigabytes of memory or hours of
//! work: a table cell that is a million columns wide, a line of dots a thousandth of a pixel
//! apart, a hundred thousand brackets in one `calc()`. Every reader and every pass that such an
//! input can stretch asks [`ContentLimits`] how far it goes. What is over a limit is left out or
//! drawn simply; the rest of the page is there and the app goes on.
//!
//! The limits are a value that the caller hands down, never a static and never a variable of the
//! environment: two documents of one program can have different ones.
//!
//! The largest page of our own (the 10,852 HTML and XHTML files of this repository, counted on
//! 29 December 2026) is named at each number.

/// The limits one document is read, laid out and drawn under.
///
/// There is none for the length of a word: the line breaker goes along its letters once, however
/// many lines it fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentLimits {
    /// The bytes of one document that are read; the rest is left out.
    /// Our largest page has 1,055,907 bytes, a 31st of it.
    pub input_bytes: usize,
    /// The elements and texts of one document, those the parser repeats by itself included (an
    /// open `<b>` is opened again in every following paragraph).
    /// Our largest page has 50,045, a quarter of it.
    pub nodes: usize,
    /// The attributes of one element. Every new one is compared with those before it.
    /// Our largest element has 9, a 28th of it.
    pub attributes: usize,
    /// How deep elements lie inside each other. The passes over the tree call themselves once per
    /// level. Our deepest page has 23 levels, a 22nd of it.
    pub depth: usize,
    /// How deep brackets lie inside each other in one `calc()`. A value over it is invalid, as a
    /// misspelled one is.
    pub calc_depth: usize,
    /// The numbers, operators and brackets of one `calc()`. A value over it is invalid.
    pub calc_parts: usize,
    /// What the rules of one stylesheet that lie inside each other may multiply to: the parts of
    /// their selectors, and the declarations and conditions that each selector gets a copy of.
    /// A rule for which there is no room is left out, and so are those inside it.
    pub css_parts: usize,
    /// For a short stylesheet less than [`Self::css_parts`]: this many for each byte of it, ...
    pub css_parts_per_byte: usize,
    /// ... and this many besides.
    pub css_parts_at_least: usize,
    /// The bytes of all custom properties (`--name`) one element defines, each `var()` in them
    /// replaced. One that no longer fits is invalid, as one is that names itself.
    pub css_variable_bytes: usize,
    /// The rows or columns one `grid-template` lists, each `repeat()` written out. A longer list is
    /// invalid.
    pub grid_tracks: usize,
    /// The columns of one table. Cells to the right of it are not drawn; a cell that spans more
    /// (`colspan=1000`, which pages write for "all of them") ends there.
    /// Our widest table has 17, a 58th of it.
    pub table_columns: usize,
    /// The columns of one table times its rows: each place has an owner and four edges. A larger
    /// table first loses the columns that no cell begins in; then the rows below it are not drawn.
    /// Our largest table has 9,184, a 108th of it.
    pub table_slots: usize,
    /// The dashes or dots of one line. A line with more is drawn solid.
    /// (A dotted line of one pixel around a page of 100,000 pixels has 100,000.)
    pub border_dashes: usize,
    /// The bytes of one picture once it is unpacked, four for each pixel. A PNG of a hundred
    /// bytes can say that it is a million pixels wide and high; it is not shown.
    /// (A photo of 100 megapixels has 400 MB.)
    pub picture_bytes: usize,
    /// The elements of one drawing that are drawn once more because a `<use>` or a pattern names
    /// them; one with long attributes counts as several. Further ones are left out.
    pub svg_repeated: usize,
    /// The pixels painted for one drawing, those painted over each other all counted: a thousand
    /// times a screen of 3840 x 2160. After that nothing more of it is painted.
    pub svg_pixels: u64,
    /// For a drawing so large that [`Self::svg_pixels`] would be used up early: how often each of
    /// its pixels may be painted at least.
    pub svg_overpaint: u64,
    /// The groups with an opacity or a blend mode that lie inside each other in one drawing. Each
    /// one needs a picture as large as the drawing while it is painted. One deeper inside is
    /// painted without its opacity.
    pub svg_layers: usize,
    /// How deep the elements of one drawing lie inside each other while it is painted, those that
    /// a `<use>` or a pattern puts there included: sixteen parts that name each other, each one
    /// [`Self::depth`] deep, are 8,192 levels. What lies deeper is left out.
    pub svg_depth: usize,
}

impl ContentLimits {
    /// The limits of a document nobody set others for.
    #[must_use]
    pub const fn standard() -> Self {
        Self {
            input_bytes: 32 * 1024 * 1024,
            nodes: 200_000,
            attributes: 256,
            depth: 512,
            calc_depth: 32,
            calc_parts: 1_000,
            css_parts: 4_000_000,
            css_parts_per_byte: 16,
            css_parts_at_least: 20_000,
            css_variable_bytes: 4 * 1024 * 1024,
            grid_tracks: 100_000,
            table_columns: 1_000,
            table_slots: 1_000_000,
            border_dashes: 1_048_576,
            picture_bytes: 512 * 1024 * 1024,
            svg_repeated: 1_000_000,
            svg_pixels: 8_000_000_000,
            svg_overpaint: 64,
            svg_layers: 16,
            svg_depth: 128,
        }
    }

    /// The part of `text` that is read: all of it, or [`Self::input_bytes`] of it, cut between two
    /// letters.
    #[must_use]
    pub fn readable<'a>(&self, text: &'a str) -> (&'a str, Extent) {
        if text.len() <= self.input_bytes {
            return (text, Extent::Whole);
        }
        let mut end = self.input_bytes;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        (&text[..end], Extent::Cut(Limit::InputBytes))
    }
}

/// Which of the [`ContentLimits`] was met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// [`ContentLimits::input_bytes`]
    InputBytes,
    /// [`ContentLimits::nodes`]
    Nodes,
    /// [`ContentLimits::attributes`]
    Attributes,
}

/// Whether a document was read to its end.
///
/// An app that shows a document of somebody else says so in one line when it is [`Self::Cut`]:
/// the reader would not notice that something is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Extent {
    /// Nothing was left out.
    Whole,
    /// Something was left out, first because of this limit.
    Cut(Limit),
}

impl Extent {
    /// This extent, and then `later` in the same document: the first cut is the one that is told.
    pub const fn and(self, later: Self) -> Self {
        match self {
            Self::Whole => later,
            Self::Cut(_) => self,
        }
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod tests;
