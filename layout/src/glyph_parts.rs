//! How much drawing a glyph is, counted before it is drawn.
//!
//! A letter in a font can be put together from other letters: "ä" is an "a" and two dots. Those can be put together from others again, and
//! each of them can be named as often as one likes. Six glyphs that each name the next one a hundred times are 1,000,000,000,000 drawings
//! in a font of 5 KB, and a letter or a PDF brings its own fonts. `allsorts` limits how deep the parts go and not how many there are, so the
//! glyph is walked here first, in the same order, and the walk stops at [`PARTS_MAX`]. A glyph over it stays empty; its width stays.
//!
//! The glyphs that were drawn are kept, so all of them together have a limit too ([`Room`]).

use std::sync::atomic::{AtomicUsize, Ordering};

use allsorts::{
    cff::{
        charstring::{
            ArgumentsStack, CharStringVisitor, CharStringVisitorContext, SeacChar, SubroutineIndex,
            VisitOp,
        },
        CFFError, CFFFont, CFFVariant, CFF, MAX_OPERANDS,
    },
    error::ParseError,
    tables::glyf::{Glyph, LocaGlyf},
};

/// How many parts, points and orders a glyph has at most. One simple glyph cannot have more than 65,535 points; the largest ones of real
/// fonts have a few thousand.
pub(crate) const PARTS_MAX: usize = 100_000;

/// How deep `allsorts` follows the parts of a glyph (`COMPOSITE_GLYPH_RECURSION_LIMIT`, private there); below that it draws nothing.
const DEEPEST: u8 = 6;

/// Whether a glyph can be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Size {
    Fits,
    /// More than [`PARTS_MAX`], or it is a part of itself, or the font has no [`Room`] left.
    TooLarge,
}

/// How many points the kept glyphs of one font can still have.
///
/// A point in a file takes about two bytes, so a font has fewer points than bytes. But thousands of glyphs can name the same drawing, or
/// say "the same again" 65,535 times in 600 bytes: a font of 200 KB can ask for gigabytes. When the room is full, further glyphs stay empty.
#[derive(Debug)]
pub(crate) struct Room(AtomicUsize);

impl Room {
    /// For the accented letters and syllables of a small font, which name the same drawings again and again.
    const SPARE: usize = 2_000_000;

    /// The room of a font of `bytes` bytes.
    pub(crate) const fn of_font(bytes: usize) -> Self {
        Self(AtomicUsize::new(bytes.saturating_add(Self::SPARE)))
    }

    pub(crate) fn is_full(&self) -> bool {
        self.0.load(Ordering::Relaxed) == 0
    }

    pub(crate) fn take(&self, points: usize) {
        // drop: it fails only when the closure gives no value, and this one always gives one
        let _ = self
            .0
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| Some(left.saturating_sub(points)));
    }
}

/// The size of glyph `gid` of a TrueType font, taken off the `room` of the font.
pub(crate) fn size_of_glyf(font: &mut LocaGlyf, gid: u16, room: &Room) -> Size {
    if room.is_full() {
        return Size::TooLarge;
    }
    let mut left = PARTS_MAX;
    let walked = walk(font, gid, 0, &mut left);
    // (what was read on the way is kept too, also when it was too much)
    room.take(if walked.is_some() { PARTS_MAX - left } else { PARTS_MAX });
    match walked {
        Some(()) => Size::Fits,
        None => Size::TooLarge,
    }
}

/// Takes glyph `gid` and its parts off `left`; `None` when that is not enough.
fn walk(font: &mut LocaGlyf, gid: u16, depth: u8, left: &mut usize) -> Option<()> {
    *left = left.checked_sub(1)?;
    if depth > DEEPEST {
        return Some(());
    }
    // (a glyph that does not read is not drawn either)
    let Ok(glyph) = font.glyph(gid) else {
        return Some(());
    };
    match glyph.as_ref() {
        Glyph::Empty(_) => {}
        Glyph::Simple(simple) => *left = left.checked_sub(simple.coordinates.len())?,
        Glyph::Composite(composite) => {
            for part in &composite.glyphs {
                walk(font, part.glyph_index, depth + 1, left)?;
            }
        }
    }
    Some(())
}

/// The size of glyph `gid` of a `CFF ` font. There a glyph calls pieces of the font (subroutines), ten levels deep, and an accented letter
/// names its letter and its accent (`seac`). `allsorts` follows those two without any limit, so a letter that names itself would never end.
pub(crate) fn size_of_cff(cff: &CFF<'_>, gid: u16) -> Size {
    let Some(font) = cff.fonts.first() else {
        return Size::Fits;
    };
    let local = match &font.data {
        CFFVariant::CID(_) => None, // found by the walk itself
        CFFVariant::Type1(type1) => type1.local_subr_index.as_ref(),
    };
    let mut stack = ArgumentsStack {
        data: &mut [0.0_f32; MAX_OPERANDS],
        len: 0,
        max_len: MAX_OPERANDS,
    };
    let mut count = Count {
        left: PARTS_MAX,
        accented: false,
        size: Size::Fits,
    };
    let mut walk = CharStringVisitorContext::new(
        gid,
        &font.char_strings_index,
        local,
        &cff.global_subr_index,
        None,
    );
    // drop: `too_large` has set the size already; any other error is the glyph's own, and drawing walks the same way and stops at the same place
    let _ = walk.visit(CFFFont::CFF(font), &mut stack, &mut count);
    count.size
}

/// Counts the orders of a glyph while `allsorts` walks through them.
struct Count {
    left: usize,
    /// The walk is in the letter or the accent of an accented letter.
    accented: bool,
    size: Size,
}

impl Count {
    fn take(&mut self, parts: usize) -> Result<(), CFFError> {
        match self.left.checked_sub(parts) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => self.too_large(),
        }
    }

    fn too_large(&mut self) -> Result<(), CFFError> {
        self.size = Size::TooLarge;
        Err(CFFError::ParseError(ParseError::LimitExceeded))
    }
}

impl CharStringVisitor<f32, CFFError> for Count {
    fn visit(&mut self, _op: VisitOp, stack: &ArgumentsStack<'_, f32>) -> Result<(), CFFError> {
        self.take(1 + stack.len())
    }

    fn enter_subr(&mut self, _index: SubroutineIndex) -> Result<(), CFFError> {
        self.take(1)
    }

    fn enter_seac(&mut self, _seac: SeacChar, _dx: f32, _dy: f32) -> Result<(), CFFError> {
        if self.accented {
            return self.too_large();
        }
        self.accented = true;
        self.take(1)
    }

    fn exit_seac(&mut self, _seac: SeacChar) -> Result<(), CFFError> {
        self.accented = false;
        Ok(())
    }
}

#[cfg(test)]
#[path = "glyph_parts_test.rs"]
mod glyph_parts_test;
