use std::collections::BTreeSet;

use super::*;

/// Two public products, a planned page, and a product with nothing public.
const MAP: &str = r#"
[[product]]
id = "alpha"
name = "Alpha & Co"
short = "Alpha"
accent = "blue"
status = "available"
beta = false

[[product.group]]
title = "Start"

[[product.group.page]]
id = "alpha-home"
title = "Overview"
href = "/alpha/"

[[product.group.page]]
id = "alpha-guide"
title = "Guide"
href = "/alpha/guide"

[[product.group.page]]
id = "alpha-later"
title = "Later"
href = "/alpha/later"
planned = true

[[product.group]]
title = "Project"

[[product.group.page]]
id = "alpha-code"
title = "Code"
href = "https://example.org/alpha"
external = true

[[product]]
id = "beta"
name = "Beta"
short = "Beta"
accent = "green"
status = "beta"
beta = true

[[product.group]]
title = "About"

[[product.group.page]]
id = "beta-home"
title = "Overview"
href = "/beta"

[[product]]
id = "gamma"
name = "Gamma"
short = "Gamma"
accent = "red"
status = "planned"
beta = true

[[product.group]]
title = "About"

[[product.group.page]]
id = "gamma-home"
title = "Overview"
href = "/gamma"
planned = true
"#;

fn map() -> SiteMap {
    SiteMap::parse(MAP).unwrap_or_else(|p| panic!("the test map is invalid: {p:?}"))
}

/// Every `href="..."` of `html`.
fn hrefs(html: &str) -> BTreeSet<String> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn there_is_one_tab_per_public_product_in_the_order_of_the_map() {
    let html = tabs_html(&map(), "alpha-home");
    assert_eq!(html.matches("fl-tab\"").count(), 2, "{html}");
    assert!(
        html.find("fl-tab-long\">Alpha &amp; Co</span>").unwrap()
            < html.find("fl-tab-long\">Beta</span>").unwrap()
    );
    assert!(
        !html.contains("Gamma"),
        "a product with no public page has no tab"
    );
}

/// The product navigation is on a page once. The footer and the drawer do not repeat the tabs.
#[test]
fn the_tabs_are_on_a_page_once() {
    let m = map();
    let html = tabs_html(&m, "alpha-home");
    assert_eq!(
        html.matches("<ul class=\"nav-links\">").count(),
        1,
        "{html}"
    );
    for product in m.public_products() {
        let tab = format!(">{}</span></a>\n<div class=\"fl-fly\"", esc(&product.short));
        assert_eq!(html.matches(&tab).count(), 1, "{}", product.name);
    }
}

#[test]
fn every_tab_is_a_plain_link_to_the_overview_of_its_product() {
    let html = tabs_html(&map(), "alpha-home");
    assert!(
        html.contains("class=\"btn btn-primary fl-tab\" href=\"/alpha/\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"btn btn-primary fl-tab\" href=\"/beta\""),
        "{html}"
    );
}

#[test]
fn only_the_tab_of_the_current_product_is_marked_current() {
    let html = tabs_html(&map(), "beta-home");
    assert_eq!(
        html.matches("fl-tab\" href=\"/beta\" aria-current=\"page\"")
            .count(),
        1,
        "{html}"
    );
    assert!(
        !html.contains("fl-tab\" href=\"/alpha/\" aria-current"),
        "{html}"
    );
}

#[test]
fn a_page_deeper_in_the_product_marks_the_tab_as_current_but_not_as_the_page() {
    let html = tabs_html(&map(), "alpha-guide");
    assert!(
        html.contains("fl-tab\" href=\"/alpha/\" aria-current=\"true\""),
        "{html}"
    );
    assert!(
        html.contains("<a href=\"/alpha/guide\" aria-current=\"page\">"),
        "{html}"
    );
}

#[test]
fn a_page_of_no_product_marks_no_tab() {
    let html = tabs_html(&map(), "nowhere");
    assert!(!html.contains("aria-current"), "{html}");
}

