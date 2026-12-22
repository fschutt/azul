//! The docs page of a product: `/storage/docs` and `/sdk/docs`.
//!
//! The long material of a product lives on its docs page, so that the page of the product can say
//! in a few lines what the product is. A docs page is one Markdown file:
//!
//! - The first line is the title (`# Title`). The page has no subtitle and no line above the title.
//! - Every `## ` heading starts a section. The build gives the section an id, and the list of
//!   contents on the left is made from the same headings.
//! - There is no other level of heading. A page that has one fails the build, so that the list of
//!   contents always matches the page.
//! - A fenced code block gets the Copy button of the docs shell.
//! - There is no table. A table does not fit a phone, so a page that has one fails the build. Facts
//!   in rows are a list (`name: what it is`) or a code block. The only table of a docs page is the
//!   list of files of a release, which an insert makes inside a box that scrolls.
//! - A line `<!-- insert:name -->` is replaced by html that the build makes: the download links,
//!   a picture of AzCtl, the code blocks of an API. A name that nobody can fill fails the build.
//!
//! The page uses the docs shell of the guide (`azul-docs.css`, the family stylesheet
//! `docs-product.css`), the navigation of its product and the beta bar.

use super::{markdown_lines, site_map::Product};
use crate::docgen::example_block::esc;
use crate::docgen::docs_chrome::{self, Frame};

/// The most sections one page lists. A longer list is a second page.
pub const SECTIONS_MAX: usize = 14;

/// One `## ` section of a docs file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The id of the heading and the target of the link in the list of contents.
    pub id: String,
    pub title: String,
    /// The Markdown below the heading.
    pub body: String,
}

/// A docs file split into its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub title: String,
    pub sections: Vec<Section>,
}

/// The id of a heading: lower-case letters and digits, one `-` between the words.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c.to_ascii_lowercase());
        } else {
            gap = true;
        }
    }
    out
}

/// True for the delimiter row of a Markdown table (`|---|:---:|`), the line that makes a table of the lines
/// around it.
fn is_table_rule(line: &str) -> bool {
    let t = line.trim();
    t.contains('|') && t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Ends the section that is open and puts it into the list.
fn close_section<'a>(open: &mut Option<(String, Vec<&'a str>)>, sections: &mut Vec<Section>) {
    if let Some((title, body)) = open.take() {
        sections.push(Section {
            id: slug(&title),
            title,
            body: body.join("\n"),
        });
    }
}

/// Splits a docs file into its title and its sections, and refuses a file whose headings
/// the list of contents could not follow.
pub fn parse(text: &str) -> Result<Parsed, String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    let title = lines
        .get(i)
        .and_then(|l| l.strip_prefix("# "))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "the file must start with a line `# Title`".to_string())?;
    i += 1;
    let mut sections: Vec<Section> = Vec::new();
    let mut open: Option<(String, Vec<&str>)> = None;
    for (line, prose) in markdown_lines::with_prose(lines[i..].iter().copied()) {
        if prose {
            if let Some(heading) = line.strip_prefix("## ") {
                close_section(&mut open, &mut sections);
                open = Some((heading.trim().to_string(), Vec::new()));
                continue;
            }
            if line.starts_with("# ") {
                return Err(format!("`{line}`: a docs page has one title, on its first line"));
            }
            if line.starts_with("###") {
                return Err(format!(
                    "`{line}`: a docs page has one level of headings (`## `), so that the list of contents matches it"
                ));
            }
            if is_table_rule(line) {
                return Err(format!(
                    "`{line}`: a docs page has no table, because a table does not fit a phone; write a list (`name: what it is`) or a code block"
                ));
            }
        }
        match open.as_mut() {
            Some((_, body)) => body.push(line),
            None if line.trim().is_empty() => {}
            None => return Err(format!("`{line}`: text before the first `## ` section")),
        }
    }
    close_section(&mut open, &mut sections);

    if sections.is_empty() {
        return Err("the page has no `## ` section".to_string());
    }
    if sections.len() > SECTIONS_MAX {
        return Err(format!(
            "the page has {} sections; at most {SECTIONS_MAX}",
            sections.len()
        ));
    }
    for (n, s) in sections.iter().enumerate() {
        if s.id.is_empty() {
            return Err(format!("the section `{}` has no letters for an id", s.title));
        }
        if sections[..n].iter().any(|o| o.id == s.id) {
            return Err(format!("the section `{}` is listed twice", s.title));
        }
    }
    Ok(Parsed { title, sections })
}

/// The names of the `<!-- insert:name -->` lines of a docs file, in order.
pub fn markers(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let name = line.strip_prefix("<!-- insert:")?.strip_suffix("-->")?;
            Some(name.trim().to_string())
        })
        .collect()
}

/// The Markdown of one section as html, with the inserts put in.
fn body_html(
    section: &Section,
    resolve: &dyn Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut options = comrak::Options::default();
    options.render.r#unsafe = true;
    options.extension.strikethrough = true;
    let mut html = comrak::markdown_to_html(&section.body, &options);
    for name in markers(&section.body) {
        let value = resolve(&name).map_err(|e| format!("insert `{name}`: {e}"))?;
        html = html.replace(&format!("<!-- insert:{name} -->"), &value);
    }
    Ok(html)
}

