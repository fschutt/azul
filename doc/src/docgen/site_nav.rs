//! The navigation of the site, drawn from the site map.
//!
//! Three lists come out of the same data:
//!
//! - the tabs of the strip, each with a flyover card that holds the groups and pages of the
//!   product ([`tabs_html`]),
//! - the list of the drawer that the logo orb opens on a phone ([`drawer_html`]),
//! - the links of the footer ([`footer_html`]).
//!
//! The behavior (hover, keyboard, tap, the dismiss button of the beta banner) is in
//! `templates/site-nav.js`. Without script every tab is a plain link and the flyover opens on
//! hover and on focus through CSS alone.

use super::site_map::{Page, Product, SiteMap};

/// The sentence of the beta banner.
pub static BETA_TEXT: &str = "This feature is still in beta";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// ` aria-current="page"` on the link of the page the reader is on.
fn current(page: &Page, active: &str) -> &'static str {
    if page.id == active {
        " aria-current=\"page\""
    } else {
        ""
    }
}

/// The tabs, one per public product, each followed by its flyover.
///
/// `active` is the id of the page being built. The tab of its product is the primary button of
/// the strip, the others are plain buttons.
pub fn tabs_html(map: &SiteMap, active: &str) -> String {
    let here = map.product_of(active).map(|p| p.id.as_str());
    let mut out = String::from("<ul class=\"nav-links\">\n");
    for product in map.public_products() {
        let Some(home) = product.home() else { continue };
        let in_product = here == Some(product.id.as_str());
        let (kind, state) = if !in_product {
            ("btn-secondary", "")
        } else if home.id == active {
            ("btn-primary", " aria-current=\"page\"")
        } else {
            ("btn-primary", " aria-current=\"true\"")
        };
        out.push_str(&format!(
            "<li class=\"nav-item\" data-accent=\"{accent}\">\n\
             <a class=\"btn {kind} fl-tab\" href=\"{href}\"{state} aria-expanded=\"false\" \
             aria-controls=\"fly-{id}\">{name}</a>\n{fly}</li>\n",
            accent = product.accent,
            href = esc(&home.href),
            id = product.id,
            name = esc(&product.name),
            fly = flyover_html(map, product, active),
        ));
    }
    out.push_str("</ul>");
    out
}

/// The flyover card of a product: its name and tagline, its groups, and the roadmap link.
fn flyover_html(map: &SiteMap, product: &Product, active: &str) -> String {
    let mut out = format!(
        "<div class=\"fl-fly\" id=\"fly-{id}\" role=\"group\" aria-label=\"{name}\">\n\
         <p class=\"fl-fly-head\"><b>{name}</b><span>{tagline}</span>{status}</p>\n\
         <div class=\"fl-fly-cols\">\n",
        id = product.id,
        name = esc(&product.name),
        tagline = esc(&product.tagline),
        status = if product.status == "available" {
            String::new()
        } else {
            format!("<i class=\"fl-fly-status\">{}</i>", product.status_label())
        },
    );
    for (group, pages) in product.public_groups() {
        out.push_str(&format!(
            "<div class=\"fl-fly-group\"><p aria-hidden=\"true\">{title}</p>\n<ul aria-label=\"{title}\">\n",
            title = esc(&group.title),
        ));
        for page in pages {
            out.push_str(&format!(
                "<li><a href=\"{href}\"{state}><b>{title}</b><small>{blurb}</small></a></li>\n",
                href = esc(&page.href),
                state = current(page, active),
                title = esc(&page.title),
                blurb = esc(&page.blurb),
            ));
        }
        out.push_str("</ul></div>\n");
    }
    out.push_str("</div>\n");
    if !map.roadmap.planned {
        let road = &map.roadmap;
        out.push_str(&format!(
            "<a class=\"fl-fly-foot\" href=\"{href}\"{state}><b>{title}</b><small>{blurb}</small></a>\n",
            href = esc(&road.href),
            state = if road.id == active { " aria-current=\"page\"" } else { "" },
            title = esc(&road.title),
            blurb = esc(&road.blurb),
        ));
    }
    out.push_str("</div>\n");
    out
}

