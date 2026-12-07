use super::*;

fn map() -> SiteMap {
    SiteMap::embedded()
}

fn page(product: &str) -> String {
    let m = map();
    let data = embedded()
        .into_iter()
        .find(|d| d.product == product)
        .unwrap();
    page_html(m.product(product).unwrap(), &data.features)
}

fn feature(name: &str, text: &str) -> Feature {
    Feature {
        name: name.to_string(),
        text: text.to_string(),
        status: None,
        image: None,
        code: None,
        ..Feature::default()
    }
}

#[test]
fn the_data_of_the_pages_is_valid() {
    let problems = parse(EMBEDDED).err().unwrap_or_default();
    assert!(problems.is_empty(), "doc/product_pages.toml: {problems:#?}");
}

#[test]
fn the_unshipped_products_get_a_page_at_the_address_of_the_site_map() {
    let paths: Vec<String> = pages(&map()).into_iter().map(|(path, _)| path).collect();
    assert_eq!(paths, ["ci", "storage", "sdk"]);
}

#[test]
fn a_feature_is_a_name_one_sentence_and_a_label_of_its_own() {
    let html = page("ci");
    let data = embedded()
        .into_iter()
        .find(|d| d.product == "ci")
        .unwrap();
    assert!(data.features.len() >= 7, "the page has its blocks");
    for f in &data.features {
        let flag = f
            .flag
            .as_ref()
            .map(|x| format!(" <span class=\"pf-flag\">{}</span>", esc(x)))
            .unwrap_or_default();
        assert!(
            html.contains(&format!(
                "<h2>{}{flag}</h2>\n<p>{}</p>",
                esc(&f.name),
                esc(&f.text)
            )),
            "{}",
            f.name
        );
    }
    assert_eq!(
        html.matches("<span class=\"pf-status\">Status: planned</span>")
            .count(),
        data.features.len()
    );
}

#[test]
fn the_label_is_a_separate_small_element_that_a_feature_can_lose() {
    let mut f = feature("A", "One sentence.");
    assert!(!feature_blocks_html(&[f.clone()]).contains("pf-status"));
    f.status = Some("planned".into());
    assert!(feature_blocks_html(&[f]).contains("<span class=\"pf-status\">Status: planned</span>"));
}

/// A page holds a title and its features. No subtitle, no summary, no section of its own.
#[test]
fn a_page_has_a_title_and_the_features_and_nothing_else() {
    let html = page("ci");
    let blocks = embedded()
        .into_iter()
        .find(|d| d.product == "ci")
        .unwrap()
        .features
        .len();
    assert_eq!(html.matches("<h1 ").count(), 1);
    assert!(html.contains("<h1 id=\"hero-heading\">WASM CI</h1>"));
    for extra in [
        "hero-subtitle",
        "hero-badge",
        "What it is",
        "Who it is for",
        "Where it stands",
        "roadmap",
        "Roadmap",
    ] {
        assert!(!html.contains(extra), "{extra}");
    }
    assert_eq!(
        html.matches("<h2>").count(),
        blocks,
        "each feature is a heading, nothing else is"
    );
}

#[test]
fn a_page_without_features_shows_the_title_only() {
    let html = page("storage");
    assert!(html.contains("<h1 id=\"hero-heading\">Storage Server</h1>"));
    assert!(!html.contains("pf-section"));
}

#[test]
fn a_feature_may_carry_a_picture_and_code() {
    let mut f = feature("With extras", "Shows a picture and code.");
    f.image = Some(Image {
        src: "/shots/a.webp".into(),
        alt: "The window".into(),
        width: 640,
        height: 400,
    });
    f.code = Some("<pre><code>let a = 1;</code></pre>".into());
    let html = feature_blocks_html(&[f]);
    assert!(html.contains("<img src=\"/shots/a.webp\" alt=\"The window\" width=\"640\" height=\"400\" loading=\"lazy\">"), "{html}");
    assert!(
        html.contains("<pre><code>let a = 1;</code></pre>"),
        "{html}"
    );
}

