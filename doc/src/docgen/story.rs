//! The other products of the site, on the front page of the site: one card for each, so that a reader of the first product finds the others.
//!
//! A card has the order of every block of the site: the name of the product as a heading that is no link, one line in the italic of
//! the site that says what the product does for the reader, and a button to the overview of the product. The products and their
//! order are the ones of the site map. The line of a product is the key `story-<product>-line` in `doc/l10n/en/common.ftl`. A product
//! with no public page has no card, and so has the product of the front page itself: it has no line, because the page that
//! shows the cards is its own.
//!
//! Only the front page of the site (the overview of the first product) has the cards: at its end, above the footer, at the marker
//! [`MARKER`] of its template. No other page has them.

use super::site_map::SiteMap;
use crate::docgen::example_block::esc;
use crate::l10n;

/// Where the template of the front page has the cards.
pub const MARKER: &str = "<!-- STORY_PRODUCTS -->";

/// The key of the line of a product.
pub fn line_key(product: &str) -> String {
    format!("story-{product}-line")
}

/// Whether a product has a line, and so a card on the front page of another product.
pub fn has_line(product: &str) -> bool {
    l10n::catalog::lookup_english(&line_key(product)).is_some()
}

/// The section with a card for every public product but `current` that has a line. An empty string when there is none.
pub fn section_html(map: &SiteMap, current: &str) -> String {
    let mut cards = String::new();
    for product in map.products.iter().filter(|p| p.id != current) {
        let Some(home) = product.home() else { continue };
        if !has_line(&product.id) {
            continue;
        }
        cards.push_str(&format!(
            "<article class=\"feature-card story-card\" data-story=\"{id}\">\n\
             <h3>{name}</h3>\n\
             <div class=\"app-copy app-card-text\"><p>{line}</p></div>\n\
             <a class=\"btn btn-secondary\" href=\"{href}\">{more}</a>\n\
             </article>\n",
            id = esc(&product.id),
            name = l10n::mirror(&format!("nav-product-{}", product.id), &product.name),
            line = l10n::en(&line_key(&product.id)),
            href = esc(&home.href),
            more = l10n::en("story-more"),
        ));
    }
    if cards.is_empty() {
        return String::new();
    }
    format!(
        "<section class=\"features-section story-section\" aria-labelledby=\"story-heading\">\n\
         <div class=\"container\">\n\
         <h2 id=\"story-heading\">{title}</h2>\n\
         <div class=\"features-grid story-grid\">\n{cards}</div>\n\
         </div>\n\
         </section>\n",
        title = l10n::en("story-title"),
    )
}

#[cfg(test)]
#[path = "story_test.rs"]
mod story_test;