#[test]
fn a_standalone_page_is_listed_and_marked_but_it_lights_no_tab_and_has_no_banner() {
    // `beta-blog` stands in the menu of a product that is in beta, and belongs to no product
    let text = MAP.replace(
        "[[product.group.page]]\nid = \"beta-home\"\ntitle = \"Overview\"\nhref = \"/beta\"\n",
        "[[product.group.page]]\nid = \"beta-home\"\ntitle = \"Overview\"\nhref = \"/beta\"\n\n[[product.group.page]]\nid = \"beta-blog\"\ntitle = \"Blog\"\nhref = \"/blog\"\nstandalone = true\n",
    );
    let m = SiteMap::parse(&text).unwrap_or_else(|p| panic!("{p:?}"));
    assert!(m.product_of("beta-blog").is_none(), "a standalone page has no product");
    assert!(m.product_of("beta-home").is_some());
    let tabs = tabs_html(&m, "beta-blog");
    assert!(tabs.contains("<li><a href=\"/blog\" aria-current=\"page\">Blog</a></li>"), "{tabs}");
    assert_eq!(tabs.matches("aria-current=\"true\"").count(), 0, "no tab is lit: {tabs}");
    assert!(!tabs.contains("href=\"/beta\" aria-current"), "{tabs}");
    assert_eq!(banner_html(&m, "beta-blog"), "", "the banner is the one of a product");
    // the orb opens the default flyover, as it does on any page of no product
    let marked = tabs.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
    assert!(marked.is_some_and(|i| i.contains("aria-controls=\"fly-alpha\"")), "{tabs}");
    // the drawer lists it too, marked
    assert!(drawer_html(&m, "beta-blog").contains("<li><a href=\"/blog\" aria-current=\"page\">Blog</a></li>"));
}

#[test]
fn the_first_page_of_a_product_cannot_be_standalone() {
    let text = MAP.replace("href = \"/beta\"\n", "href = \"/beta\"\nstandalone = true\n");
    let problems = SiteMap::parse(&text).unwrap_err();
    assert!(problems.iter().any(|p| p.contains("not standalone")), "{problems:?}");
}

#[test]
fn the_blog_of_the_real_map_is_below_the_faq_and_lights_no_tab() {
    let real = SiteMap::embedded();
    let workspace = real.product("workspace").unwrap();
    let suite: Vec<&str> = workspace.groups[0].pages.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(suite, ["Overview", "Workspace", "Apps", "FAQ", "Blog"]);
    let html = tabs_html(&real, "blog");
    assert!(html.contains("<li><a href=\"/blog\" aria-current=\"page\">Blog</a></li>"), "{html}");
    assert!(html.find(">FAQ</a>").unwrap() < html.find(">Blog</a>").unwrap());
    assert_eq!(html.matches("aria-current=\"true\"").count(), 0, "no pill is lit on the blog: {html}");
    assert!(!html.contains("href=\"/ui/blog"), "{html}");
    assert_eq!(banner_html(&real, "blog"), "");
}

#[test]
fn a_tab_names_the_flyover_it_controls_and_the_flyover_exists() {
    let html = tabs_html(&map(), "alpha-home");
    for id in ["fly-alpha", "fly-beta"] {
        assert!(html.contains(&format!("aria-controls=\"{id}\"")), "{html}");
        assert!(html.contains(&format!("id=\"{id}\"")), "{html}");
    }
    assert_eq!(html.matches("aria-expanded=\"false\"").count(), 2);
}

#[test]
fn the_flyover_lists_the_groups_with_the_names_of_their_pages() {
    let html = tabs_html(&map(), "alpha-home");
    assert!(html.contains("<ul aria-label=\"Start\">"), "{html}");
    assert!(
        html.contains("<li><a href=\"/alpha/guide\">Guide</a></li>"),
        "{html}"
    );
    assert!(html.contains("<ul aria-label=\"Project\">"), "{html}");
    assert!(
        html.contains("<li><a href=\"https://example.org/alpha\">Code</a></li>"),
        "{html}"
    );
}

/// The navigation shows names. A sentence in it needs the owner's word.
#[test]
fn the_flyover_and_the_drawer_hold_names_and_no_sentence() {
    let m = map();
    for html in [tabs_html(&m, "alpha-home"), drawer_html(&m, "alpha-home")] {
        // The only spans are the two labels of a tab.
        let html = html.replace("<span class=\"fl-tab-long\">", "").replace("<span class=\"fl-tab-short\" aria-hidden=\"true\">", "");
        for tag in ["<small", "<span", "<i ", "<b>"] {
            assert!(!html.contains(tag), "{tag} in {html}");
        }
        assert!(!html.contains(". "), "{html}");
    }
}