#[test]
fn a_page_wears_the_color_of_its_product() {
    let m = map();
    for id in ["ci", "storage", "sdk"] {
        let accent = &m.product(id).unwrap().accent;
        assert!(
            page(id).starts_with(&format!(
                "<!DOCTYPE html>\n<html lang=\"en\" data-accent=\"{accent}\">"
            )),
            "{id}"
        );
    }
}

#[test]
fn a_page_has_the_navigation_once_the_beta_banner_and_the_title() {
    for id in ["ci", "storage", "sdk"] {
        let html = page(id);
        assert_eq!(html.matches("<ul class=\"nav-links\">").count(), 1, "{id}");
        assert_eq!(
            html.matches("fl-tab\"").count(),
            map().public_products().len(),
            "{id}"
        );
        assert!(
            html.contains("aria-current=\"page\" aria-expanded"),
            "{id}: the tab of the product is not lit"
        );
        assert!(html.contains("<span>Product still in Beta:</span>"), "{id}");
        assert_eq!(html.matches("<main ").count(), 1);
    }
}

#[test]
fn the_title_is_the_name_of_the_product() {
    assert!(page("ci").contains("<title>WASM CI - Azlin</title>"));
}

#[test]
fn text_is_escaped() {
    let html = feature_blocks_html(&[feature("A & B", "x < y.")]);
    assert!(
        html.contains("<h2>A &amp; B</h2>") && html.contains("x &lt; y."),
        "{html}"
    );
}

// ---- the checks of the data ------------------------------------------------------------------

fn broken(extra: &str) -> Vec<String> {
    parse(&format!("[[page]]\nproduct = \"ci\"\n{extra}"))
        .err()
        .unwrap_or_default()
}

#[test]
fn a_feature_is_one_or_two_short_sentences() {
    let two = "[[page.feature]]\nname = \"A\"\ntext = \"One. Two.\"\n";
    assert!(broken(two).is_empty(), "{:?}", broken(two));
    let three = "[[page.feature]]\nname = \"A\"\ntext = \"One. Two. Three.\"\n";
    assert!(broken(three).iter().any(|p| p.contains("two sentences")));
    let long = format!(
        "[[page.feature]]\nname = \"A\"\ntext = \"{}.\"\n",
        "word ".repeat(41).trim()
    );
    assert!(broken(&long).iter().any(|p| p.contains("40 words")));
}

/// WASM CI deploys through AzDrive, so its page has a button to the page of that app.
#[test]
fn the_ci_page_leads_to_the_azdrive_page() {
    let written = pages(&map());
    let (_, html) = written.iter().find(|(p, _)| p == "ci").expect("the page of WASM CI");
    assert!(
        html.contains("<a class=\"btn btn-primary\" href=\"/apps/azdrive\">Download AzDrive</a>"),
        "{html}"
    );
}

// ---- a hidden product -------------------------------------------------------------------------

/// A product whose pages are all planned is hidden. ShareDot Pages is built and hidden until link
/// sharing works. It has no tab, no flyover, no drawer entry, no page, no entry in the sitemap or
/// the search, and no line in the sign-up form.
#[test]
fn a_hidden_product_leaves_no_trace_in_the_generated_site() {
    let map = crate::docgen::site_map::SiteMap::embedded();
    let hidden = map.product("pages").expect("ShareDot Pages is in the site map");
    assert!(!hidden.is_public() && hidden.pages().all(|p| !p.is_public()));
    let nav = crate::docgen::azlin_nav("workspace");
    let tabs = crate::docgen::site_nav::tabs_html(&map, "workspace");
    let drawer = crate::docgen::site_nav::drawer_html(&map, "workspace");
    for html in [&nav, &tabs, &drawer] {
        for trace in ["ShareDot", "fly-pages", "href=\"/pages\""] {
            assert!(!html.contains(trace), "{trace}");
        }
    }
    assert!(!map.sitemap_xml(&[]).contains("/pages"));
    assert!(!map.search_json().contains("ShareDot"));
    assert!(pages(&map).iter().all(|(p, h)| p != "pages" && !h.contains("ShareDot")));
    let form = crate::docgen::notify::form_html(
        crate::docgen::notify::Placement::Page,
        &crate::docgen::notify::Config::embedded(),
        &map,
    );
    assert!(!form.contains("value=\"pages\"") && !form.contains("ShareDot"));
}

