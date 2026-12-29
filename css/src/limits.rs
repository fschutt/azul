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
    /// The letters of one word that are looked at together when a line is broken. A longer word is
    /// broken there, as if it were two.
    /// Our longest word has 188, a 53rd of it.
    pub word_clusters: usize,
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
            word_clusters: 10_000,
            table_columns: 1_000,
            table_slots: 1_000_000,
            border_dashes: 1_048_576,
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
