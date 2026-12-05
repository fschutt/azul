//! The roadmap pages: the overview of the five products, and one page for each product that has
//! no hand-written page yet. Every word comes from `doc/site_map.toml`.
//!
//! The pages are plain: a hero, then a few short sections. They take the colours of their product
//! through `<html data-accent>`, which flora.css maps onto the stone and the band.

use super::site_map::{Product, SiteMap};

/// The page shell, with markers for the parts this module fills in.
static TEMPLATE: &str = include_str!("../../templates/roadmap.template.html");

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Puts a page into the shell.
fn shell(title: &str, description: &str, accent: &str, page_id: &str, main: &str) -> String {
    let template = crate::live_templates::get("roadmap.template.html", TEMPLATE);
    template
        .replace("@TITLE@", &esc(title))
        .replace("@DESCRIPTION@", &esc(description))
        .replace("@ACCENT@", accent)
        .replace("<!-- NAV -->", &super::azlin_nav(page_id))
        .replace("<!-- MAIN -->", main)
        .replace("<!-- FOOTER -->", &super::azlin_footer())
}

/// The page of a product that has text in the site map. `None` for the others, whose pages are
/// written by hand.
pub fn product_page(map: &SiteMap, product: &Product) -> Option<String> {
    let text = product.page.as_ref()?;
    let paragraphs: String = text
        .what
        .iter()
        .map(|p| format!("<p>{}</p>\n", esc(p)))
        .collect();
    let bullets: String = text
        .who
        .iter()
        .map(|p| format!("<li>{}</li>\n", esc(p)))
        .collect();
    let roadmap_link = if map.roadmap.planned {
        String::new()
    } else {
        format!(
            "<div class=\"cta-buttons\"><a href=\"{}\" class=\"btn btn-secondary \
             btn-hero-secondary\">See the roadmap</a></div>",
            esc(&map.roadmap.href)
        )
    };
    let main = format!(
        "<section class=\"hero\" aria-labelledby=\"hero-heading\">\n\
         <div class=\"container\"><div class=\"hero-content\">\n\
         <span class=\"hero-badge\">{status}</span>\n\
         <h1 id=\"hero-heading\">{name}</h1>\n\
         <p class=\"hero-subtitle\">{lede}</p>\n\
         {roadmap_link}\n\
         </div></div>\n\
         </section>\n\
         <section class=\"rm-section\" aria-labelledby=\"what-heading\">\n\
         <div class=\"container rm-grid\">\n\
         <div><h2 id=\"what-heading\">What it is</h2>\n{paragraphs}</div>\n\
         <div><h2 id=\"who-heading\">Who it is for</h2>\n<ul>\n{bullets}</ul></div>\n\
         </div>\n\
         </section>\n\
         <section class=\"rm-section\" aria-labelledby=\"stands-heading\">\n\
         <div class=\"container\">\n\
         <h2 id=\"stands-heading\">Where it stands</h2>\n\
         <p>{stands}</p>\n\
         <p>{news}</p>\n\
         </div>\n\
         </section>\n",
        status = product.status_label(),
        name = esc(&product.name),
        lede = esc(&text.lede),
        stands = esc(&text.status),
        news = esc(&map.roadmap.news),
    );
    Some(shell(
        &format!("{} - Azlin", product.name),
        &format!("{} {}", product.tagline, product.summary),
        &product.accent,
        &product.id,
        &main,
    ))
}

/// The roadmap overview: the products in the order they ship.
pub fn overview_page(map: &SiteMap) -> String {
    let mut steps = String::new();
    for (i, product) in map.roadmap_order().into_iter().enumerate() {
        let name = match product.home() {
            Some(home) => format!("<a href=\"{}\">{}</a>", esc(&home.href), esc(&product.name)),
            None => esc(&product.name),
        };
        steps.push_str(&format!(
            "<li class=\"rm-step\" data-accent=\"{accent}\">\n\
             <span class=\"rm-n\" aria-hidden=\"true\">{n}</span>\n\
             <h3>{name}</h3>\n\
             <span class=\"rm-status\">{status}</span>\n\
             <p>{summary}</p>\n\
             </li>\n",
            accent = product.accent,
            n = i + 1,
            status = product.status_label(),
            summary = esc(&product.summary),
        ));
    }
    let blog = map.page_href("blog");
    let releases = map.page_href("releases");
    let news_links = match (blog, releases) {
        (Some(b), Some(r)) => format!(
            "<p><a href=\"{}\">Read the blog</a> or see the <a href=\"{}\">release notes</a>.</p>",
            esc(b),
            esc(r)
        ),
        _ => String::new(),
    };
    let road = &map.roadmap;
    let main = format!(
        "<section class=\"hero\" aria-labelledby=\"hero-heading\">\n\
         <div class=\"container\"><div class=\"hero-content\">\n\
         <h1 id=\"hero-heading\">{title}</h1>\n\
         <p class=\"hero-subtitle\">{lede}</p>\n\
         </div></div>\n\
         </section>\n\
         <section class=\"rm-section\" aria-labelledby=\"steps-heading\">\n\
         <div class=\"container\">\n\
         <h2 id=\"steps-heading\">The five steps</h2>\n\
         <ol class=\"rm-steps\">\n{steps}</ol>\n\
         <p>{note}</p>\n\
         </div>\n\
         </section>\n\
         <section class=\"rm-section\" aria-labelledby=\"news-heading\">\n\
         <div class=\"container\">\n\
         <h2 id=\"news-heading\">Stay informed</h2>\n\
         <p>{news}</p>\n\
         {news_links}\n\
         </div>\n\
         </section>\n",
        title = esc(&road.title),
        lede = esc(&road.lede),
        note = esc(&road.note),
        news = esc(&road.news),
    );
    shell(
        &format!("{} - Azlin", road.title),
        &format!("{} {}", road.blurb, road.lede),
        "blue",
        &road.id,
        &main,
    )
}

/// Every page of this module, as (path of the file under the site root, html). The files are
/// written whether or not the pages are marked planned: the flag in the site map and the file
/// are changed together, and the build fails when they disagree.
pub fn pages(map: &SiteMap) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for product in &map.products {
        let Some(html) = product_page(map, product) else {
            continue;
        };
        let Some(first) = product.pages().next() else {
            continue;
        };
        out.push((first.path().trim_matches('/').to_string(), html));
    }
    out.push((
        map.roadmap.href.trim_matches('/').to_string(),
        overview_page(map),
    ));
    out
}

#[cfg(test)]
#[path = "roadmap_test.rs"]
mod roadmap_test;