/// One line flips it: delete `planned = true` of its page. Then it shows everywhere.
#[test]
fn deleting_one_line_shows_the_product_everywhere() {
    let text = include_str!("../../site_map.toml");
    let shown_text = text.replace("href = \"/pages\"\nplanned = true", "href = \"/pages\"");
    assert_ne!(text, shown_text, "the flag is where this test looks for it");
    let shown = crate::docgen::site_map::SiteMap::parse(&shown_text).expect("the map is valid");
    assert!(shown.product("pages").unwrap().is_public());
    let tabs = crate::docgen::site_nav::tabs_html(&shown, "workspace");
    assert!(tabs.contains(">ShareDot Pages</a>") && tabs.contains("id=\"fly-pages\""), "{tabs}");
    assert!(tabs.contains("data-accent=\"black\""));
    assert!(crate::docgen::site_nav::drawer_html(&shown, "workspace").contains(">ShareDot Pages</a>"));
    assert!(shown.sitemap_xml(&[]).contains("/pages"));
    assert!(shown.search_json().contains("ShareDot Pages"));
    let written = pages(&shown);
    let (_, html) = written.iter().find(|(p, _)| p == "pages").expect("the page is written");
    assert!(html.contains("<h1 id=\"hero-heading\">ShareDot Pages</h1>"));
    assert!(html.contains("data-accent=\"black\"") && html.contains("Status: planned"));
    let form = crate::docgen::notify::form_html(
        crate::docgen::notify::Placement::Page,
        &crate::docgen::notify::Config::embedded(),
        &shown,
    );
    assert!(form.contains("<option value=\"pages\">ShareDot Pages</option>"), "{form}");
}

/// The page of the hidden product is complete: a block for each feature, all of them planned.
#[test]
fn the_hidden_page_has_its_blocks() {
    let page = embedded().into_iter().find(|d| d.product == "pages").expect("the page of ShareDot Pages");
    assert!(page.features.len() >= 6);
    assert!(page.features.iter().all(|f| f.status.as_deref() == Some("planned")));
}

#[test]
fn a_page_names_a_product_of_the_site_map() {
    let problems = parse("[[page]]\nproduct = \"nowhere\"\n").unwrap_err();
    assert!(
        problems.iter().any(|p| p.contains("does not have")),
        "{problems:?}"
    );
}

#[test]
fn a_status_must_be_known() {
    let odd = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nstatus = \"soon\"\n";
    assert!(broken(odd).iter().any(|p| p.contains("status `soon`")));
}

#[test]
fn a_picture_needs_a_description_and_a_size() {
    let odd = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\n[page.feature.image]\nsrc = \"/a.webp\"\nalt = \"\"\nwidth = 0\nheight = 1\n";
    assert!(broken(odd)
        .iter()
        .any(|p| p.contains("needs a description and a size")));
}

#[test]
fn an_unknown_key_is_refused() {
    let odd = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nflavour = \"x\"\n";
    assert!(broken(odd).iter().any(|p| p.contains("not readable")));
}

