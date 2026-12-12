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
    page_html_with_hero_media(
        m.product(product).unwrap(),
        data.intro.as_deref(),
        &data.features,
        &data.buttons,
        data.hero_title.as_deref(),
        &data.hero_terminal,
        data.hero_diagram.as_deref(),
        headline_of(product).as_deref(),
    )
}

fn data_of(product: &str) -> PageData {
    embedded().into_iter().find(|d| d.product == product).unwrap_or_else(|| panic!("{product}"))
}

/// The page as `pages` writes it.
fn written(product: &str) -> String {
    let map = map();
    let all = pages(&map);
    all.iter().find(|(p, _)| p == product).unwrap_or_else(|| panic!("{product}")).1.clone()
}

fn feature(name: &str, text: &str) -> Feature {
    Feature {
        name: name.to_string(),
        text: text.to_string(),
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
    // ShareDot Pages is public since 2026-12-07, so its page is written with the others.
    assert_eq!(paths, ["ci", "storage", "sdk", "pages"]);
}

#[test]
fn every_ci_feature_is_a_two_column_terminal_section_with_no_planned_label() {
    let html = page("ci");
    let data = data_of("ci");
    assert!(data.features.len() >= 5, "the page has its blocks");
    assert!(
        data.features[0].name.contains("all machines at once") && data.features[0].text.contains("one plain build script"),
        "running one script on all machines at once is the lead feature on /ci"
    );
    assert!(
        data.features.iter().any(|f| f.name.contains("AzWorkspace") && f.text.contains("secrets")),
        "the secrets of the runner groups, set in AzWorkspace, are covered"
    );
    assert!(
        data.features.iter().any(|f| f.text.contains("Coding agents") && f.text.contains("encrypted memory")),
        "agents that build without tokens, and cloud jobs in encrypted memory, are covered"
    );
    for f in &data.features {
        // every block is a terminal section, but the one that says how Azlin CI and AzDrive belong together
        assert!(
            is_pair(f) && !f.terminal.is_empty() || f.name == "Integrated with AzDrive" && f.terminal.is_empty(),
            "{}: every /ci block is a 2-column terminal section",
            f.name
        );
        let flag = f
            .flag
            .as_ref()
            .map(|x| format!(" <span class=\"pf-flag\">{}</span>", esc(x)))
            .unwrap_or_default();
        assert!(html.contains(&format!("<h2 class=\"feature-title\">{}{flag}</h2>", esc(&f.name))), "{}", f.name);
        assert!(html.contains(&format!("<p>{}</p>", esc(&f.text))), "{}", f.name);
    }
    assert!(!html.contains("pf-status") && !html.contains("Status: planned"), "no planned label on /ci");
    assert!(!html.contains("pf-section") && !html.contains("pf-list"), "no boxed card grid on /ci");
    assert!(!html.contains("The deploy runs through AzDrive"), "legacy deploy blurb removed");
}
#[test]
fn a_feature_has_no_planned_label_and_the_stylesheet_has_no_rule_for_one() {
    let html = feature_blocks_html(&[feature("A", "One sentence.")]);
    assert!(!html.contains("pf-status") && !html.contains("Status:"), "{html}");
    assert!(!include_str!("../../templates/flora.css").contains(".pf-status"), "the rule of the label is gone");
}

/// A page holds a title, the sentences that say what the product is, and its features. No summary,
/// no section of its own.
#[test]
fn a_page_has_a_title_its_intro_under_it_and_the_features_and_nothing_else() {
    let html = page("ci");
    let data = data_of("ci");
    assert_eq!(html.matches("<h1 ").count(), 1);
    assert!(html.contains("<h1 id=\"hero-heading\">Run your own CI, on your own devices</h1>"));
    assert_eq!(html.matches("hero-subtitle").count(), 1, "the intro is the one subtitle");
    for extra in [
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
        html.matches("<h2>").count() + html.matches("<h2 class=\"feature-title\">").count(),
        data.features.len(),
        "each feature is a heading, nothing else is"
    );
}
#[test]
fn a_page_without_features_shows_the_title_only() {
    let html = page("storage");
    assert!(html.contains("<h1 id=\"hero-heading\">Run your own datacenter. Or rent ours.</h1>"));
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
    let html = feature_sections_html(&[f], "Features");
    assert!(html.contains("<img class=\"pf-shot\" src=\"/shots/a.webp\" alt=\"The window\" width=\"640\" height=\"400\" loading=\"lazy\">"), "{html}");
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
        // the page names its accent, then its band tile (the tile has its own test)
        assert!(
            page(id).starts_with(&format!(
                "<!DOCTYPE html>\n<html lang=\"en\" data-accent=\"{accent}\" data-tile=\""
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
            html.contains("aria-current=\"page\" aria-label=\""),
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

/// The main button of WASM CI is its command line tool. AzDrive is one sentence and one block further
/// down the page, never the main action.
#[test]
fn the_ci_page_leads_to_the_page_of_the_azci_tool_and_azdrive_is_a_block_further_down() {
    let written = pages(&map());
    let (_, html) = written.iter().find(|(p, _)| p == "ci").expect("the page of WASM CI");
    assert!(
        html.contains("<a class=\"btn btn-primary\" href=\"/ci/ctl\">Download Azlin CI</a>"),
        "{html}"
    );
    let hero = hero_of(html);
    assert!(
        !hero.contains("Download AzDrive") && !hero.contains("href=\"/apps/drive\""),
        "AzDrive is no button of this page"
    );
    let top = html.find(hero).expect("the hero") + hero.len();
    let block = html.find("Integrated with AzDrive").expect("the block that says how Azlin CI and AzDrive belong together");
    assert!(top < block, "the block is below the top of the page");
    assert_eq!(html.matches("Azlin CI is integrated with AzDrive").count(), 1, "one sentence says it");
}

/// The label of a button names the program, never a system: the choice of the system is on the page
/// of the tool.
#[test]
fn no_button_of_a_product_page_names_a_system() {
    for data in embedded() {
        for button in &data.buttons {
            assert!(
                !button.label.contains(" for ") && button.label.starts_with("Download "),
                "{}: `{}` is `Download <name>`",
                data.product,
                button.label
            );
        }
    }
}

// ---- ShareDot Pages: a public product, planned like WASM CI --------------------------------------
//
// Until 2026-12-07 ShareDot Pages was hidden, and the tests of this part checked that it left no
// trace. The owner made it public, the same as WASM CI. The rule these tests pin changed on
// purpose: they now say what is true. The mechanism that hides a product whose pages are all
// planned is still there, and is still tested.

/// The text of the site map with the line `planned = true` back on the page of ShareDot Pages.
fn map_with_pages_hidden() -> crate::docgen::site_map::SiteMap {
    let text = include_str!("../../site_map.toml");
    // the overview and the page of its tool: a product is hidden when all its pages are planned
    let hidden_text = text
        .replace("href = \"/pages\"\n", "href = \"/pages\"\nplanned = true\n")
        .replace("href = \"/pages/proxy\"\n", "href = \"/pages/proxy\"\nplanned = true\n");
    assert_ne!(text, hidden_text, "the page of ShareDot Pages is where this test looks for it");
    crate::docgen::site_map::SiteMap::parse(&hidden_text).expect("the map is valid")
}

#[test]
fn sharedot_pages_is_a_public_product_with_the_treatment_of_wasm_ci() {
    let map = crate::docgen::site_map::SiteMap::embedded();
    let pages_product = map.product("pages").expect("ShareDot Pages is in the site map");
    let ci = map.product("ci").expect("WASM CI is in the site map");
    assert!(pages_product.is_public() && pages_product.pages().all(|p| p.is_public()));
    assert_eq!(
        (pages_product.status.as_str(), pages_product.beta),
        (ci.status.as_str(), ci.beta),
        "the same status and the same beta bar as WASM CI"
    );
    assert_eq!(pages_product.accent, "black");
    assert_eq!(
        map.public_products().last().map(|p| p.id.as_str()),
        Some("pages"),
        "its tab comes after WASM CI"
    );
}

#[test]
fn sharedot_pages_shows_in_the_strip_the_flyover_the_drawer_the_sitemap_and_the_search() {
    let map = crate::docgen::site_map::SiteMap::embedded();
    let tabs = crate::docgen::site_nav::tabs_html(&map, "workspace");
    assert!(tabs.contains(">ShareDot Pages</span>") && tabs.contains("id=\"fly-pages\""), "{tabs}");
    assert!(tabs.contains("data-accent=\"black\""), "{tabs}");
    assert!(
        tabs.find(">WASM CI</span>").unwrap() < tabs.find(">ShareDot Pages</span>").unwrap(),
        "the tab comes after WASM CI"
    );
    let drawer = crate::docgen::site_nav::drawer_html(&map, "workspace");
    assert!(drawer.contains(">ShareDot Pages</a>") && drawer.contains("href=\"/pages\""), "{drawer}");
    // The front page and every other page carry the same strip and drawer.
    let front = crate::docgen::azlin_nav("workspace");
    assert!(front.contains(">ShareDot Pages</a>") && front.contains("id=\"fly-pages\""));
    assert!(map.sitemap_xml(&[]).contains("/pages"));
    assert!(map.search_json().contains("ShareDot Pages"));
}

#[test]
fn the_page_of_sharedot_pages_is_written_in_black_with_the_beta_bar_and_no_planned_label() {
    let map = crate::docgen::site_map::SiteMap::embedded();
    let written = pages(&map);
    let (_, html) = written.iter().find(|(p, _)| p == "pages").expect("the page is written");
    assert!(html.contains("<h1 id=\"hero-heading\">Discover the true meaning of serverless</h1>"));
    assert!(html.contains("<title>ShareDot Pages - Azlin</title>"), "the title keeps the name of the product");
    assert!(html.contains("data-accent=\"black\""));
    // The beta bar of WASM CI: the words, and the button of the sign-up with the id of the product.
    assert!(html.contains("<span>Product still in Beta:</span>"), "{html}");
    assert!(html.contains("data-notify=\"pages\">Get notified</button>"), "{html}");
    assert!(html.contains("data-beta=\"pages\""), "{html}");
    assert!(!html.contains("Status: planned") && !html.contains("pf-status"), "no planned label; the beta bar covers status");
    assert!(!html.contains("pf-section") && !html.contains("pf-list"), "no boxed card grid on /pages");
    // The whole orb takes the color of the product: its disc is the black of the tokens.
    let tones = crate::docgen::orb::tones(include_str!("../../templates/flora.css"), "black").unwrap();
    assert!(html.contains(&format!("stop-color=\"{}\"", tones.hi)), "the disc of the orb is black");
}
#[test]
fn the_sign_up_takes_sharedot_pages() {
    let map = crate::docgen::site_map::SiteMap::embedded();
    let form = crate::docgen::notify::form_html(
        crate::docgen::notify::Placement::Page,
        &crate::docgen::notify::Config::embedded(),
        &map,
    );
    assert!(form.contains("<option value=\"pages\">ShareDot Pages</option>"), "{form}");
    assert!(crate::docgen::notify::is_known_product(&map, "pages"));
    // The Worker has the id too: its list is the site map (the test in notify_test.rs).
    let worker = include_str!("../../workers/notify/wrangler.toml");
    let line = worker.lines().find(|l| l.starts_with("PRODUCTS")).unwrap();
    assert!(line.split('"').nth(1).unwrap().split(',').any(|id| id == "pages"), "{line}");
}

/// ShareDot Pages has its mesh in the hero band. The one feature below it carries the real
/// Workspace Pages phone and desktop screenshots, with no planned label or boxed card grid.
#[test]
fn sharedot_pages_has_its_diagram_in_the_hero_and_device_screenshots_in_the_first_section() {
    let page = data_of("pages");
    // The owner took three blocks away (2026-12-10: "less is more for now"): one block is left, and nothing stands in their place.
    let names: Vec<&str> = page.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Publish a folder, roll back anytime"]);
    assert!(is_pair(&page.features[0]), "the first feature has its two screenshots");
    let pair = page.features[0].image_pair.as_ref().expect("the phone and desktop screenshots");
    assert!(pair.mobile.src.ends_with("workspace-pages-mobile.webp"));
    assert!(pair.desktop.src.ends_with("workspace-pages-desktop.webp"));
    let html = written("pages");
    for gone in ["Encrypted links or your own domain", "Previews, passwords, and team access", "Interactive apps with private API keys"] {
        assert!(!html.contains(gone), "`{gone}` is off the page");
    }
    assert_eq!(html.matches("<section class=\"feature-section\"").count(), page.features.len());
    assert_eq!(html.matches("class=\"app-feature-shots app-feature-shots-pair\"").count(), 1, "{html}");
    assert!(html.contains(&pair.mobile.src) && html.contains(&pair.desktop.src), "{html}");
    let hero = hero_of(&html);
    assert!(hero.contains("class=\"pf-media-diagram\"") && !hero.contains("HERO_PICTURE"), "{hero}");
    assert!(!html.contains("pf-section") && !html.contains("pf-list"), "no boxed card grid: {html}");
}
/// The mechanism stays: a product whose pages are all planned is hidden. One line on the page of
/// ShareDot Pages hides it again. It then has no tab, no flyover, no drawer entry, no page, no
/// entry in the sitemap or the search, and no line in the sign-up form.
#[test]
fn one_line_on_its_page_hides_a_product_everywhere_again() {
    let hidden_map = map_with_pages_hidden();
    let hidden = hidden_map.product("pages").expect("ShareDot Pages is in the site map");
    assert!(!hidden.is_public() && hidden.pages().all(|p| !p.is_public()));
    let tabs = crate::docgen::site_nav::tabs_html(&hidden_map, "workspace");
    let drawer = crate::docgen::site_nav::drawer_html(&hidden_map, "workspace");
    for html in [&tabs, &drawer] {
        for trace in ["ShareDot", "fly-pages", "href=\"/pages\""] {
            assert!(!html.contains(trace), "{trace}");
        }
    }
    assert!(!hidden_map.sitemap_xml(&[]).contains("/pages"));
    assert!(!hidden_map.search_json().contains("ShareDot"));
    // The strip of a page comes from the embedded map, so only the files that are written are checked.
    assert!(pages(&hidden_map).iter().all(|(p, _)| p != "pages"), "its page is not written");
    let form = crate::docgen::notify::form_html(
        crate::docgen::notify::Placement::Page,
        &crate::docgen::notify::Config::embedded(),
        &hidden_map,
    );
    assert!(!form.contains("value=\"pages\"") && !form.contains("ShareDot"));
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
fn a_status_key_is_refused_with_a_message_that_says_what_to_do() {
    for status in ["planned", "soon"] {
        let odd = format!("[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nstatus = \"{status}\"\n");
        let problems = broken(&odd);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("`A` has a `status` key") && problems[0].contains("no \"planned\" label") && problems[0].contains("Remove the line"),
            "{problems:?}"
        );
    }
    // The key is refused whichever page and feature carries it, and the others are not touched.
    let two = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\n[[page.feature]]\nname = \"B\"\ntext = \"Two.\"\nstatus = \"planned\"\n";
    let problems = broken(two);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`B` has a `status` key") && problems[0].contains("page of `ci`"), "{problems:?}");
}

#[test]
fn a_headline_key_in_a_page_is_refused_because_the_headlines_have_a_file() {
    let problems = broken("headline = \"Run it\"\n");
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("doc/page_headlines.toml"), "{problems:?}");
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
    let html = feature_blocks_html(&[f]);
    assert!(html.contains("<h2>Prices <span class=\"pf-flag\">Preliminary</span></h2>"), "{html}");
    assert!(
        html.contains("<ul class=\"pf-items\">\n<li>First tier: a line</li>\n<li>Second tier: a line</li>\n</ul>"),
        "{html}"
    );
    let at = |n: &str| html.find(n).unwrap();
    assert!(at("<p>One short sentence.</p>") < at("pf-items"), "{html}");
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

// ---- two columns: the words on one side, the picture or the code on the other ------------------

fn picture() -> Image {
    Image {
        src: "/shots/a.webp".into(),
        alt: "The window".into(),
        width: 640,
        height: 400,
    }
}

fn at(html: &str, needle: &str) -> usize {
    html.find(needle).unwrap_or_else(|| panic!("`{needle}` is not in\n{html}"))
}

#[test]
fn a_block_with_a_picture_is_a_section_of_the_example_kind_with_the_picture_in_the_second_column() {
    let mut f = feature("Images", "Every server boots the same image.");
    f.image = Some(picture());
    let html = feature_sections_html(&[f], "Features");
    assert!(html.starts_with("<section class=\"feature-section\" aria-label=\"Images\">\n<div class=\"container\">\n<div class=\"ui-example-grid pf-image-only\">"), "{html}");
    assert!(!html.contains("<li") && !html.contains("pf-list"), "no card of a list: {html}");
    // The words are in the first column, the picture in the second.
    let intro = at(&html, "<div class=\"feature-intro\">");
    let image = at(&html, "<div class=\"feature-image\">");
    assert!(intro < at(&html, "<h2 class=\"feature-title\">Images</h2>") && at(&html, "<h2 class=\"feature-title\">Images</h2>") < image, "{html}");
    assert!(!html.contains("pf-status"), "no label: {html}");
    assert!(html.contains("<div class=\"feature-image\">\n<div class=\"screenshot-wrapper\">\n<img class=\"pf-shot\" src=\"/shots/a.webp\" alt=\"The window\" width=\"640\" height=\"400\" loading=\"lazy\">\n</div>\n</div>"), "{html}");
    assert!(!html.contains("feature-code"), "{html}");
}

#[test]
fn a_block_with_code_puts_the_code_in_the_second_column_and_the_picture_under_the_words() {
    let mut f = feature("Restore", "Bring a file back.");
    f.code = Some("<pre>let a = 1;</pre>".into());
    let html = feature_sections_html(&[f.clone()], "Features");
    assert!(html.contains("<div class=\"ui-example-grid\">"), "the code is the second column, as on /ui: {html}");
    assert!(html.contains("<div class=\"feature-code\">\n<pre>let a = 1;</pre>\n</div>"), "{html}");
    assert!(!html.contains("pf-image-only") && !html.contains("feature-image"), "no slot for a picture that is not there: {html}");
    // With both, the picture stands under the words and the code beside them, as on /ui.
    f.image = Some(picture());
    let html = feature_sections_html(&[f], "Features");
    assert!(html.contains("<div class=\"ui-example-grid\">") && !html.contains("pf-image-only"), "{html}");
    assert!(at(&html, "feature-intro") < at(&html, "feature-image") && at(&html, "feature-image") < at(&html, "feature-code"), "{html}");
}

#[test]
fn mixed_pages_render_plain_blocks_as_editorial_feature_sections_without_boxed_cards() {
    let mut with_code = feature("Code", "Words.");
    with_code.code = Some("<pre></pre>".into());
    let html = feature_sections_html(
        &[feature("One", "A."), feature("Two", "B."), with_code, feature("Three", "C.")],
        "Features",
    );
    assert!(!html.contains("pf-section") && !html.contains("pf-list"), "mixed pages never mix boxed cards with editorial rows: {html}");
    assert_eq!(html.matches("<section class=\"feature-section\"").count(), 4, "{html}");
    assert_eq!(html.matches("<div class=\"ui-example-grid\">").count(), 1, "{html}");
    let (one, two, code, three) = (
        at(&html, "<h2 class=\"feature-title\">One</h2>"),
        at(&html, "<h2 class=\"feature-title\">Two</h2>"),
        at(&html, "<h2 class=\"feature-title\">Code</h2>"),
        at(&html, "<h2 class=\"feature-title\">Three</h2>"),
    );
    assert!(one < two && two < code && code < three, "the order of the data is kept: {html}");
}

#[test]
fn no_card_of_the_old_two_column_kind_is_left() {
    let flora = include_str!("../../templates/flora.css");
    assert!(!flora.contains(".pf-pair"), "the card variant of the two-column blocks is gone");
    let mut f = feature("Picture", "Words.");
    f.image = Some(picture());
    assert!(!feature_sections_html(&[f], "Features").contains("pf-pair"));
}

#[test]
fn a_block_without_a_picture_and_code_stays_one_plain_block() {
    let mut f = feature("Plain", "Only words.");
    f.items = vec!["One line".into()];
    let html = feature_blocks_html(&[f]);
    assert_eq!(
        html,
        "<li class=\"pf\">\n<h2>Plain</h2>\n<p>Only words.</p>\n<ul class=\"pf-items\">\n<li>One line</li>\n</ul>\n</li>\n"
    );
}

#[test]
fn a_page_with_features_links_the_stylesheet_of_ui_and_a_page_without_features_does_not() {
    let m = map();
    let product = m.product("storage").unwrap();
    let mut f = feature("With a picture", "Words.");
    f.image = Some(picture());
    let with = page_html(product, &[f]);
    assert_eq!(with.matches("href=\"/ui-landing.css\"").count(), 1, "{with}");
    assert!(at(&with, "href=\"/flora.css\"") < at(&with, "href=\"/ui-landing.css\""), "after flora.css, which it builds on");
    // A block of words only is a plain section of the same kind, so it takes its layout from the same
    // stylesheet. Only a page without features has no use for it.
    let plain = page_html(product, &[feature("Plain", "Words.")]);
    assert_eq!(plain.matches("href=\"/ui-landing.css\"").count(), 1, "{plain}");
    let without = page_html(product, &[]);
    assert!(!without.contains("ui-landing.css"), "{without}");
    assert!(!with.contains("<!-- HEAD -->") && !without.contains("<!-- HEAD -->"), "the marker is always replaced");
}

#[test]
fn the_stylesheets_have_the_rules_the_two_columns_use() {
    let landing = include_str!("../../templates/ui-landing.css");
    for rule in [".ui-example-grid {", ".feature-intro {", ".feature-image {", ".feature-code {"] {
        assert!(landing.contains(rule), "ui-landing.css lost `{rule}`, the product pages use it");
    }
    let flora = include_str!("../../templates/flora.css");
    for rule in [".pf-image-only.ui-example-grid", ".pf-shot"] {
        assert!(flora.contains(rule) || landing.contains(rule), "the stylesheets lost `{rule}`");
    }
    // Every column of the list may shrink below its content, so a wide picture or code line
    // cannot widen the page on a phone.
    assert!(flora.contains("grid-template-columns: minmax(0, 1fr)"), "the list has a column that may shrink");
}

#[test]
fn the_storage_page_has_a_section_for_each_block_an_image_column_for_each_picture_and_the_stylesheet() {
    use crate::docgen::storage_pages::{server, SERVER_PRODUCT};
    let m = map();
    let content = server::Content::parse(server::CONTENT).unwrap();
    let html = crate::docgen::storage_pages::server_page(m.product(SERVER_PRODUCT).unwrap(), &content, "/storage/docs");
    let blocks = content.showcase.blocks.len();
    let with_picture = content.showcase.blocks.iter().filter(|b| !b.picture.is_empty()).count();
    assert!(with_picture > 0, "the Storage Server page shows the pictures of AzCtl");
    assert!(with_picture < blocks, "some blocks are only words and a printed session");
    assert_eq!(html.matches("<section class=\"feature-section\"").count(), blocks);
    assert_eq!(html.matches("<div class=\"feature-image\">").count(), with_picture);
    assert_eq!(html.matches("<div class=\"feature-code\">").count(), blocks, "every block has its commands");
    assert!(html.contains("href=\"/ui-landing.css\""), "{html}");
}


/// What the code column holds at the widest layout before a line scrolls sideways. A command has the
/// Copy button beside it, so it holds a little less.
const COLUMN_CHARS: usize = 64;
const COMMAND_CHARS: usize = 58;

#[test]
fn every_line_of_the_printed_sessions_of_wasm_ci_fits_the_code_column() {
    let data = data_of("ci");
    let lines = data.hero_terminal.iter().chain(data.features.iter().flat_map(|f| f.terminal.iter()));
    for line in lines {
        let (len, max) = match line.strip_prefix("$ ") {
            Some(command) => (command.chars().count(), COMMAND_CHARS),
            None => (line.chars().count(), COLUMN_CHARS),
        };
        assert!(len <= max, "`{line}` is {len} characters, the column holds {max}");
    }
}

#[test]
fn the_pages_page_does_not_promise_a_domain_set_up_in_one_click() {
    let svg = sharedot_hero_svg();
    // The picture shows the administrator pointing the domain at the proxy. It names no provider and no
    // DNS record, so it promises no set-up that a provider does not offer yet.
    for gone in ["maps the public link", "to your domain and DNS", "sets up the public link", "DNS", "Cloudflare", "Domain Connect"] {
        assert!(!svg.contains(gone), "`{gone}` promised a set-up that no provider offers yet");
    }
    let html = written("pages");
    assert!(!html.contains("DNS managed in AzWorkspace"));
    let body = &html[html.find("<main").unwrap()..html.find("</main>").unwrap()];
    for promise in ["one-click domain", "one click domain", "Domain Connect"] {
        assert!(!body.to_lowercase().contains(&promise.to_lowercase()), "{promise}");
    }
}

// ---- what the product is, under the title -------------------------------------------------------

/// The words are the owner's: the old blocks called "What <product> is" have moved into the band at
/// the top, unchanged.
const WASM_CI_IS: &str = "Build and test on the servers, desktops, and phones you already own, with cloud runners only as overflow.";
const SHAREDOT_PAGES_IS: &str = "Put static files or a client-side WebAssembly app in AzDrive to go live, with no server running your code.";

/// The band at the top of a page: from the title to the end of the hero section.
fn hero_of(html: &str) -> &str {
    let from = html.find("<section class=\"hero\"").expect("the hero");
    &html[from..from + html[from..].find("</section>").unwrap()]
}

#[test]
fn an_intro_is_one_or_two_short_sentences_and_a_page_may_go_without() {
    let map = map();
    let mut page = data_of("ci");
    page.intro = Some("One sentence. Two. Three sentences are too many.".to_string());
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("intro")));
    page.intro = Some("   ".to_string());
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("intro")));
    page.intro = None;
    assert!(!validate(&[page], &map).iter().any(|p| p.contains("intro")));
    assert!(!hero_of(&page_html(map.product("ci").unwrap(), &[])).contains("hero-subtitle"));
}

// ---- printed sessions ---------------------------------------------------------------------------

#[test]
fn the_examples_of_wasm_ci_are_printed_sessions_with_the_commands_of_the_planning_and_no_label() {
    let data = data_of("ci");
    let sessions: Vec<&Feature> = data.features.iter().filter(|f| !f.terminal.is_empty()).collect();
    assert!(sessions.len() >= 4, "pipeline, nodes, queue, plan/watch and tools are shown");
    // every block shows a session, except the block that says how Azlin CI and AzDrive belong together
    assert_eq!(sessions.len() + 1, data.features.len(), "every /ci block has a terminal session but one");
    let plain: Vec<&str> = data.features.iter().filter(|f| f.terminal.is_empty()).map(|f| f.name.as_str()).collect();
    assert_eq!(plain, ["Integrated with AzDrive"]);
    let html = written("ci");
    for f in &sessions {
        assert!(f.terminal[0].starts_with("$ "), "{}", f.name);
        for line in f.terminal.iter().filter_map(|l| l.strip_prefix("$ ")) {
            assert!(
                line.starts_with("azci ") || line.starts_with("cat "),
                "{}: `{line}` is a command of the planning (azci) or a file shown with cat",
                f.name
            );
        }
    }
    for line in data.hero_terminal.iter().filter_map(|l| l.strip_prefix("$ ")) {
        assert!(
            line.starts_with("azci ") || line.starts_with("cat "),
            "hero: `{line}` is a command of the planning (azci) or a file shown with cat"
        );
    }
    let hero_commands = data.hero_terminal.iter().filter(|l| l.starts_with("$ ")).count();
    let feature_commands: usize = sessions.iter().map(|f| f.terminal.iter().filter(|l| l.starts_with("$ ")).count()).sum();
    assert_eq!(
        html.matches("<span class=\"command\">").count(),
        hero_commands + feature_commands,
        "one row for each command"
    );
    assert!(html.contains("data-copy=\"azci run --os linux -- "), "a command has its Copy button: {html}");
    assert!(html.contains("<script>") && html.contains("data-copy"), "the page loads the script that copies a command");
    // no private host name, address, key or amount in the page body
    // (`logo.svg` in the nav contains `110.58`, which would match `"10."`).
    let body = &html[html.find("<main").unwrap()..html.find("</main>").unwrap()];
    for private in ["srv1", "srv2", "mac-mini", "gh-ubuntu", "anna-laptop", "pixel8", "10.", "EUR", "$ 0"] {
        assert!(!body.contains(private), "{private}");
    }
}

#[test]
fn wasm_ci_has_the_azci_terminal_in_the_band_and_no_product_picture_or_runner_api_heading() {
    let html = written("ci");
    let hero = hero_of(&html);
    assert!(!hero.contains("<!-- HERO_PICTURE ci -->"), "the band has no product picture: {hero}");
    assert!(hero.contains("class=\"pf-media-terminal\"") && hero.contains("class=\"code-panel\""), "{hero}");
    assert!(hero.find("hero-content").unwrap() < hero.find("pf-media-terminal").unwrap());
    assert!(!hero.contains("Runner API") && !hero.contains("pf-media-title"), "Runner API label removed: {hero}");
    assert!(hero.contains("azci run --os linux"), "{hero}");
    assert!(hero.contains("azci wait "), "{hero}");
    assert!(hero.contains("azci log "), "{hero}");
    assert!(!html.contains("pf-hero-media"), "there is no duplicate media block under the band");
    // The terminal is in the band, before the first feature.
    assert!(html.find(hero).unwrap() < html.find("class=\"feature-section\"").unwrap());
}

#[test]
fn hero_terminal_and_hero_title_are_validated_and_load_assets() {
    let map = map();
    let mut page = data_of("ci");
    page.hero_title = Some("Runner API".into());
    page.hero_terminal.clear();
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("requires hero_terminal")));
    page.hero_terminal = vec!["output first".into()];
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("starts with a command")));
    page.hero_terminal = (0..=TERMINAL_LINES_MAX).map(|i| format!("$ azci ls {i}")).collect();
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("lines of")));
    page.hero_terminal = vec!["$ azci ls".into()];
    page.hero_title = Some("way too many words here".into());
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("hero title")));
    // A page with only a hero terminal (and no feature blocks) still loads ui-landing.css and the copy script.
    let html = page_html_with_hero(
        map.product("ci").unwrap(),
        None,
        &[],
        &[],
        Some("Runner API"),
        &["$ azci nodes".into()],
    );
    assert!(html.contains("href=\"/ui-landing.css\""), "{html}");
    assert!(html.contains("navigator.clipboard"), "{html}");
}