#[test]
fn a_planned_page_is_in_no_list() {
    let m = map();
    for html in [tabs_html(&m, "alpha-home"), drawer_html(&m, "alpha-home")] {
        assert!(!html.contains("/alpha/later"), "{html}");
        assert!(!html.contains("/gamma"), "{html}");
        assert!(!html.contains("Gamma"), "{html}");
    }
}

#[test]
fn the_drawer_has_the_same_links_as_the_flyovers() {
    let m = map();
    assert_eq!(
        hrefs(&drawer_html(&m, "alpha-home")),
        hrefs(&tabs_html(&m, "alpha-home"))
    );
}

#[test]
fn the_drawer_lists_every_product_with_all_its_pages_expanded() {
    let html = drawer_html(&map(), "beta-home");
    for needle in [
        "Alpha &amp; Co</a>",
        "<a href=\"/alpha/guide\">Guide</a>",
        "Beta</a>",
    ] {
        assert!(html.contains(needle), "{needle} in {html}");
    }
    assert!(!html.contains("<details"), "nothing is collapsed: {html}");
}

#[test]
fn the_drawer_lists_the_groups_and_pages_of_a_product_under_its_name() {
    let html = drawer_html(&map(), "alpha-home");
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle} in {html}"));
    let alpha = at("Alpha &amp; Co</a>");
    let start = at("<ul aria-label=\"Start\">");
    let guide = at("<li><a href=\"/alpha/guide\">Guide</a></li>");
    let project = at("<ul aria-label=\"Project\">");
    let beta = at("Beta</a>");
    assert!(
        alpha < start && start < guide && guide < project && project < beta,
        "{html}"
    );
    assert_eq!(
        html.matches("href=\"/alpha/\"").count(),
        2,
        "the button of the product and its overview in the first group: {html}"
    );
}

/// The two lists come from one function, and a test keeps it so: the groups and the pages are
/// the same, in the same order.
#[test]
fn the_flyovers_and_the_drawer_list_the_same_groups_in_the_same_order() {
    let lists = |html: &str| -> Vec<String> {
        html.split("<ul aria-label=\"")
            .skip(1)
            .map(|rest| rest.split("</ul>").next().unwrap_or("").to_string())
            .collect()
    };
    for m in [map(), SiteMap::embedded()] {
        assert_eq!(
            lists(&drawer_html(&m, "x")),
            lists(&tabs_html(&m, "x")),
            "the drawer and the flyovers differ"
        );
    }
}

#[test]
fn the_drawer_keeps_the_id_the_orb_points_to() {
    let html = drawer_html(&map(), "alpha-home");
    assert!(
        html.starts_with("<aside class=\"mobile-menu\" id=\"site-nav-panel\""),
        "{html}"
    );
    assert!(html.ends_with("</aside>"));
}

#[test]
fn the_current_page_is_marked_in_the_drawer() {
    let html = drawer_html(&map(), "alpha-guide");
    assert!(
        html.contains("<a href=\"/alpha/guide\" aria-current=\"page\">Guide</a>"),
        "{html}"
    );
    assert_eq!(
        html.matches("aria-current").count(),
        2,
        "the page, and the button of its product: {html}"
    );
    assert!(
        html.contains("fl-m-head\" href=\"/alpha/\" aria-current=\"true\""),
        "{html}"
    );
}

#[test]
fn every_product_block_of_the_drawer_has_the_button_of_its_product() {
    let m = map();
    let html = drawer_html(&m, "beta-home");
    for (name, href) in [("Alpha &amp; Co", "/alpha/"), ("Beta", "/beta")] {
        assert!(
            html.contains(&format!(
                "class=\"btn btn-primary fl-tab fl-m-head\" href=\"{href}\""
            )),
            "{name} in {html}"
        );
    }
    assert_eq!(html.matches("data-accent=").count(), 2, "{html}");
    assert!(html.contains("data-accent=\"green\""), "{html}");
}

