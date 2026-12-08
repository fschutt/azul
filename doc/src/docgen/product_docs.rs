//! The docs page of a product: `/storage/docs` and `/sdk/docs`.
//!
//! The long material of a product lives on its docs page, so that the page of the product can say
//! in a few lines what the product is. A docs page is one Markdown file:
//!
//! - The first line is the title (`# Title`), and the paragraph after it is the lede.
//! - Every `## ` heading starts a section. The build gives the section an id, and the list of
//!   contents on the left is made from the same headings.
//! - There is no other level of heading. A page that has one fails the build, so that the list of
//!   contents always matches the page.
//! - A fenced code block gets the Copy button of the docs shell.
//! - A line `<!-- insert:name -->` is replaced by html that the build makes: the download links,
//!   a picture of AzCtl, the tables of an API. A name that nobody can fill fails the build.
//!
//! The page uses the docs shell of the guide (`azul-docs.css`, the family stylesheet
//! `docs-product.css`), the navigation of its product and the beta bar.

use super::site_map::Product;

/// The family stylesheet of the product docs pages.
static CSS: &str = include_str!("../../templates/docs-product.css");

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
    pub lede: String,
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

/// True for the line that opens or closes a fenced code block.
fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```")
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

/// Splits a docs file into its title, its lede and its sections, and refuses a file whose headings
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
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    let mut lede_lines: Vec<&str> = Vec::new();
    while i < lines.len() && !lines[i].trim().is_empty() && !lines[i].starts_with('#') {
        lede_lines.push(lines[i].trim());
        i += 1;
    }
    let lede = lede_lines.join(" ");
    if lede.is_empty() {
        return Err("the title must be followed by a paragraph, the lede".to_string());
    }

    let mut sections: Vec<Section> = Vec::new();
    let mut open: Option<(String, Vec<&str>)> = None;
    let mut fenced = false;
    for line in lines[i..].iter().copied() {
        let fence = is_fence(line);
        if !fenced && !fence {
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
        }
        if fence {
            fenced = !fenced;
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
    Ok(Parsed {
        title,
        lede,
        sections,
    })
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

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The Markdown of one section as html, with the inserts put in.
fn body_html(
    section: &Section,
    resolve: &dyn Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut options = comrak::Options::default();
    options.render.r#unsafe = true;
    options.extension.table = true;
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
const SPY: &str = "(function(){var links=document.querySelectorAll('.pd-toc a');\
if(!links.length||!('IntersectionObserver' in window))return;\
var by={};links.forEach(function(a){by[a.getAttribute('href').slice(1)]=a;});var cur=null;\
var io=new IntersectionObserver(function(es){es.forEach(function(e){if(!e.isIntersecting)return;\
if(cur)cur.removeAttribute('aria-current');cur=by[e.target.id]||null;\
if(cur)cur.setAttribute('aria-current','true');});},{rootMargin:'-10% 0px -80% 0px'});\
document.querySelectorAll('.pd-content h2[id]').forEach(function(h){io.observe(h);});})();";

/// The whole page.
pub fn page_html(docs: &Docs<'_>) -> Result<String, String> {
    let parsed = parse(docs.markdown)?;
    let toc: String = parsed
        .sections
        .iter()
        .map(|s| format!("<li><a href=\"#{}\">{}</a></li>\n", s.id, esc(&s.title)))
        .collect();
    let mut body = String::new();
    for section in &parsed.sections {
        body.push_str(&format!(
            "<section class=\"pd-section\" aria-labelledby=\"{id}\">\n<h2 id=\"{id}\">{title}</h2>\n{html}</section>\n",
            id = section.id,
            title = esc(&section.title),
            html = body_html(section, docs.resolve)?,
        ));
    }
    let home = docs
        .product
        .home()
        .map(|p| p.path().to_string())
        .unwrap_or_else(|| "/".to_string());
    let main = format!(
        "<section class=\"docs-hero\">\n<div class=\"container\">\n\
         <p class=\"docs-eyebrow\"><a href=\"{home}\">{product}</a></p>\n\
         <h1>{title}</h1>\n<p class=\"docs-lede\">{lede}</p>\n</div>\n</section>\n\
         <section class=\"docs-body\">\n<div class=\"container\">\n<div class=\"pd-layout\">\n\
         <nav class=\"pd-toc\" aria-label=\"Contents\">\n<p class=\"pd-toc-title\">Contents</p>\n<ol>\n{toc}</ol>\n</nav>\n\
         <div class=\"docs-content pd-content\">\n{body}</div>\n</div>\n</div>\n</section>\n\
         <script>{SPY}</script>\n",
        home = esc(&home),
        product = esc(&docs.product.name),
        title = esc(&parsed.title),
        lede = esc(&parsed.lede),
    );
    let css = crate::live_templates::get("docs-product.css", CSS);
    Ok(format!(
        "<!DOCTYPE html>\n<html lang=\"en\" data-accent=\"{accent}\">\n<head>\n  <title>{title}</title>\n  {head}\n  {prism}\n</head>\n\
         <body class=\"docs\">\n  {nav}\n  <main id=\"main-content\" role=\"main\">\n{main}  </main>\n  {footer}\n</body>\n</html>\n",
        accent = esc(&docs.product.accent),
        title = esc(&format!("{} - Azlin", parsed.title)),
        head = super::get_docs_head_tags(false, Some(css.as_ref())),
        prism = super::get_prism_script(),
        nav = super::azlin_nav(docs.page_id),
        footer = super::azlin_footer(),
    ))
}

#[cfg(test)]
#[path = "product_docs_test.rs"]
mod product_docs_test;