#[test]
fn a_session_is_one_panel_for_each_command_with_the_output_under_it() {
    let html = example_block::terminal_column_html(&[
        "$ azci wait".to_string(),
        "done: success".to_string(),
        "$ azci ls".to_string(),
    ]);
    assert!(html.starts_with("        <div class=\"term-stack\">\n"), "{html}");
    assert_eq!(html.matches("<div class=\"code-panel\" role=\"region\"").count(), 2, "one panel for each command: {html}");
    assert_eq!(html.matches("<span class=\"command\">").count(), 2, "{html}");
    assert_eq!(html.matches("<pre class=\"out\">").count(), 1, "only the first command has output: {html}");
    assert!(html.contains("aria-label=\"Command: azci wait\"") && html.contains("aria-label=\"Command: azci ls\""), "{html}");
    // Each panel closes before the next one opens, and the output stays in the panel of its command.
    let first = html.find("aria-label=\"Command: azci wait\"").unwrap();
    let second = html.find("aria-label=\"Command: azci ls\"").unwrap();
    let output = html.find("done: success").unwrap();
    assert!(first < html.find("azci wait</span>").unwrap() && html.find("azci wait</span>").unwrap() < output && output < second, "{html}");
    let escaped = example_block::terminal_column_html(&["$ echo <b>".to_string(), "a & b".to_string()]);
    assert!(escaped.contains("echo &lt;b&gt;") && escaped.contains("a &amp; b"), "{escaped}");
    assert!(escaped.contains("aria-label=\"Command: echo &lt;b&gt;\""), "{escaped}");
}