// ---- the orb ---------------------------------------------------------------------------------

#[test]
fn the_orb_opens_the_flyover_of_the_current_product() {
    let m = map();
    for (page, product) in [("alpha-guide", "alpha"), ("beta-home", "beta")] {
        let html = tabs_html(&m, page);
        assert_eq!(html.matches("data-orb").count(), 1, "{html}");
        let marked = html.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
        assert!(
            marked.is_some_and(|i| i.contains(&format!("aria-controls=\"fly-{product}\""))),
            "{page}: {html}"
        );
    }
}

#[test]
fn on_a_page_of_no_product_the_orb_opens_the_workspace_else_the_first_product() {
    let real = SiteMap::embedded();
    let html = tabs_html(&real, "nowhere");
    let marked = html.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
    assert!(
        marked.is_some_and(|i| i.contains("aria-controls=\"fly-workspace\"")),
        "{html}"
    );
    // a map without a Workspace falls back to the first product
    let html = tabs_html(&map(), "nowhere");
    let marked = html.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
    assert!(
        marked.is_some_and(|i| i.contains("aria-controls=\"fly-alpha\"")),
        "{html}"
    );
}

#[test]
fn text_is_escaped() {
    assert!(tabs_html(&map(), "x").contains("Alpha &amp; Co"));
    assert!(!tabs_html(&map(), "x").contains("Alpha & Co"));
}

// ---- the beta banner -------------------------------------------------------------------------

#[test]
fn a_product_in_beta_gets_the_banner_with_the_words_and_the_button() {
    let html = banner_html(&map(), "beta-home");
    assert!(
        html.contains("<div class=\"container fl-beta-in\">"),
        "the content stands in the container of the strip: {html}"
    );
    assert!(
        html.contains("<span>Product still in Beta:</span> <button type=\"button\" class=\"btn btn-secondary fl-notify\" data-notify=\"beta\">Get notified</button>"),
        "{html}"
    );
    assert!(
        html.contains("role=\"region\" aria-label=\"Beta notice\""),
        "{html}"
    );
}

/// The banner has the words, the sign-up button and the close button. No other text.
#[test]
fn the_banner_holds_no_other_text() {
    let html = banner_html(&map(), "beta-home");
    let text: String = html
        .split(|c| c == '<' || c == '>')
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, t)| t.trim())
        .filter(|t| !t.is_empty() && !t.contains("localStorage"))
        .collect::<Vec<_>>()
        .join("|");
    assert_eq!(
        text, "Product still in Beta:|Get notified|Get notified|&times;",
        "{html}"
    );
}

#[test]
fn without_script_the_sign_up_is_a_link_to_the_sign_up_page() {
    let html = banner_html(&map(), "beta-home");
    assert!(html.contains("<noscript><a class=\"btn btn-secondary fl-notify\" href=\"/notify.html?product=beta\">Get notified</a></noscript>"), "{html}");
}

#[test]
fn the_banner_loads_the_sign_up_script_and_style() {
    let html = banner_html(&map(), "beta-home");
    assert!(
        html.contains("<link rel=\"stylesheet\" href=\"/notify.css\">"),
        "{html}"
    );
    assert!(
        html.contains("<script src=\"/notify.js\" defer></script>"),
        "{html}"
    );
    assert_eq!(
        banner_html(&map(), "alpha-home"),
        "",
        "a page without a banner loads neither"
    );
}

#[test]
fn the_banner_has_a_real_button_named_dismiss() {
    let html = banner_html(&map(), "beta-home");
    assert!(
        html.contains("<button class=\"fl-beta-x\" type=\"button\" aria-label=\"Dismiss\">"),
        "{html}"
    );
    assert!(
        html.contains("<span aria-hidden=\"true\">&times;</span>"),
        "{html}"
    );
}

#[test]
fn the_banner_remembers_the_dismissal_per_product_and_survives_blocked_storage() {
    let html = banner_html(&map(), "beta-home");
    assert!(html.contains("data-beta=\"beta\""), "{html}");
    assert!(
        html.contains("localStorage.getItem(\"azul-beta-beta\")"),
        "{html}"
    );
    assert!(
        html.contains("try{") && html.contains("catch(e){}"),
        "{html}"
    );
}