/// The text is public. These are the kinds of words that belong to private planning notes.
#[test]
fn the_text_names_no_price_no_security_design_and_no_internal_name() {
    let mut text = String::new();
    for data in embedded() {
        for f in &data.features {
            text.push_str(&format!("{} {} ", f.name, f.text));
        }
    }
    let text = text.to_lowercase();
    let words: std::collections::BTreeSet<&str> = text
        .split(|c: char| !c.is_alphanumeric() && c != '/')
        .filter(|w| !w.is_empty())
        .collect();
    for word in [
        "price",
        "prices",
        "pricing",
        "euro",
        "eur",
        "raft",
        "quic",
        "wireguard",
        "azlin/1",
        "azlinfs",
        "libazlinfs",
        "sev",
        "snp",
        "gbit",
        "terabyte",
        "tb",
        "wasmer",
    ] {
        assert!(!words.contains(word), "the public text contains `{word}`");
    }
    for phrase in ["$", "€", "per month", "zero-knowledge"] {
        assert!(
            !text.contains(phrase),
            "the public text contains `{phrase}`"
        );
    }
}

// ---- items, a flag and buttons ----------------------------------------------------------------

#[test]
fn a_block_may_list_items_under_its_text_and_carry_a_flag_beside_its_heading() {
    let mut f = feature("Prices", "One short sentence.");
    f.flag = Some("Preliminary".into());
    f.items = vec!["First tier: a line".into(), "Second tier: a line".into()];
    f.status = Some("planned".into());
    let html = feature_blocks_html(&[f]);
    assert!(html.contains("<h2>Prices <span class=\"pf-flag\">Preliminary</span></h2>"), "{html}");
    assert!(
        html.contains("<ul class=\"pf-items\">\n<li>First tier: a line</li>\n<li>Second tier: a line</li>\n</ul>"),
        "{html}"
    );
    let at = |n: &str| html.find(n).unwrap();
    assert!(at("<p>One short sentence.</p>") < at("pf-items") && at("pf-items") < at("pf-status"), "{html}");
    assert!(!feature_blocks_html(&[feature("A", "B.")]).contains("pf-items"));
}

#[test]
fn items_and_the_flag_are_checked() {
    let nine = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nitems = [\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\",\"i\"]\n";
    assert!(broken(nine).iter().any(|p| p.contains("at most 8 items")), "{:?}", broken(nine));
    let long = format!(
        "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nitems = [\"{}\"]\n",
        "word ".repeat(15).trim()
    );
    assert!(broken(&long).iter().any(|p| p.contains("at most 14 words")), "{:?}", broken(&long));
    let flag = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nflag = \"far too many words\"\n";
    assert!(broken(flag).iter().any(|p| p.contains("one or two words")));
    let fine = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nflag = \"Preliminary\"\nitems = [\"a line\", \"another line\"]\n";
    assert!(broken(fine).is_empty(), "{:?}", broken(fine));
}

#[test]
fn the_buttons_stand_under_the_title_the_first_is_primary_and_they_are_checked() {
    let m = map();
    let product = m.product("storage").unwrap();
    let buttons = vec![
        Button { label: "Download ISO".into(), href: "/storage/iso".into() },
        Button { label: "Download AzCtl".into(), href: "https://example.org/azctl".into() },
    ];
    let html = page_html_with(product, &[], &buttons);
    assert!(
        html.contains("<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/storage/iso\">Download ISO</a><a class=\"btn btn-secondary\" href=\"https://example.org/azctl\">Download AzCtl</a></p>"),
        "{html}"
    );
    assert!(html.find("hero-heading").unwrap() < html.find("app-actions").unwrap());
    assert!(!page_html(product, &[]).contains("app-actions"));
    let four = "[[page.button]]\nlabel = \"A\"\nhref = \"/a\"\n".repeat(4);
    assert!(broken(&four).iter().any(|p| p.contains("at most 3 buttons")));
    let bad = "[[page.button]]\nlabel = \"A\"\nhref = \"a\"\n";
    assert!(broken(bad).iter().any(|p| p.contains("must go to a path")));
    let empty = "[[page.button]]\nlabel = \"\"\nhref = \"/a\"\n";
    assert!(broken(empty).iter().any(|p| p.contains("one to four words")));
}