#[test]
fn every_command_keeps_its_copy_button_and_copies_it_without_the_prompt() {
    let html = example_block::terminal_column_html(&["$ azci run -- 'cargo test'".to_string(), "ok".to_string(), "$ azci ls".to_string()]);
    assert_eq!(html.matches("<button class=\"copy-btn\"").count(), 2, "{html}");
    assert!(html.contains("data-copy=\"azci run -- 'cargo test'\""), "no `$ ` in the copy: {html}");
    assert!(!html.contains("data-copy=\"$ "), "{html}");
    assert!(html.contains("aria-label=\"Copy: azci ls\""), "a name for each button: {html}");
}

#[test]
fn an_output_line_before_the_first_command_stays_in_the_first_panel_and_a_session_without_a_command_is_one_panel() {
    let html = example_block::terminal_column_html(&["lead".to_string(), "$ azci ls".to_string(), "row".to_string()]);
    assert_eq!(html.matches("class=\"code-panel\"").count(), 1, "{html}");
    assert!(html.find("lead").unwrap() < html.find("azci ls</span>").unwrap(), "above its command: {html}");
    assert!(html.find("azci ls</span>").unwrap() < html.find("row").unwrap(), "{html}");
    let only = example_block::terminal_column_html(&["just output".to_string()]);
    assert_eq!(only.matches("class=\"code-panel\"").count(), 1, "{only}");
    assert!(only.contains("aria-label=\"Terminal output\"") && only.contains("just output") && !only.contains("copy-btn"), "{only}");
    assert!(example_block::terminal_column_html(&[]).contains("term-stack"));
}