#[test]
fn a_product_that_is_available_gets_no_banner() {
    assert_eq!(banner_html(&map(), "alpha-home"), "");
    assert_eq!(banner_html(&map(), "alpha-guide"), "");
}

#[test]
fn a_page_of_no_product_gets_no_banner() {
    assert_eq!(banner_html(&map(), "nowhere"), "");
}

#[test]
fn the_flag_in_the_map_switches_the_banner() {
    let off = MAP.replace(
        "status = \"beta\"\nbeta = true",
        "status = \"available\"\nbeta = false",
    );
    let m = SiteMap::parse(&off).unwrap();
    assert_eq!(banner_html(&m, "beta-home"), "");
}

// ---- the real map ----------------------------------------------------------------------------

#[test]
fn the_old_tab_shoulders_are_gone() {
    let m = SiteMap::embedded();
    let all = format!(
        "{}{}",
        tabs_html(&m, "overview"),
        drawer_html(&m, "overview")
    );
    for old in [
        "fl-tab-flare",
        "fl-tab-cove",
        "fl-tab-runout",
        "fl-tab-foot",
        "role=\"menuitem\"",
    ] {
        assert!(!all.contains(old), "{old} is still in the markup");
    }
}

#[test]
fn every_public_page_of_the_real_map_is_in_the_flyovers_and_the_drawer() {
    let m = SiteMap::embedded();
    let tabs = hrefs(&tabs_html(&m, "overview"));
    let drawer = hrefs(&drawer_html(&m, "overview"));
    for product in m.public_products() {
        for page in product.pages().filter(|p| p.is_public()) {
            assert!(
                tabs.contains(&page.href),
                "{} is not in a flyover",
                page.href
            );
            assert!(
                drawer.contains(&page.href),
                "{} is not in the drawer",
                page.href
            );
        }
    }
}

// ---- the short labels of the tabs --------------------------------------------------------------

static FLORA: &str = include_str!("../../templates/flora.css");
static DOCS_PRODUCT: &str = include_str!("../../templates/docs-product.css");
static NAV_JS: &str = include_str!("../../templates/site-nav.js");

/// The text of the rule of `css` that starts with `selector`, up to its closing brace.
fn css_rule<'a>(css: &'a str, selector: &str) -> &'a str {
    let start = css
        .find(&format!("\n{selector} {{"))
        .unwrap_or_else(|| panic!("the stylesheet has no rule `{selector}`"))
        + 1;
    // a rule inside an @media block is indented, and its brace is indented the same
    let indent = &selector[..selector.len() - selector.trim_start().len()];
    let end = css[start..].find(&format!("\n{indent}}}")).expect("the rule is never closed") + start;
    &css[start..end]
}

/// The block of `css` that opens with `head`, up to its closing brace at the start of a line.
fn css_block<'a>(css: &'a str, head: &str) -> &'a str {
    let start = css
        .find(head)
        .unwrap_or_else(|| panic!("the stylesheet has no block `{head}`"));
    let end = css[start..].find("\n}\n").expect("the block is never closed") + start;
    &css[start..end]
}

#[test]
fn every_tab_holds_the_long_and_the_short_label() {
    let html = tabs_html(&map(), "alpha-home");
    assert_eq!(html.matches("class=\"fl-tab-long\"").count(), 2, "{html}");
    assert_eq!(html.matches("class=\"fl-tab-short\"").count(), 2, "{html}");
    assert!(html.contains("<span class=\"fl-tab-long\">Alpha &amp; Co</span><span class=\"fl-tab-short\" aria-hidden=\"true\">Alpha</span>"), "{html}");
    assert!(html.contains("<span class=\"fl-tab-long\">Beta</span><span class=\"fl-tab-short\" aria-hidden=\"true\">Beta</span>"), "{html}");
}

#[test]
fn the_accessible_name_of_a_tab_is_the_long_name() {
    let html = tabs_html(&map(), "alpha-home");
    assert!(html.contains(" aria-label=\"Alpha &amp; Co\" aria-expanded=\"false\""), "{html}");
    assert!(html.contains(" aria-label=\"Beta\" aria-expanded=\"false\""), "{html}");
    assert!(
        !html.contains("fl-tab-long\" aria-hidden"),
        "the long label is not hidden from the reader: {html}"
    );
}

