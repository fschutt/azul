//! The navigation of the site, drawn from the site map.
//!
//! Two lists come out of the same data:
//!
//! - the tabs of the strip, each with a flyover card that holds the groups and pages of the
//!   product ([`tabs_html`]),
//! - the list of the drawer that the logo orb opens on a phone ([`drawer_html`]).
//!
//! Both show names only. The footer does not repeat them.
//!
//! The behavior (hover, keyboard, tap, the dismiss button of the beta banner) is in
//! `templates/site-nav.js`. Without script every tab is a plain link, and the flyover opens on
//! hover and on focus through CSS alone.

use super::site_map::{Page, Product, SiteMap};

/// The words of the beta banner, and the label of its button.
pub static BETA_TEXT: &str = "Product still in Beta:";
pub static NOTIFY_LABEL: &str = "Get notified";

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
/// `active` is the id of the page being built. The tab of its product is the sunken button of
/// the strip. The others are raised.
pub fn tabs_html(map: &SiteMap, active: &str) -> String {
    let here = map.product_of(active).map(|p| p.id.as_str());
    let mut out = String::from("<ul class=\"nav-links\">\n");
    for product in map.public_products() {
        let Some(home) = product.home() else { continue };
        let state = if here != Some(product.id.as_str()) {
            ""
        } else if home.id == active {
            " aria-current=\"page\""
        } else {
            " aria-current=\"true\""
        };
        out.push_str(&format!(
            "<li class=\"nav-item\" data-accent=\"{accent}\">\n\
             <a class=\"btn btn-primary fl-tab\" href=\"{href}\"{state} aria-expanded=\"false\" \
             aria-controls=\"fly-{id}\">{name}</a>\n{fly}</li>\n",
            accent = product.accent,
            href = esc(&home.href),
            id = product.id,
            name = esc(&product.name),
            fly = flyover_html(product, active),
        ));
    }
    out.push_str("</ul>");
    out
}

/// The flyover of a product: its groups, each with the names of its pages.
fn flyover_html(product: &Product, active: &str) -> String {
    let mut out = format!(
        "<div class=\"fl-fly\" id=\"fly-{id}\" role=\"group\" aria-label=\"{name}\">\n\
         <div class=\"fl-fly-in\">\n",
        id = product.id,
        name = esc(&product.name),
    );
    for (group, pages) in product.public_groups() {
        out.push_str(&format!(
            "<div class=\"fl-fly-group\"><p aria-hidden=\"true\">{title}</p>\n\
             <ul aria-label=\"{title}\">\n",
            title = esc(&group.title),
        ));
        for page in pages {
            out.push_str(&format!(
                "<li><a href=\"{href}\"{state}>{title}</a></li>\n",
                href = esc(&page.href),
                state = current(page, active),
                title = esc(&page.title),
            ));
        }
        out.push_str("</ul></div>\n");
    }
    out.push_str("</div>\n</div>\n");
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
            "<div class=\"fl-m\" data-accent=\"{accent}\">\n\
             <a class=\"fl-m-head\" href=\"{href}\"{state}>{name}</a>\n",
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
    out.push_str("</aside>");
    out
}

/// The beta banner under the strip, for the pages of a product that has `beta = true`.
///
/// It holds the words, the button that opens the sign-up (`notify.js` attaches the popover to
/// every `[data-notify]`), and the button that dismisses the bar (`site-nav.js`). Without script
/// the sign-up is a plain link to `/notify.html`. A small script after the bar hides it before the
/// first paint when the reader closed it earlier. A returning reader then sees no flash. When
/// storage is blocked, the bar simply shows.
pub fn banner_html(map: &SiteMap, active: &str) -> String {
    let Some(product) = map.product_of(active).filter(|p| p.beta) else {
        return String::new();
    };
    format!(
        "<link rel=\"stylesheet\" href=\"/notify.css\">\n\
         <div class=\"fl-beta\" role=\"region\" aria-label=\"Beta notice\" data-beta=\"{id}\">\n\
         <span>{text}</span> <button type=\"button\" class=\"btn btn-secondary fl-notify\" data-notify=\"{id}\">{label}</button>\
         <noscript><a class=\"btn btn-secondary fl-notify\" href=\"/notify.html?product={id}\">{label}</a></noscript>\n\
         <button class=\"fl-beta-x\" type=\"button\" aria-label=\"Dismiss\"><span aria-hidden=\"true\">&times;</span></button>\n\
         </div>\n\
         <script src=\"/notify.js\" defer></script>\n\
         <script>try{{if(localStorage.getItem(\"azul-beta-{id}\"))document.currentScript.previousElementSibling.previousElementSibling.hidden=true}}catch(e){{}}</script>",
        id = product.id,
        text = BETA_TEXT,
        label = NOTIFY_LABEL,
    )
}

#[cfg(test)]
#[path = "site_nav_test.rs"]
mod site_nav_test;
