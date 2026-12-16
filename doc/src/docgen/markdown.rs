//! What the guide and the blog share when they turn Markdown into HTML: the options of the renderer, and the
//! removal of the diagrams that a page cannot draw.

use comrak::options::{Extension, Parse, Plugins, Render, RenderPlugins};

/// The options of the renderer for the texts the authors write: every extension that the pages use. The guide
/// adds two flags of its own.
pub fn base_options() -> comrak::Options<'static> {
    comrak::Options {
        render: Render::default(),
        parse: Parse::default(),
        extension: Extension {
            strikethrough: true,
            tagfilter: true,
            table: true,
            autolink: true,
            tasklist: true,
            superscript: true,
            footnotes: true,
            description_lists: true,
            multiline_block_quotes: true,
            alerts: true,
            math_dollars: true,
            math_code: true,
            wikilinks_title_after_pipe: true,
            wikilinks_title_before_pipe: true,
            underline: true,
            subscript: true,
            spoiler: true,
            greentext: true,
            ..Default::default()
        },
    }
}

/// The plugins of the renderer: none. Prism.js highlights the code in the browser.
pub fn plugins() -> Plugins<'static> {
    Plugins {
        render: RenderPlugins {
            codefence_syntax_highlighter: None,
            heading_adapter: None,
        },
    }
}

/// The rendered text with every table in a box of its own, `<div class="docs-table"><table>...</table></div>`. The box has
/// the width of the text column, and a table whose columns need more room scrolls inside it (azul-docs.css). The
/// renderer writes the two tags without attributes, and the text of a code span or block is escaped, so each tag is
/// a table of the text.
pub fn box_tables(html: &str) -> String {
    html.replace("<table>", "<div class=\"docs-table\"><table>").replace("</table>", "</table></div>")
}

/// True for a line that belongs to a ` ```mermaid ` block, the two fences included. A page cannot draw a diagram,
/// so the loops that read a text line by line leave these lines out. `inside` is what the loop keeps between two
/// lines: it is set by the opening fence and cleared by the closing one.
pub fn skips_mermaid(inside: &mut bool, line: &str) -> bool {
    if line.trim().starts_with("```mermaid") {
        *inside = true;
        return true;
    }
    if *inside {
        if line.trim() == "```" {
            *inside = false;
        }
        return true;
    }
    false
}

#[cfg(test)]
#[path = "markdown_test.rs"]
mod markdown_test;