#[test]
fn the_real_tabs_carry_the_short_labels_of_the_site_map() {
    let m = SiteMap::embedded();
    let html = tabs_html(&m, "overview");
    let shorts: Vec<&str> = m.public_products().iter().map(|p| p.short.as_str()).collect();
    assert_eq!(shorts, ["Workspace", "GUI", "Storage", "Sync", "CI", "Pages"]);
    for product in m.public_products() {
        assert!(
            html.contains(&format!(
                "<span class=\"fl-tab-long\">{}</span><span class=\"fl-tab-short\" aria-hidden=\"true\">{}</span>",
                esc(&product.name),
                esc(&product.short)
            )),
            "{}: {html}",
            product.name
        );
    }
}

#[test]
fn the_drawer_has_room_and_shows_the_names_only() {
    let html = drawer_html(&map(), "alpha-home");
    assert!(!html.contains("fl-tab-short") && !html.contains("fl-tab-long"), "{html}");
}

#[test]
fn the_stylesheet_shows_the_long_label_with_room_and_the_short_one_without() {
    assert!(
        css_rule(FLORA, ".fl-tab-short").contains("display: none"),
        "the short label is hidden while the strip has room"
    );
    let narrow = css_block(FLORA, "@media (max-width: 1000px) {");
    assert!(narrow.contains(".nav-links .fl-tab-long { display: none; }"), "{narrow}");
    assert!(narrow.contains(".nav-links .fl-tab-short { display: inline; }"), "{narrow}");
    assert!(!FLORA.contains("container-type"), "no container query: the strip is measured by a media query");
}

#[test]
fn on_a_phone_the_row_of_tabs_stays_in_the_strip_and_scrolls_sideways() {
    let phone = css_block(FLORA, "/* Below 900px the row of tabs stays in the strip");
    assert!(!phone.contains(".navbar .nav-links { display: none; }"), "{phone}");
    let row = css_rule(phone, "    .navbar .nav-links");
    assert!(row.contains("overflow-x: auto"), "{row}");
    assert!(row.contains("min-width: 0"), "{row}");
    assert!(row.contains("scrollbar-width: none"), "no scrollbar: {row}");
    assert!(!row.contains("flex-wrap"), "never a second line: {row}");
    assert!(phone.contains(".navbar .nav-item { flex: 0 0 auto; }"), "{phone}");
    assert!(phone.contains(".more-r") && phone.contains(".more-l"), "the edges fade: {phone}");
    // a tab is a plain link on a phone: its flyover is not shown
    assert!(phone.contains(".fl-fly { display: none; }"), "{phone}");
}

#[test]
fn the_script_brings_the_current_tab_into_view_and_marks_the_hidden_edges() {
    assert!(NAV_JS.contains("more-l") && NAV_JS.contains("more-r"));
    assert!(NAV_JS.contains("scrollLeft"));
    assert!(NAV_JS.contains("matchMedia('(max-width: 900px)')"));
    assert!(
        NAV_JS.contains("if (narrow.matches || open === item) return;"),
        "no flyover opens on a phone, the tab is a plain link"
    );
}

// ---- the entries of the menus: an underline, not a button ---------------------------------------

#[test]
fn an_entry_of_a_menu_has_no_box() {
    for selector in [".fl-fly a,\n.fl-fly a:visited", ".mobile-menu li a"] {
        let entry = css_rule(FLORA, selector);
        for box_part in ["background", "border:", "border-color", "box-shadow"] {
            assert!(!entry.contains(box_part), "{selector} has `{box_part}`: {entry}");
        }
    }
    // the rules that drew the raised box under the pointer are gone
    for old in [
        ".fl-fly a:hover,\n.fl-fly a:focus-visible {\n    background",
        ".mobile-menu li a:hover,\n.mobile-menu li a:focus-visible {\n    background",
    ] {
        assert!(!FLORA.contains(old), "{old}");
    }
}

