//! Reading a Markdown text line by line and knowing which lines are code.
//!
//! A heading or a marker inside a fenced code block is code, and the readers of the site leave it alone.
//! The state machine that tells them apart lives here, once.

/// True for the line that opens or closes a fenced code block.
pub fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```")
}

/// The lines with a flag each: `true` for a line of prose, a line that is neither inside a fenced code block nor a
/// fence line itself.
pub fn with_prose<L: AsRef<str>>(lines: impl IntoIterator<Item = L>) -> impl Iterator<Item = (L, bool)> {
    let mut fenced = false;
    lines.into_iter().map(move |line| {
        let fence = is_fence(line.as_ref());
        let prose = !fenced && !fence;
        if fence {
            fenced = !fenced;
        }
        (line, prose)
    })
}

#[cfg(test)]
#[path = "markdown_lines_test.rs"]
mod markdown_lines_test;