#[test]
fn the_session_of_the_hero_and_of_every_feature_of_wasm_ci_has_a_panel_for_each_command() {
    let data = data_of("ci");
    let html = written("ci");
    let commands = |lines: &[String]| lines.iter().filter(|l| l.starts_with("$ ")).count();
    // the session is the right column of the band, one panel for each command
    let hero = hero_of(&html);
    assert_eq!(hero.matches("<div class=\"code-panel\"").count(), commands(&data.hero_terminal), "{hero}");
    assert!(!hero.contains("HERO_PICTURE"), "the band has the terminal, no product picture");
    let features: usize = data.features.iter().map(|f| commands(&f.terminal)).sum();
    assert_eq!(html.matches("<div class=\"code-panel\"").count(), commands(&data.hero_terminal) + features);
    let with_session = data.features.iter().filter(|f| !f.terminal.is_empty()).count();
    assert_eq!(html.matches("<div class=\"term-stack\">").count(), 1 + with_session);
}

#[test]
fn the_stylesheet_gives_the_panels_a_small_gap_wraps_the_commands_and_scrolls_the_output() {
    let css = include_str!("../../templates/ui-landing.css");
    for rule in [
        ".term-stack { display: flex; flex-direction: column; gap: 8px; min-width: 0; }",
        "white-space: pre-wrap;",
        "overflow-wrap: anywhere;",
        "scrollbar-width: thin;",
    ] {
        assert!(css.contains(rule), "{rule}");
    }
}

