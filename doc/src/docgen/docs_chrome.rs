//! The hero and the body of a page of the docs shell. Every page of the docs, the guide, the API,
//! the blog, the widgets and the pages of the apps has the same two sections: a hero with the
//! title, and a body that holds the content. The caller gives the title and the content, and this
//! module writes the sections around them.

/// What differs between the pages.
#[derive(Debug, Default, Clone, Copy)]
pub struct Frame<'a> {
    /// The id of the section of the hero, for a page that something links to (`top`).
    pub hero_id: Option<&'a str>,
    /// A class of both containers, besides `container` (the page of the widgets is wider).
    pub container_class: Option<&'a str>,
    /// More lines of the hero below the title. Every line ends with a line break.
    pub hero_extra: &'a str,
    /// The title and the lines below it stand centred over the text column, as on the title page of a book (a post of
    /// the blog, a chapter of the guide). The hero gets the class `docs-hero-centred`.
    pub centred: bool,
}

/// The hero and the body of a page. `title_html` is the title as HTML, so it is escaped already.
/// `inner` is the content of the container of the body, and it ends with a line break.
pub fn sections(title_html: &str, frame: &Frame, inner: &str) -> String {
    let id = frame.hero_id.map(|id| format!(" id=\"{id}\"")).unwrap_or_default();
    let hero_class = if frame.centred { "docs-hero docs-hero-centred" } else { "docs-hero" };
    let class = match frame.container_class {
        Some(extra) => format!("container {extra}"),
        None => "container".to_string(),
    };
    let extra = frame.hero_extra;
    format!(
        "<section class=\"{hero_class}\"{id}>\n<div class=\"{class}\">\n<h1>{title_html}</h1>\n{extra}</div>\n</section>\n\
         <section class=\"docs-body\">\n<div class=\"{class}\">\n{inner}</div>\n</section>"
    )
}

#[cfg(test)]
#[path = "docs_chrome_test.rs"]
mod docs_chrome_test;