/// The list of the drawer: every public product, with all its pages directly under it.
///
/// The product name links to the overview page of the product, so the overview is not listed a
/// second time under it.
pub fn drawer_html(map: &SiteMap, active: &str) -> String {
    let mut out = String::from(
        "<aside class=\"mobile-menu\" id=\"site-nav-panel\" aria-label=\"Site navigation\">\n",
    );
    for product in map.public_products() {
        let Some(home) = product.home() else { continue };
        out.push_str(&format!(
            "<div class=\"fl-m\" data-accent=\"{accent}\">\n<a class=\"fl-m-head\" href=\"{href}\"{state}>{name}</a>\n",
            accent = product.accent,
            href = esc(&home.href),
            state = current(home, active),
            name = esc(&product.name),
        ));
        let rest: Vec<&Page> = product
            .groups
            .iter()
            .flat_map(|g| g.pages.iter())
            .filter(|p| p.is_public() && p.id != home.id)
            .collect();
        if !rest.is_empty() {
            out.push_str("<ul>\n");
            for page in rest {
                out.push_str(&format!(
                    "<li><a href=\"{href}\"{state}>{title}</a></li>\n",
                    href = esc(&page.href),
                    state = current(page, active),
                    title = esc(&page.title),
                ));
            }
            out.push_str("</ul>\n");
        }
        out.push_str("</div>\n");
    }
    if !map.roadmap.planned {
        let road = &map.roadmap;
        out.push_str(&format!(
            "<a class=\"fl-m-head fl-m-road\" href=\"{href}\"{state}>{title}</a>\n",
            href = esc(&road.href),
            state = if road.id == active {
                " aria-current=\"page\""
            } else {
                ""
            },
            title = esc(&road.title),
        ));
    }
    out.push_str("</aside>");
    out
}

/// The beta banner under the strip, for the pages of a product that has `beta = true`.
///
/// It is a plain bar without script. `site-nav.js` adds the dismiss behavior. The small script
/// after it hides the bar before the first paint when the reader closed it earlier, so a
/// returning reader sees no flash. Storage may be blocked, and then the bar simply shows.
pub fn banner_html(map: &SiteMap, active: &str) -> String {
    let Some(product) = map.product_of(active).filter(|p| p.beta) else {
        return String::new();
    };
    format!(
        "<div class=\"fl-beta\" role=\"region\" aria-label=\"Beta notice\" data-beta=\"{id}\">\n\
         <p>{text}</p>\n\
         <button class=\"fl-beta-x\" type=\"button\" aria-label=\"Dismiss\"><span aria-hidden=\"true\">&times;</span></button>\n\
         </div>\n\
         <script>try{{if(localStorage.getItem(\"azul-beta-{id}\"))document.currentScript.previousElementSibling.hidden=true}}catch(e){{}}</script>",
        id = product.id,
        text = BETA_TEXT,
    )
}

/// The links of the footer: the products and the roadmap.
pub fn footer_html(map: &SiteMap) -> String {
    let mut out = String::from("<nav class=\"docs-footer-nav\" aria-label=\"Products\">\n<ul>\n");
    for product in map.public_products() {
        let Some(home) = product.home() else { continue };
        out.push_str(&format!(
            "<li><a href=\"{}\">{}</a></li>\n",
            esc(&home.href),
            esc(&product.name)
        ));
    }
    if !map.roadmap.planned {
        out.push_str(&format!(
            "<li><a href=\"{}\">{}</a></li>\n",
            esc(&map.roadmap.href),
            esc(&map.roadmap.title)
        ));
    }
    out.push_str("</ul>\n</nav>");
    out
}

#[cfg(test)]
#[path = "site_nav_test.rs"]
mod site_nav_test;
