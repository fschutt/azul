//! The navigation of the site, drawn from the site map.
//!
//! Two lists come out of the same data:
//!
//! - the tabs of the strip, each with a flyover card that holds the groups and pages of the
//!   product ([`tabs_html`]),
//! - the list of the drawer that the logo orb opens on a phone ([`drawer_html`]).
//!
//! Both show names only, and both build the lists of the groups with [`groups_html`], so they
//! cannot list different pages. The footer does not repeat them. The group "Server tools"
//! ([`server_tools_html`]) ends every flyover and the drawer: the same three links everywhere.
//!
//! The behavior (hover, keyboard, tap, the orb, the dismiss button of the beta banner) is in
//! `templates/site-nav.js`. Without script every tab is a plain link, and the flyover opens on
//! hover and on focus through CSS alone.

use super::site_map::{Page, Product, ServerTools, SiteMap};

/// The product whose flyover the orb opens on a page that belongs to no product.
pub static ORB_DEFAULT: &str = "workspace";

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

/// ` aria-current` on the tab or the heading of a product: `page` when its overview is the page
/// the reader is on, `true` when the reader is deeper in the product.
fn product_state(product: &Product, active: &str) -> &'static str {
    let Some(home) = product.home() else {
        return "";
    };
    if home.id == active {
        " aria-current=\"page\""
    } else if product.pages().any(|p| p.id == active) {
        " aria-current=\"true\""
    } else {
        ""
    }
}

/// The product whose flyover the orb opens: the product of the page, and on a page of no
/// product the Workspace (else the first product).
pub fn orb_product<'a>(map: &'a SiteMap, active: &str) -> Option<&'a Product> {
    let public = map.public_products();
    map.product_of(active)
        .filter(|p| p.is_public())
        .or_else(|| public.iter().copied().find(|p| p.id == ORB_DEFAULT))
        .or_else(|| public.first().copied())
}

/// The lists of the groups of a product: for each group with a public page, its title and the
/// names of its pages. The flyover and the drawer both draw their lists here. `class` is the class
/// of the block of a group.
fn groups_html(product: &Product, active: &str, class: &str) -> String {
    let mut out = String::new();
    for (group, pages) in product.public_groups() {
        out.push_str(&format!(
            "<div class=\"{class}\"><p aria-hidden=\"true\">{title}</p>\n\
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
    out
}

/// The tabs, one per public product, each followed by its flyover.
///
/// `active` is the id of the page being built. The tab of its product is the sunken button of
/// the strip. The others are raised. The item the orb opens carries `data-orb`.
///
/// A tab holds two labels: the name of the product (`fl-tab-long`) and its short label
/// (`fl-tab-short`). The stylesheet shows the long one while the strip has room and the short one
/// when it has not. The accessible name is the name of the product (`aria-label`), so the short
/// label is only for the eye.
pub fn tabs_html(map: &SiteMap, active: &str) -> String {
    let orb = orb_product(map, active).map(|p| p.id.as_str());
    let mut out = String::from("<ul class=\"nav-links\">\n");
    for product in map.public_products() {
        let Some(home) = product.home() else { continue };
        let target = if orb == Some(product.id.as_str()) {
            " data-orb"
        } else {
            ""
        };
        out.push_str(&format!(
            "<li class=\"nav-item\" data-accent=\"{accent}\"{target}>\n\
             <a class=\"btn btn-primary fl-tab\" href=\"{href}\"{state} aria-label=\"{name}\" \
             aria-expanded=\"false\" aria-controls=\"fly-{id}\">\
             <span class=\"fl-tab-long\">{name}</span>\
             <span class=\"fl-tab-short\" aria-hidden=\"true\">{short}</span></a>\n{fly}</li>\n",
            accent = product.accent,
            href = esc(&home.href),
            state = product_state(product, active),
            id = product.id,
            name = esc(&product.name),
            short = esc(&product.short),
            fly = flyover_html(map, product, active),
        ));
    }
    out.push_str("</ul>");
    out
}

/// The flyover of a product: its groups, each with the names of its pages.
fn flyover_html(map: &SiteMap, product: &Product, active: &str) -> String {
    format!(
        "<div class=\"fl-fly\" id=\"fly-{id}\" role=\"group\" aria-label=\"{name}\">\n\
         <div class=\"fl-fly-in\">\n{groups}{tools}</div>\n</div>\n",
        id = product.id,
        name = esc(&product.name),
        groups = groups_html(product, active, "fl-fly-group"),
        tools = server_tools_html(&map.server_tools, "fl-fly-group"),
    )
}

/// The group "Server tools": the plain name of each tool as a link to its page, in the same markup as
/// the groups of a product. The flyover of every product ends with it, and the drawer holds it once.
/// Nothing when the map has no tool link.
fn server_tools_html(tools: &ServerTools, class: &str) -> String {
    if tools.links.is_empty() {
        return String::new();
    }
    let items: String = tools
        .links
        .iter()
        .map(|l| format!("<li><a href=\"{}\">{}</a></li>\n", esc(&l.href), esc(&l.name)))
        .collect();
    format!(
        "<div class=\"{class}\"><p aria-hidden=\"true\">{title}</p>\n<ul aria-label=\"{title}\">\n{items}</ul></div>\n",
        title = esc(&tools.title),
    )
}

/// The list of the drawer: a block for each public product, all of them expanded. A block has the
/// button of the product, the same one the strip has, and under it the groups and pages of the
/// flyover of the product.
pub fn drawer_html(map: &SiteMap, active: &str) -> String {
    let mut out = String::from(
        "<aside class=\"mobile-menu\" id=\"site-nav-panel\" aria-label=\"Site navigation\">\n",
    );
    for product in map.public_products() {
        let Some(home) = product.home() else { continue };
        out.push_str(&format!(
            "<div class=\"fl-m\" data-accent=\"{accent}\" role=\"group\" aria-label=\"{name}\">\n\
             <a class=\"btn btn-primary fl-tab fl-m-head\" href=\"{href}\"{state}>{name}</a>\n\
             {groups}</div>\n",
            accent = product.accent,
            href = esc(&home.href),
            state = product_state(product, active),
            name = esc(&product.name),
            groups = groups_html(product, active, "fl-m-group"),
        ));
    }
    if !map.server_tools.links.is_empty() {
        out.push_str(&format!(
            "<div class=\"fl-m\" role=\"group\" aria-label=\"{}\">\n{}</div>\n",
            esc(&map.server_tools.title),
            server_tools_html(&map.server_tools, "fl-m-group"),
        ));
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
         <div class=\"container fl-beta-in\">\n\
         <span>{text}</span> <button type=\"button\" class=\"btn btn-secondary fl-notify\" data-notify=\"{id}\">{label}</button>\
         <noscript><a class=\"btn btn-secondary fl-notify\" href=\"/notify.html?product={id}\">{label}</a></noscript>\n\
         <button class=\"fl-beta-x\" type=\"button\" aria-label=\"Dismiss\"><span aria-hidden=\"true\">&times;</span></button>\n\
         </div>\n\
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