/// What a docs page is made from.
pub struct Docs<'a> {
    pub product: &'a Product,
    /// The id of the page in the site map, which lights the navigation.
    pub page_id: &'a str,
    /// The Markdown file.
    pub markdown: &'a str,
    /// Makes the html of an `<!-- insert:name -->` line.
    pub resolve: &'a dyn Fn(&str) -> Result<String, String>,
}

/// The script that marks the section the reader is in, in the list of contents.
pub const SPY: &str = "(function(){var links=document.querySelectorAll('.pd-toc a');\
if(!links.length||!('IntersectionObserver' in window))return;\
var by={};links.forEach(function(a){by[a.getAttribute('href').slice(1)]=a;});var cur=null;\
var io=new IntersectionObserver(function(es){es.forEach(function(e){if(!e.isIntersecting)return;\
if(cur)cur.removeAttribute('aria-current');cur=by[e.target.id]||null;\
if(cur)cur.setAttribute('aria-current','true');});},{rootMargin:'-10% 0px -80% 0px'});\
document.querySelectorAll('.pd-content h2[id]').forEach(function(h){io.observe(h);});})();";

/// The shared docs shell with `azul-docs.css`, inlined `docs-product.css`, Prism, and Azlin nav/footer.
pub fn docs_shell(
    accent: &str,
    page_id: &str,
    title: &str,
    extra_head: &str,
    main: &str,
) -> String {
    // The family stylesheet of the product docs pages.
    let css = crate::live_templates::template!("docs-product.css");
    let main = super::dropcap::mark_main(main, page_id);
    let extra = if extra_head.is_empty() {
        String::new()
    } else {
        format!("\n  {extra_head}")
    };
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\" data-accent=\"{accent}\">\n<head>\n  <title>{title}</title>\n  {head}{extra}\n  {prism}\n</head>\n\
         <body class=\"docs\">\n  {nav}\n  <main id=\"main-content\" role=\"main\">\n{main}  </main>\n  {footer}\n</body>\n</html>\n",
        accent = esc(accent),
        title = esc(title),
        head = super::get_docs_head_tags(false, Some(css.as_ref()), page_id),
        prism = super::get_prism_script(),
        nav = super::azlin_nav(page_id),
        footer = super::azlin_footer(),
    )
}

/// One entry of the list of contents: a link to the section with its title.
pub fn toc_item_html(id: &str, title: &str) -> String {
    format!("<li><a href=\"#{id}\">{}</a></li>\n", esc(title))
}

/// One section of a docs page: its heading, with the id the list of contents links to, and its text as html.
pub fn section_html(id: &str, title: &str, html: &str) -> String {
    format!(
        "<section class=\"pd-section\" aria-labelledby=\"{id}\">\n<h2 id=\"{id}\">{title}</h2>\n{html}</section>\n",
        title = esc(title),
    )
}

/// The two columns of a docs page: the list of contents (`toc`, the items of [`toc_item_html`]) and the sections.
pub fn layout_html(toc: &str, sections: &str) -> String {
    format!(
        "<div class=\"pd-layout\">\n\
         <nav class=\"pd-toc\" aria-label=\"Contents\">\n<ol>\n{toc}</ol>\n</nav>\n\
         <div class=\"docs-content pd-content\">\n{sections}</div>\n</div>\n"
    )
}

/// The title of the window: the title of the page, the product it belongs to unless the title names it, and the site. A list of
/// search results shows nothing else, and `Limits` or `Install` alone says too little. A page of the whole site (the imprint)
/// lights the home of its product and names none.
fn window_title(title: &str, product: &Product, page_id: &str) -> String {
    let of_the_site = product.home().is_some_and(|home| home.id == page_id);
    if of_the_site || title.contains(&product.name) {
        format!("{title} - Azlin")
    } else {
        format!("{title} - {} - Azlin", product.name)
    }
}

/// The whole page.
pub fn page_html(docs: &Docs<'_>) -> Result<String, String> {
    let parsed = parse(docs.markdown)?;
    let toc: String = parsed.sections.iter().map(|s| toc_item_html(&s.id, &s.title)).collect();
    let mut body = String::new();
    for section in &parsed.sections {
        body.push_str(&section_html(&section.id, &section.title, &body_html(section, docs.resolve)?));
    }
    let main = format!(
        "{}\n<script>{SPY}</script>\n",
        docs_chrome::sections(&esc(&parsed.title), &Frame::default(), &layout_html(&toc, &body)),
    );
    Ok(docs_shell(
        &docs.product.accent,
        docs.page_id,
        &window_title(&parsed.title, docs.product, docs.page_id),
        "",
        &main,
    ))
}

#[cfg(test)]
#[path = "product_docs_test.rs"]
mod product_docs_test;