#[test]
fn a_session_must_start_with_a_command_and_stay_short_and_a_block_has_one_right_column() {
    let map = map();
    let mut page = data_of("ci");
    let mut f = feature("Session", "A session.");
    f.terminal = vec!["output first".to_string()];
    page.features = vec![f.clone()];
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("starts with a command")));
    f.terminal = (0..=TERMINAL_LINES_MAX).map(|i| format!("$ azci ls {i}")).collect();
    page.features = vec![f.clone()];
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("lines of")));
    f.terminal = vec!["$ azci ls".to_string()];
    f.code = Some("<pre>x</pre>".to_string());
    page.features = vec![f];
    assert!(validate(&[page], &map).iter().any(|p| p.contains("one of code, terminal and screen")));
}

// ---- the picture on the page of ShareDot Pages ------------------------------------------------

#[test]
fn the_page_of_sharedot_pages_shows_the_mesh_in_the_band_and_no_diagram_or_code_block_further_down() {
    let html = written("pages");
    let hero = hero_of(&html);
    assert!(hero.contains("class=\"pf-media-diagram\"") && hero.contains("class=\"pages-hero-svg\""), "{hero}");
    assert!(!hero.contains("<!-- HERO_PICTURE pages -->"), "the band has the diagram, no product picture");
    for orb_id in ["#og", "#op", "#or", "#ok"] {
        assert!(hero.contains(&format!("<use href=\"{orb_id}\"")), "hero SVG places the orb `{orb_id}`: {hero}");
    }
    for label in ["Developer", "Wordpress.sdt", "Storage Mesh", "Proxy", "Users", "Admin", "Workspace"] {
        assert!(hero.contains(&format!(">{label}</text>")), "hero SVG says `{label}`: {hero}");
    }
    let body = &html[html.find("<main").unwrap()..html.find("</main>").unwrap()];
    for code in ["<pre", "<code", "code-panel", "install-commands", "copy-btn", "example-code", "data-copy"] {
        assert!(!body.contains(code), "the page has no code block: {code}");
    }
    assert_eq!(body.matches("<svg").count(), 1, "the mesh is the only drawing on the page");
    assert!(!html.contains("dg-svg") && !html.contains("<div class=\"feature-code\">"), "no diagram below the hero");
    assert!(!body.contains("navigator.clipboard"), "no script that copies a command");
    assert!(!html.contains("zip of WebAssembly"), "old internal copywriting removed");
}

// ---- the headline of a page --------------------------------------------------------------------

#[test]
fn the_headlines_of_the_four_product_pages_are_valid_and_in_a_file_of_their_own() {
    let problems = parse_headlines(HEADLINES).err().unwrap_or_default();
    assert!(problems.is_empty(), "doc/page_headlines.toml: {problems:#?}");
    let all = headlines();
    let by: Vec<(&str, &str)> = all.iter().map(|h| (h.product.as_str(), h.text.as_str())).collect();
    assert_eq!(
        by,
        [
            ("ci", "Run your own CI, on your own devices"),
            ("pages", "Discover the true meaning of serverless"),
            ("storage", "Run your own datacenter. Or rent ours."),
            ("sdk", "Cheap storage, in this economy?"),
        ]
    );
    assert_eq!(headline_of("sdk").as_deref(), Some("Cheap storage, in this economy?"));
    assert_eq!(headline_of("workspace"), None, "a product without a line shows its name");
    // The texts of the pages do not carry them, so a new version of those files keeps them.
    assert!(!EMBEDDED.contains("Run your own CI") && !EMBEDDED.contains("true meaning of serverless"));
}

