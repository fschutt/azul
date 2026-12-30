//! How far the rules of one stylesheet may multiply.
//!
//! A rule inside another one gets a selector for each pair of an outer and an inner one:
//! `p,p{p,p{p,p{ ...` has a thousand million of them after 30 levels and 120 letters. Each selector
//! then gets a copy of the declarations and of the conditions (`@media`) around it. All of these
//! copies are paid for here before they are made.

use crate::limits::ContentLimits;

/// Whether there is room for what was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) enum Room {
    /// Yes, and it is taken.
    Left,
    /// No. Nothing is taken: a smaller rule may still find room.
    Spent,
}

/// The selectors of a rule inside another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) enum Pairs {
    /// There is room, and it is taken: how many parts all of them have together.
    Fit(usize),
    /// There is none.
    TooMany,
}

/// The room of one stylesheet, in parts of a selector, declarations and conditions.
#[derive(Debug)]
pub(crate) struct RuleRoom {
    left: usize,
}

impl RuleRoom {
    /// The room for a stylesheet of `bytes`: it grows with the sheet, so a short one stays small.
    pub(crate) const fn of(bytes: usize, limits: &ContentLimits) -> Self {
        let left = bytes
            .saturating_mul(limits.css_parts_per_byte)
            .saturating_add(limits.css_parts_at_least);
        Self {
            left: if left < limits.css_parts {
                left
            } else {
                limits.css_parts
            },
        }
    }

    /// Takes `copies` copies of `parts` parts.
    pub(crate) const fn take(&mut self, copies: usize, parts: usize) -> Room {
        match copies.checked_mul(parts) {
            Some(asked) if asked <= self.left => {
                self.left -= asked;
                Room::Left
            }
            Some(_) | None => Room::Spent,
        }
    }

    /// Takes the selectors of a rule with `inner` selectors of `inner_parts` parts together, inside
    /// one with `outer` selectors of `outer_parts`. Each pair is a selector with a blank between
    /// the two.
    pub(crate) const fn take_pairs(
        &mut self,
        (outer, outer_parts): (usize, usize),
        (inner, inner_parts): (usize, usize),
    ) -> Pairs {
        // outer_parts * inner + inner_parts * outer + outer * inner
        let blanks = match outer.checked_mul(inner) {
            Some(pairs) => pairs,
            None => return Pairs::TooMany,
        };
        let parts = match (
            outer_parts.checked_mul(inner),
            inner_parts.checked_mul(outer),
        ) {
            (Some(a), Some(b)) => a.saturating_add(b).saturating_add(blanks),
            (Some(_) | None, Some(_) | None) => return Pairs::TooMany,
        };
        match self.take(1, parts) {
            Room::Left => Pairs::Fit(parts),
            Room::Spent => Pairs::TooMany,
        }
    }
}
