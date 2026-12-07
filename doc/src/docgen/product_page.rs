//! The pages of the products that are not shipped: a title, and one block for each feature.
//!
//! The text is in `doc/product_pages.toml`. A feature has a name and one or two short sentences. It may carry a
//! label (`status = "planned"` shows "Status: planned"), a picture and code. The label comes off
//! when the feature ships.
//!
//! [`feature_blocks_html`] and [`page_html`] take the features as a list, so a page can be fed
//! from another data file. The pages take the colors of their product through `<html
//! data-accent>`, which flora.css maps onto the stone and the band.

use serde_derive::Deserialize;

use super::site_map::{Product, SiteMap};

/// The page shell, with markers for the parts this module fills in.
static TEMPLATE: &str = include_str!("../../templates/product.template.html");

/// The features of the pages, compiled into the binary.
static EMBEDDED: &str = include_str!("../../product_pages.toml");

/// The statuses a feature may carry.
pub static STATUSES: &[&str] = &["planned"];

/// One feature of a product.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub name: String,
    /// One plain sentence.
    pub text: String,
    /// `planned` shows the label "Status: planned". A feature that has shipped has none.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub image: Option<Image>,
    /// Code that is already rendered as HTML.
    #[serde(default)]
    pub code: Option<String>,
}

/// A picture of a feature. The size keeps the page from jumping while it loads.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub src: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
}

/// The page of one product in the data file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageData {
    /// The id of the product in the site map.
    pub product: String,
    #[serde(default, rename = "feature")]
    pub features: Vec<Feature>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    #[serde(default, rename = "page")]
    pages: Vec<PageData>,
}

/// The pages of the data file. A test keeps it valid.
pub fn embedded() -> Vec<PageData> {
    parse(EMBEDDED).unwrap_or_else(|problems| {
        panic!(
            "doc/product_pages.toml is not valid:\n  {}",
            problems.join("\n  ")
        )
    })
}

/// Reads and checks the data of the pages against the site map.
pub fn parse(text: &str) -> Result<Vec<PageData>, Vec<String>> {
    let content: Content = toml::from_str(text).map_err(|e| vec![format!("not readable: {e}")])?;
    let problems = validate(&content.pages, &SiteMap::embedded());
    if problems.is_empty() {
        Ok(content.pages)
    } else {
        Err(problems)
    }
}

/// What can be wrong with the data of the pages.
pub fn validate(pages: &[PageData], map: &SiteMap) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = Vec::new();
    for page in pages {
        let what = format!("the page of `{}`", page.product);
        if map.product(&page.product).is_none() {
            problems.push(format!("{what} names a product the site map does not have"));
        }
        if seen.contains(&page.product) {
            problems.push(format!("{what} is listed twice"));
        }
        seen.push(page.product.clone());
        for feature in &page.features {
            let name = &feature.name;
            if name.trim().is_empty() || feature.text.trim().is_empty() {
                problems.push(format!("{what}: a feature needs a name and a sentence"));
            }
            if feature.text.split(". ").count() > 2 || feature.text.split_whitespace().count() > 40
            {
                problems.push(format!(
                    "{what}: `{name}` must be one or two sentences of at most 40 words"
                ));
            }
            if let Some(status) = &feature.status {
                if !STATUSES.contains(&status.as_str()) {
                    problems.push(format!("{what}: `{name}` has the status `{status}`"));
                }
            }
            if let Some(image) = &feature.image {
                if image.alt.trim().is_empty() || image.width == 0 || image.height == 0 {
                    problems.push(format!(
                        "{what}: the picture of `{name}` needs a description and a size"
                    ));
                }
            }
        }
    }
    problems
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The blocks of a list of features, as `<li>`s of a list. A block holds the name, the sentence,
/// the picture and the code when there are any, and the status label.
pub fn feature_blocks_html(features: &[Feature]) -> String {
    let mut out = String::new();
    for feature in features {
        out.push_str(&format!(
            "<li class=\"pf\">\n<h2>{}</h2>\n<p>{}</p>\n",
            esc(&feature.name),
            esc(&feature.text)
        ));
        if let Some(image) = &feature.image {
            out.push_str(&format!(
                "<img src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
                esc(&image.src),
                esc(&image.alt),
                image.width,
                image.height
            ));
        }
        if let Some(code) = &feature.code {
            out.push_str(code);
            out.push('\n');
        }
        if let Some(status) = &feature.status {
            out.push_str(&format!(
                "<span class=\"pf-status\">Status: {}</span>\n",
                esc(status)
            ));
        }
        out.push_str("</li>\n");
    }
    out
}

/// A whole page: the shell, the title and the blocks of `features`.
pub fn page_html(product: &Product, features: &[Feature]) -> String {
    let blocks = if features.is_empty() {
        String::new()
    } else {
        format!(
            "<section class=\"pf-section\" aria-label=\"Features\">\n<div class=\"container\">\n\
             <ul class=\"pf-list\">\n{}</ul>\n</div>\n</section>\n",
            feature_blocks_html(features)
        )
    };
    let main = format!("{}{blocks}", hero_html(&product.name, ""));
    shell(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &main,
    )
}

/// The band at the top of a page: the title, and `after` below it.
pub fn hero_html(title: &str, after: &str) -> String {
    format!(
        "<section class=\"hero\" aria-labelledby=\"hero-heading\">\n\
         <div class=\"container\"><div class=\"hero-content\">\n\
         <h1 id=\"hero-heading\">{}</h1>\n{after}\
         </div></div>\n\
         </section>\n",
        esc(title)
    )
}

/// Puts `main` into the page shell. `page_id` is the page of the site map that lights the
/// navigation, and `accent` the color set of the page.
pub fn shell(title: &str, accent: &str, page_id: &str, main: &str) -> String {
    let template = crate::live_templates::get("product.template.html", TEMPLATE);
    template
        .replace("@TITLE@", &esc(title))
        .replace("@ACCENT@", accent)
        .replace("<!-- NAV -->", &super::azlin_nav(page_id))
        .replace("<!-- MAIN -->", main)
        .replace("<!-- FOOTER -->", &super::azlin_footer())
}

/// Every page of this module, as (path of the file under the site root, html). The files are written
/// whether or not the pages are marked planned in the site map. The flag and the file change
/// together, and the build fails when they disagree.
pub fn pages(map: &SiteMap) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for data in embedded() {
        let Some(product) = map.product(&data.product) else {
            continue;
        };
        // A product that is hidden has no public page, and its page is not written.
        let Some(home) = product.home() else {
            continue;
        };
        out.push((
            home.path().trim_matches('/').to_string(),
            page_html(product, &data.features),
        ));
    }
    out
}

#[cfg(test)]
#[path = "product_page_test.rs"]
mod product_page_test;