#[test]
fn a_headline_is_one_line_of_one_to_eight_words_and_a_full_stop_or_a_question_mark_is_fine() {
    for ok in [
        "Run your own datacenter. Or rent ours.",
        "Cheap storage, in this economy?",
        "one two three four five six seven eight",
        "Run!",
    ] {
        assert_eq!(headline_problem(ok), None, "{ok}");
    }
    for bad in ["", "   ", "one two three four five six seven eight nine", "two\nlines"] {
        assert!(headline_problem(bad).is_some(), "`{bad}`");
    }
}

#[test]
fn the_headlines_are_checked_against_the_site_map_and_for_their_keys() {
    let broken = |text: &str| parse_headlines(text).err().unwrap_or_default();
    assert!(broken("[[headline]]\nproduct = \"nope\"\ntext = \"A line\"\n").iter().any(|p| p.contains("site map does not have")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"A\"\n[[headline]]\nproduct = \"ci\"\ntext = \"B\"\n")
        .iter()
        .any(|p| p.contains("listed twice")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"\"\n").iter().any(|p| p.contains("one to 8 words")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"a b c d e f g h i\"\n").iter().any(|p| p.contains("one to 8 words")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"A\"\nextra = 1\n").iter().any(|p| p.contains("not readable")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"Fine\"\n").is_empty());
}

/// The title in the band is the headline. The name of the product stays in the `<title>` and in the
/// strip of the navigation, and a page that has no headline shows its name as it always did.
#[test]
fn the_title_in_the_band_is_the_headline_and_the_page_title_keeps_the_name_of_the_product() {
    for (product, headline, name) in [
        ("ci", "Run your own CI, on your own devices", "WASM CI"),
        ("pages", "Discover the true meaning of serverless", "ShareDot Pages"),
    ] {
        let html = written(product);
        assert!(html.contains(&format!("<h1 id=\"hero-heading\">{headline}</h1>")), "{product}");
        assert_eq!(html.matches("<h1 ").count(), 1, "{product}");
        assert!(html.contains(&format!("<title>{name} - Azlin</title>")), "{product}");
        let hero = hero_of(&html);
        assert!(!hero.contains(&format!(">{name}<")), "the name is not the title of the band: {hero}");
        assert!(html[..html.find("<main").unwrap()].contains(name), "the strip of the navigation names the product");
    }
    let map = map();
    let plain = page_html(map.product("ci").unwrap(), &[]);
    assert!(plain.contains("<h1 id=\"hero-heading\">WASM CI</h1>"), "no headline given: the name");
    let blank = page_html_with_hero_media(map.product("ci").unwrap(), None, &[], &[], None, &[], None, Some("  "));
    assert!(blank.contains("<h1 id=\"hero-heading\">WASM CI</h1>"), "a blank headline is no headline");
}

// ---- the top of a page: one order for every product of the suite --------------------------------

#[test]
fn the_top_is_the_title_the_intro_the_main_action_and_the_web_link_and_leaves_out_what_is_empty() {
    let main = "<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/t\">Get started</a></p>\n";
    let web = "<a class=\"app-web\" href=\"https://t.example\">Web</a>";
    let html = top_html("Thing", Some("What it is."), main, web);
    let at = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n} in {html}"));
    assert!(at("<h1") < at("What it is.") && at("What it is.") < at("btn-primary") && at("btn-primary") < at("app-web"), "{html}");
    assert!(html.starts_with("<section class=\"hero\""), "{html}");
    // a part that is empty is left out, and a top with only a title is the plain band
    let bare = top_html("Thing", None, "", "");
    assert_eq!(bare, hero_html("Thing", ""));
    assert!(!bare.contains("hero-subtitle") && !bare.contains("app-actions") && !bare.contains("app-web"));
    let no_main = top_html("Thing", Some("What it is."), "", "");
    assert!(no_main.contains("hero-subtitle") && !no_main.contains("btn"), "{no_main}");
}

#[test]
fn a_service_without_downloads_has_its_intro_and_its_own_action_under_the_title_and_no_web_link() {
    let map = map();
    let all = pages(&map);
    let mut checked = 0;
    for data in embedded() {
        let Some((_, html)) = all.iter().find(|(p, _)| *p == data.product) else { continue };
        checked += 1;
        let hero = hero_of(html);
        assert!(hero.starts_with("<section class=\"hero\""), "{}: {hero}", data.product);
        assert!(
            !hero.contains("<ul") && !hero.contains("<li ") && !hero.contains("<li>"),
            "{}: no list at the top: {hero}",
            data.product
        );
        assert!(!html.contains("class=\"app-web\""), "{}: a service has no web version to link", data.product);
        assert!(!hero.contains("Download for"), "{}: the button of a service is not a download", data.product);
        let mut last = hero.find("</h1>").expect("the title");
        if let Some(intro) = &data.intro {
            let at = hero.find(&format!("<p class=\"hero-subtitle\">{}", esc(intro))).unwrap_or_else(|| panic!("{}: {hero}", data.product));
            assert!(last < at, "{}: the intro is under the title", data.product);
            last = at;
        }
        if let Some(first) = data.buttons.first() {
            let button = format!("<a class=\"btn btn-primary\" href=\"{}\">{}</a>", first.href, esc(&first.label));
            let at = hero.find(&button).unwrap_or_else(|| panic!("{}: the first button is primary: {hero}", data.product));
            assert!(last < at, "{}: the action is under the intro", data.product);
        } else {
            assert!(!hero.contains("app-actions"), "{}: no button given, none shown: {hero}", data.product);
        }
    }
    assert!(checked >= 3, "the product pages of the data were checked, not {checked}");
}

// ---- /ci: parallel steps at the top, the secrets, the agents --------------------------------------

#[test]
fn what_wasm_ci_is_stands_under_the_headline_and_says_that_the_machines_are_the_users_own() {
    let html = written("ci");
    let hero = hero_of(&html);
    assert!(hero.contains(&format!("<p class=\"hero-subtitle\">{WASM_CI_IS}</p>")), "{hero}");
    assert!(hero.find("</h1>").unwrap() < hero.find("hero-subtitle").unwrap(), "under the headline");
    assert!(WASM_CI_IS.contains("servers, desktops, and phones you already own") && WASM_CI_IS.contains("cloud runners only as overflow"));
    assert_eq!(html.matches(WASM_CI_IS).count(), 1, "once, in the hero");
    assert!(!html.contains("What WASM CI is"), "no block of that name below");
    assert!(!html.contains("Runner API"), "the label of the first section is gone");
}

#[test]
fn the_first_block_of_ci_says_that_one_script_runs_on_all_machines_and_comes_before_the_others() {
    let data = data_of("ci");
    let first = &data.features[0];
    assert_eq!(first.name, "One script, all machines at once");
    assert!(first.text.starts_with("Write one plain build script."), "{}", first.text);
    assert!(first.text.contains("wait only when a step needs a file from another"), "{}", first.text);
    // what the runner does inside is not on the page: no list that repeats the text
    assert!(first.items.is_empty(), "{:?}", first.items);
    for inside in ["intercept", "read call", "suspend"] {
        assert!(!first.text.contains(inside), "`{inside}` is how it works, not what the user does");
    }
    // the first block, not the fourth
    let html = written("ci");
    let at = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}"));
    for later in ["Your pipeline files, unchanged", "Limit runner secrets in AzWorkspace", "Let agents build without workspace tokens"] {
        assert!(at("One script, all machines at once") < at(later), "{later}");
    }
}