#[test]
fn the_pointer_the_keyboard_and_a_finger_underline_an_entry_in_the_color_of_the_product() {
    let rest = css_rule(
        FLORA,
        ".fl-fly a,\n.fl-fly a:visited,\n.mobile-menu li a,\n.mobile-menu li a:visited",
    );
    assert!(rest.contains("text-decoration: underline"), "{rest}");
    assert!(rest.contains("text-decoration-color: transparent"), "{rest}");
    assert!(rest.contains("text-decoration-color var(--fl-dur) var(--fl-ease)"), "the line fades in: {rest}");
    let lit = css_rule(
        FLORA,
        ".fl-fly a:focus-visible,\n.fl-fly a:active,\n.mobile-menu li a:focus-visible,\n.mobile-menu li a:active",
    );
    assert!(lit.contains("text-decoration-color: var(--tab-hint"), "{lit}");
    // hover is for a pointer that can hover: no sticky hover after a tap
    let hover = css_block(FLORA, "@media (hover: hover) {\n    .fl-fly a:hover");
    assert!(hover.contains(".mobile-menu li a:hover"), "{hover}");
    assert!(hover.contains("text-decoration-color: var(--tab-hint"), "{hover}");
    // the keyboard sees a ring as well as the line
    let ring = css_rule(FLORA, ".fl-fly a:focus-visible,\n.mobile-menu li a:focus-visible");
    assert!(ring.contains("outline: 2px solid var(--focus-color)"), "{ring}");
}

#[test]
fn the_current_page_keeps_its_line_and_takes_the_color_of_its_product() {
    let current = css_rule(FLORA, ".fl-fly a[aria-current=\"page\"],\n.mobile-menu li a[aria-current=\"page\"]");
    assert!(current.contains("color: var(--tab-hint"), "{current}");
    assert!(current.contains("text-decoration-color: var(--tab-hint"), "{current}");
    for box_part in ["background", "border", "box-shadow"] {
        assert!(!current.contains(box_part), "{current}");
    }
}

#[test]
fn the_contents_of_a_product_page_are_links_with_a_line_not_pills() {
    assert!(!DOCS_PRODUCT.contains("border-radius: 999px"), "the chips are gone");
    assert!(!DOCS_PRODUCT.contains("background: var(--fl-soft)"));
    assert!(DOCS_PRODUCT.contains("text-decoration-color: var(--fl-acc)"));
}

#[test]
fn an_unlinked_page_is_plain_text_in_the_flyover_and_the_drawer() {
    let mut map = map();
    for page in map.products[0].groups.iter_mut().flat_map(|g| g.pages.iter_mut()) {
        if page.id == "alpha-guide" {
            page.linked = false;
        }
    }
    for html in [tabs_html(&map, "alpha-home"), drawer_html(&map, "alpha-home")] {
        assert!(html.contains("<li><span class=\"fl-plain\">Guide</span></li>"), "{html}");
        assert!(!html.contains("/alpha/guide"), "no link and no address: {html}");
        assert!(html.contains("<li><a href=\"/alpha/\" aria-current=\"page\">Overview</a></li>"), "the others stay links: {html}");
    }
}

#[test]
fn the_apps_of_the_workspace_are_in_the_flyover_and_the_drawer_with_erp_in_the_place_of_the_reader() {
    let map = crate::docgen::apps::site_map();
    for html in [tabs_html(&map, "workspace"), drawer_html(&map, "workspace")] {
        // the group Personal lists the four apps in order, as links
        let open = html.find("<ul aria-label=\"Personal\">").expect("the group Personal");
        let personal = &html[open..open + html[open..].find("</ul>").unwrap()];
        let entries: Vec<&str> = personal.split("<li>").skip(1).collect();
        assert_eq!(
            entries,
            [
                "<a href=\"/apps/maps\">Maps</a></li>\n",
                "<a href=\"/apps/news\">News</a></li>\n",
                "<a href=\"/apps/player\">Player</a></li>\n",
                "<a href=\"/apps/erp\">ERP</a></li>\n",
            ],
            "{personal}"
        );
        assert!(!html.contains("Reader") && !html.contains("/apps/reader"), "the Reader is in no menu");
        // the presentation app has the name of the app
        assert!(html.contains("<li><a href=\"/apps/present\">Present</a></li>"), "{html}");
        assert!(!html.contains(">Show<"), "{html}");
    }
}
