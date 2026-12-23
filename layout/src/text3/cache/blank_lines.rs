//! Where the caret of a line without a character stands, across the line.
//!
//! No glyph says it, so it is what the constraints of the lines say: `text-align` and `text-indent` put the
//! caret where they would put a character. It always stood at the left edge: in an empty centred paragraph it
//! jumped to the middle with the first letter.

use super::{
    line_alignment_offset, physical_text_align, resolve_effective_alignment, text_indent_of_line, AvailableSpace,
    BidiDirection, UnifiedConstraints,
};

/// The room a caret takes at the end of a line, px.
const CARET_WIDTH: f32 = 1.0;

/// Where a line without a character begins, px from the left edge of the text.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BlankLineStarts {
    /// The first line of the block.
    pub first: f32,
    /// A line behind a line break.
    pub behind_break: f32,
}

impl BlankLineStarts {
    /// The left edge where nothing says otherwise: a width that is not known yet, columns, vertical text.
    #[must_use]
    pub fn of(constraints: &UnifiedConstraints) -> Self {
        let AvailableSpace::Definite(width) = constraints.available_width else {
            return Self::default();
        };
        if constraints.is_vertical() || constraints.columns > 1 {
            return Self::default();
        }
        let direction = constraints.direction.unwrap_or(BidiDirection::Ltr);
        // A line that a break ends, or the block, is aligned as the last one of a paragraph is.
        let align = physical_text_align(
            resolve_effective_alignment(constraints.text_align, constraints.text_align_last, true),
            direction,
        );
        let start_of = |is_first: bool| {
            let indent = text_indent_of_line(constraints, is_first, !is_first);
            let offset = line_alignment_offset(align, width - indent - CARET_WIDTH, direction);
            match direction {
                BidiDirection::Ltr => indent + offset,
                BidiDirection::Rtl => offset,
            }
        };
        Self { first: start_of(true), behind_break: start_of(false) }
    }

    /// The start of the line with the number `line`, 0 for the first.
    #[must_use]
    pub const fn at(self, line: usize) -> f32 {
        if line == 0 {
            self.first
        } else {
            self.behind_break
        }
    }

    /// The same lines, moved by `dx`.
    #[must_use]
    pub fn moved(self, dx: f32) -> Self {
        Self { first: self.first + dx, behind_break: self.behind_break + dx }
    }
}

#[cfg(test)]
#[path = "blank_lines_test.rs"]
mod blank_lines_test;