#[test]
fn the_secret_block_says_that_azworkspace_decides_which_secrets_each_runner_sees() {
    let data = data_of("ci");
    let f = data.features.iter().find(|f| f.name.contains("secret")).expect("the secret block");
    assert_eq!(f.name, "Limit runner secrets in AzWorkspace");
    assert!(f.text.contains("Pick in AzWorkspace which secrets each runner group gets"), "{}", f.text);
    assert!(f.text.contains("Untrusted runners never see deploy keys"), "the point of the block: {}", f.text);
    let commands: Vec<&str> = f.terminal.iter().filter_map(|l| l.strip_prefix("$ ")).collect();
    assert!(commands.iter().any(|c| c.starts_with("azci sources")) && commands.iter().any(|c| c.starts_with("azci policy test")), "{commands:?}");
}

#[test]
fn the_agent_block_starts_runs_with_commands_that_exist_and_names_encrypted_memory() {
    let data = data_of("ci");
    let f = data.features.iter().find(|f| f.text.contains("Coding agents")).expect("the agent block");
    assert_eq!(f.name, "Let agents build without workspace tokens");
    assert!(f.text.contains("start builds on your cluster and read results later without holding tokens"), "{}", f.text);
    assert!(f.text.contains("Cloud jobs can require encrypted memory"), "{}", f.text);
    // every azci command on the page is one of the planning (compute-api.md, section 4)
    const VERBS: &[&str] = &["run", "wait", "log", "watch", "nodes", "queue", "plan", "status", "pipeline", "sources", "policy"];
    let mut all: Vec<&String> = data.hero_terminal.iter().collect();
    for f in &data.features {
        all.extend(f.terminal.iter());
    }
    for line in all.iter().filter_map(|l| l.strip_prefix("$ azci ")) {
        let verb = line.split_whitespace().next().unwrap();
        assert!(VERBS.contains(&verb), "`azci {line}`: the planning has no command `{verb}`");
        assert!(!line.contains("--confidential"), "`{line}`: the planning selects an attested node with --allow attest:tee");
    }
    let commands: Vec<&String> = f.terminal.iter().filter(|l| l.starts_with("$ ")).collect();
    assert!(commands[0].contains("--allow attest:tee") && commands[0].contains("--lease 30m"), "{commands:?}");
}

// ---- /pages: the words from the user's side and the picture of the hero --------------------------

#[test]
fn what_a_sharedot_page_is_is_said_from_the_users_side_under_the_headline() {
    let html = written("pages");
    let hero = hero_of(&html);
    assert!(hero.contains(&format!("<p class=\"hero-subtitle\">{SHAREDOT_PAGES_IS}</p>")), "{hero}");
    assert!(hero.find("</h1>").unwrap() < hero.find("hero-subtitle").unwrap(), "under the headline");
    assert_eq!(html.matches(SHAREDOT_PAGES_IS).count(), 1, "once, in the hero");
    assert!(!html.contains("or ours"), "the owner took `or ours` out of the sentence");
    // The page says plainly what "serverless" means here: static files and client-side WebAssembly, and no
    // server that runs the code of the user.
    for inside in ["zip", "small app. It is"] {
        assert!(!SHAREDOT_PAGES_IS.contains(inside), "`{inside}` is how it is made, not what the user does");
    }
    assert!(SHAREDOT_PAGES_IS.contains("in AzDrive") && SHAREDOT_PAGES_IS.contains("client-side WebAssembly") && SHAREDOT_PAGES_IS.contains("no server running your code"));
}

