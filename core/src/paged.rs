//! Paged media layout primitives.
//!
//! Defines [`FragmentationContext`] to distinguish continuous screen layout from paged print layout
//! (later sliced into fixed pages by `azul_layout::solver3::display_list`).

use crate::geom::LogicalSize;

/// Selects how content is fragmented during layout.
///
/// - [`Continuous`](Self::Continuous): single unbounded vertical container for screen rendering.
/// - [`Paged`](Self::Paged): fixed-size page containers for print and PDF rendering.
#[derive(Debug, Clone, Copy)]
pub enum FragmentationContext {
    /// Continuous media (screen): a single, infinitely tall container.
    ///
    /// Used for normal screen rendering where content can scroll indefinitely;
    /// breaks are never forced.
    Continuous {
        /// Width of the viewport.
        width: f32,
    },

    /// Paged media (print): fixed-size pages.
    ///
    /// Used for PDF generation and print preview. Content flows from one page to
    /// the next when a page is full.
    Paged {
        /// Size of each page.
        page_size: LogicalSize,
    },
}

impl FragmentationContext {
    /// Create a continuous fragmentation context for screen rendering.
    #[must_use]
    pub const fn new_continuous(width: f32) -> Self {
        Self::Continuous { width }
    }

    /// Create a paged fragmentation context for print rendering.
    #[must_use]
    pub const fn new_paged(page_size: LogicalSize) -> Self {
        Self::Paged { page_size }
    }

    /// Get the page content height (page height for paged media).
    ///
    /// For continuous media, returns `f32::MAX`.
    #[must_use]
    pub const fn page_content_height(&self) -> f32 {
        match self {
            Self::Continuous { .. } => f32::MAX,
            Self::Paged { page_size, .. } => page_size.height,
        }
    }

    /// Check if this is paged media.
    #[must_use]
    pub const fn is_paged(&self) -> bool {
        matches!(self, Self::Paged { .. })
    }
}

/// Page margins in points, re-exported from the crate root as `azul_layout::PageMargins`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[repr(C)] // crosses the C API in `PageSetup`
pub struct PageMargins {
    /// Top page margin in CSS points/millimeters.
    pub top: f32,
    /// Right page margin.
    pub right: f32,
    /// Bottom page margin.
    pub bottom: f32,
    /// Left page margin.
    pub left: f32,
}

impl PageMargins {
    #[must_use]
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    #[must_use]
    pub const fn uniform(margin: f32) -> Self {
        Self {
            top: margin,
            right: margin,
            bottom: margin,
            left: margin,
        }
    }

    #[must_use]
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    #[must_use]
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

#[cfg(test)]
#[path = "paged_test.rs"]
mod paged_test;