#[test]
fn the_hero_picture_of_sharedot_pages_has_the_orbs_the_flow_and_text_a_phone_can_read() {
    let svg = sharedot_hero_svg();
    // the Developer group and Workspace are green, the Storage Mesh rose, the two Sync orbs red and the
    // Proxy group black
    for (letter, count) in [("g", 4), ("p", 3), ("r", 2), ("k", 3)] {
        assert_eq!(svg.matches(&format!("<use href=\"#o{letter}\" transform=")).count(), count, "orb {letter}: {svg}");
    }
    // three arrows and four people in ink, one dashed arrow in gold, the ring of the Storage Mesh
    assert_eq!(svg.matches("<path class=\"pg-ink\"").count(), 7, "{svg}");
    assert_eq!(svg.matches("<path class=\"pg-gold\"").count(), 1, "the administrator reaches the proxy by one dashed arrow: {svg}");
    assert_eq!(svg.matches("<path class=\"pg-rf\"").count() + svg.matches("<path class=\"pg-rd\"").count(), 2, "{svg}");
    for words in ["Developer", "Wordpress.sdt", "Storage Mesh", "encrypted", "Sync", "via link", "Proxy", "Users", "Admin", "Workspace"] {
        assert!(svg.contains(&format!(">{words}</text>")), "{words}");
    }
    // a text alternative that tells the story, and the same words as the title of the picture
    assert!(svg.contains("role=\"img\" aria-label=\"A developer publishes a page file"), "{svg}");
    let alt = &svg[svg.find("aria-label=\"").unwrap() + 12..];
    let alt = &alt[..alt.find('"').unwrap()];
    assert!(svg.contains(&format!("<title>{alt}</title>")));
    assert!(alt.split_whitespace().count() <= 45, "{alt}");
    for part in ["developer", "encrypted storage", "Sync", "proxy", "users", "administrator", "domain", "Workspace"] {
        assert!(alt.contains(part), "the alt text names {part}");
    }
    // every text stands inside the 300 x 244 picture
    for text in svg.split("<text ").skip(1) {
        let x: f64 = text.split(" x=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
        let y: f64 = text.split(" y=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
        assert!((0.0..=300.0).contains(&x) && (10.0..=244.0).contains(&y), "text at {x},{y}");
    }
    assert!(svg.contains("viewBox=\"0 0 300 244\""));
    // the colors and the text sizes are in the stylesheet: no text under 13 units, none in the markup
    let css = include_str!("../../templates/flora.css");
    let rules: Vec<&str> = css.lines().filter(|l| l.starts_with(".pages-hero-svg")).collect();
    assert_eq!(rules.len(), 8, "the rules of the picture are in flora.css");
    for rule in &rules {
        if let Some(at) = rule.find("font-size:") {
            let size: f64 = rule[at + 10..].split("px").next().unwrap().parse().unwrap();
            assert!(size >= 13.0, "{rule}");
        }
    }
    for class in ["pg-ink", "pg-gold", "pg-rf", "pg-rd", "pg-prog", "pg-tag"] {
        assert!(rules.iter().any(|r| r.contains(&format!(".{class}"))), "flora.css has a rule for `{class}`");
    }
    assert!(!svg.contains("font-size=") && !svg.contains("<style") && !svg.contains("fill=\"#F") && !svg.contains("fill=\"#D"), "the text takes its look from flora.css");
    assert!(css.contains(".pf-media-diagram {") && css.contains(".pf-media-terminal {"), "the shared media styles");
    let landing = include_str!("../../templates/ui-landing.css");
    assert!(landing.contains(".hero .pf-media-terminal,") && landing.contains(".hero .pf-media-diagram {"), "the terminal and diagram are in the band");
    for old in [".pg-label", ".pg-note", ".pg-mono", ".pg-arrow", ".pg-dash", ".pg-chip", ".pg-ring", ".pg-tri", ".pg-net"] {
        assert!(!css.contains(&format!(".pages-hero-svg {old}")), "the rule `{old}` of the old picture is gone");
    }
}

#[test]
fn the_mesh_is_drawn_once_in_the_band_and_the_sections_below_it_have_none() {
    let html = written("pages");
    assert_eq!(html.matches("class=\"pf-media-diagram\"").count(), 1, "one diagram on the page");
    assert_eq!(html.matches("class=\"pages-hero-svg\"").count(), 1);
    assert!(hero_of(&html).contains("class=\"pages-hero-svg\""), "the mesh is in the band");
    let body = &html[html.find("<main").unwrap()..html.find("</main>").unwrap()];
    let from = html.find(hero_of(&html)).unwrap() + hero_of(&html).len() - html.find("<main").unwrap();
    assert!(!body[from..].contains("pages-hero-svg"), "no second drawing below the band");
}

#[test]
fn every_product_has_a_tile_of_its_own_and_every_app_a_medallion() {
    assert_eq!(tile_for("storage").as_deref(), Some("damask"));
    assert_eq!(tile_for("storage-docs").as_deref(), Some("damask"));
    assert_eq!(tile_for("sdk").as_deref(), Some("rosette"));
    assert_eq!(tile_for("ci").as_deref(), Some("lattice"));
    assert_eq!(tile_for("pages").as_deref(), Some("rauten"));
    assert_eq!(tile_for("workspace-apps").as_deref(), Some("horns"));
    assert_eq!(tile_for("app-mail").as_deref(), Some("app-mail"));
    assert_eq!(tile_for("app-passwordmanager").as_deref(), Some("app-passwordmanager"));
    // an app without a medallion takes the tile of the suite; a page without a band takes none
    assert_eq!(tile_for("app-nothing-here").as_deref(), Some("horns"));
    assert_eq!(tile_for("overview"), None);
    // the tiles of the products are all different
    let tiles: Vec<_> = ["workspace", "storage", "sdk", "ci", "pages"].iter().map(|p| tile_for(p).unwrap()).collect();
    for (i, a) in tiles.iter().enumerate() {
        assert!(!tiles[i + 1..].contains(a), "{tiles:?}");
    }
}

#[test]
fn a_page_names_its_tile_in_the_html_element() {
    let html = shell("T", "green", "app-mail", "<p>x</p>");
    assert!(html.contains("<html lang=\"en\" data-accent=\"green\" data-tile=\"app-mail\">"), "{html}");
    let none = shell("T", "green", "overview", "<p>x</p>");
    assert!(none.contains("<html lang=\"en\" data-accent=\"green\">"), "{none}");
    assert!(!none.contains("data-tile"), "{none}");
}

#[test]
fn every_tile_has_its_file_and_its_rule_in_the_stylesheet() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
    let css = std::fs::read_to_string(dir.join("flora.css")).unwrap();
    // flame, wreath and vine are no band of a page any more (the products have a damask, a rosette and a lattice); their files and rules stay
    let mut names: Vec<String> = ["horns", "flame", "wreath", "vine", "rauten", "front-cross", "damask", "rosette", "lattice"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    names.extend(APP_TILES.iter().map(|a| format!("app-{a}")));
    for name in &names {
        assert!(dir.join("patterns").join(format!("{name}.svg")).exists(), "missing tile {name}");
        assert!(css.contains(&format!("html[data-tile=\"{name}\"]")), "no rule for {name} in flora.css");
        assert!(css.contains(&format!("/ui/patterns/{name}.svg")), "flora.css never loads {name} from /ui/patterns");
    }
    assert!(dir.join("patterns/grain.svg").exists());
    assert!(dir.join("patterns/fleur.svg").exists());
}

// ---- a printed screen, a caption and a list of definitions ---------------------------------------------------

#[test]
fn a_screen_a_caption_and_a_list_of_definitions_are_checked_like_the_other_parts_of_a_block() {
    let mut f = feature("A", "One sentence.");
    f.screen = vec!["Screen".to_string(), "  row".to_string()];
    f.caption = Some("example screen".to_string());
    assert_eq!(feature_problems("p", &f), Vec::<String>::new());
    let has = |f: &Feature, what: &str| feature_problems("p", f).iter().any(|p| p.contains(what));
    let mut long = f.clone();
    long.screen = (0..=TERMINAL_LINES_MAX).map(|i| format!("row {i}")).collect();
    assert!(has(&long, "the screen of `A`"), "too many lines");
    let mut wide = f.clone();
    wide.screen = vec!["x".repeat(TERMINAL_CHARS_MAX + 1)];
    assert!(has(&wide, "the screen of `A`"), "a line that is too long");
    let mut command = f.clone();
    command.screen = vec!["$ azci ls".to_string()];
    assert!(has(&command, "shows no command"), "a command is a terminal");
    let mut two = f.clone();
    two.terminal = vec!["$ azci ls".to_string()];
    assert!(has(&two, "one of code, terminal and screen"));
    let mut alone = feature("A", "One sentence.");
    alone.caption = Some("example screen".to_string());
    assert!(has(&alone, "nothing to put it under"));
    let mut wordy = f.clone();
    wordy.caption = Some("word ".repeat(CAPTION_WORDS_MAX + 1));
    assert!(has(&wordy, "caption"));
    let mut defs = feature("A", "One sentence.");
    defs.definitions = vec![Definition { term: "azci run".to_string(), text: "Start a job.".to_string() }];
    assert_eq!(feature_problems("p", &defs), Vec::<String>::new());
    defs.definitions[0].text = "word ".repeat(DEFINITION_WORDS_MAX + 1);
    assert!(has(&defs, "a definition of `A`"), "too many words");
    defs.definitions[0] = Definition { term: "x".repeat(DEFINITION_TERM_CHARS_MAX + 1), text: "Start a job.".to_string() };
    assert!(has(&defs, "a definition of `A`"), "a term that is too long");
    defs.definitions[0] = Definition { term: " ".to_string(), text: "Start a job.".to_string() };
    assert!(has(&defs, "a definition of `A`"), "an empty term");
    defs.definitions = (0..=DEFINITIONS_MAX).map(|i| Definition { term: format!("azci {i}"), text: "x".to_string() }).collect();
    assert!(has(&defs, "at most"), "too many entries");
}

#[test]
fn a_screen_is_the_right_column_with_its_caption_and_definitions_are_a_list_and_never_a_table() {
    let mut f = feature("Backends", "One sentence.");
    f.screen = vec!["Backends   shop".to_string(), "  main   <libsql>".to_string()];
    f.caption = Some("example screen; names and numbers are made up".to_string());
    assert!(is_pair(&f), "a block with a screen has two columns");
    let html = pair_section_html(&f);
    assert!(html.contains("role=\"region\" aria-label=\"Screen: Backends\""), "{html}");
    assert!(html.contains("&lt;libsql&gt;") && !html.contains("copy-btn"), "{html}");
    let code = html.find("class=\"feature-code\"").expect("the right column");
    let caption = html.find("<p class=\"pf-caption\">example screen; names and numbers are made up</p>").expect("the line under the screen");
    assert!(code < caption && caption < html.find("</section>").unwrap(), "the line stands in the right column, under the panel");
    let mut g = feature("Commands", "One sentence.");
    g.definitions = vec![Definition { term: "azci run -- '<cmd>'".to_string(), text: "Start a job.".to_string() }];
    assert!(!is_pair(&g), "a list of definitions is words, one column");
    for html in [plain_section_html(&g), feature_blocks_html(&[g.clone()])] {
        assert!(html.contains("<dl class=\"pf-defs\">\n<dt><code>azci run -- '&lt;cmd&gt;'</code></dt>\n<dd>Start a job.</dd>\n</dl>"), "{html}");
        assert!(!html.contains("<table"), "{html}");
    }
    let css = include_str!("../../templates/flora.css");
    for rule in [".pf-defs dt {", ".pf-defs dd {", ".pf-caption {"] {
        assert!(css.contains(rule), "flora.css has `{rule}`");
    }
    assert!(!css.contains("pf-defs td") && !css.contains("pf-defs th"), "no table rules for a list");
}
