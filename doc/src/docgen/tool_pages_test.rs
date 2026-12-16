use super::*;
use crate::docgen::{apps, product_page, site_nav};
use crate::docgen::heading_scale_test::{rule_of, FLORA, LANDING};

fn map() -> SiteMap {
    apps::site_map()
}

fn tool(path: &str) -> Tool {
    embedded().into_iter().find(|t| t.path == path).unwrap_or_else(|| panic!("{path}"))
}

/// The page of a tool as the build writes it.
fn written(path: &str) -> String {
    let all = pages(&map()).expect("the pages of the tools");
    all.into_iter()
        .find(|(p, _)| *p == path.trim_matches('/'))
        .unwrap_or_else(|| panic!("no page for {path}"))
        .1
}

/// The `<h4>` headings of the boxes of a page, in order.
fn headings(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<h4>") {
        let from = i + 4;
        let len = rest[from..].find("</h4>").unwrap();
        out.push(rest[from..from + len].to_string());
        rest = &rest[from + len..];
    }
    out
}

/// The part of a page with the boxes of the systems: from the heading `Downloads` to `Install`, or to the end of the section on a page
/// that has no Install (a tool with a documentation page).
fn downloads_block(html: &str) -> &str {
    let from = html.find("<h2 id=\"downloads\">").expect("the downloads heading");
    let rest = &html[from..];
    &rest[..rest.find("<h2>Install</h2>").or_else(|| rest.find("</section>")).expect("the end of the downloads")]
}

/// Every `href` of the tiles (`<a class="docs-card"`) of a page, in order.
fn tile_links(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<a class=\"docs-card\"") {
        let tag = &rest[i..];
        let h = tag.find("href=\"").unwrap() + 6;
        let end = tag[h..].find('"').unwrap();
        out.push(tag[h..h + end].to_string());
        rest = &tag[h + end..];
    }
    out
}

/// The headings of the boxes of a tool with a release: the systems, then the tile of the checksums.
fn and_checksums(systems: &[&str]) -> Vec<String> {
    systems.iter().copied().chain([CHECKSUMS_HEADING]).map(str::to_string).collect()
}

fn broken(text: &str) -> Vec<String> {
    parse(text).err().unwrap_or_default()
}

const MINIMAL: &str = r#"
[[tool]]
path = "/ci/more"
product = "ci"
lights = "ci"
name = "Thing"
summary = "A thing. It does one job."
source = "none"
platforms = ["linux-x86_64"]
install = "Install it."
use = "Use it."
fits = "It fits."
"#;

/// The three tools that have an entry in the menus, under their product: the id of the page of the site map, the product
/// and the address.
const MENU_TOOLS: [(&str, &str, &str); 3] =
    [("storage-ctl", "storage", "/storage/ctl"), ("ci-ctl", "ci", "/ci/ctl"), ("pages-proxy", "pages", "/pages/proxy")];

// ---- the data -------------------------------------------------------------------------------------

#[test]
fn the_data_file_is_valid_and_has_the_four_tools_at_their_slugs() {
    let paths: Vec<String> = embedded().into_iter().map(|t| t.path).collect();
    assert_eq!(paths, ["/storage/ctl", "/ci/ctl", "/pages/proxy", "/apps/drive/server"]);
    assert!(broken(MINIMAL).is_empty(), "{:?}", broken(MINIMAL));
}

#[test]
fn the_data_is_checked() {
    let with = |from: &str, to: &str| MINIMAL.replace(from, to);
    let has = |text: String, words: &str| {
        let problems = broken(&text);
        assert!(problems.iter().any(|p| p.contains(words)), "{words}: {problems:?}");
    };
    has(with("\"/ci/more\"", "\"/ci\""), "is a page of the site map");
    has(with("\"/ci/more\"", "\"ci/more\""), "must start with `/`");
    has(with("\"/ci/more\"", "\"/ci/more.html\""), "no `.html`");
    has(with("\"/ci/more\"", "\"/ctl\""), "two parts");
    has(with("product = \"ci\"", "product = \"nothing\""), "not in the site map");
    has(with("platforms = [\"linux-x86_64\"]", "platforms = [\"beos\"]"), "is no system");
    has(with("platforms = [\"linux-x86_64\"]", "platforms = []"), "at least one system");
    has(
        with("platforms = [\"linux-x86_64\"]", "platforms = [\"linux-x86_64\", \"linux-x86_64\"]"),
        "listed twice",
    );
    has(with("source = \"none\"", "source = \"none\"\nfiles = { linux-x86_64 = \"a\" }"), "source `none` has no files");
    has(with("source = \"none\"", "source = \"storage\""), "needs the files it publishes");
    has(
        with("source = \"none\"", "source = \"storage\"\nfiles = { macos-arm64 = \"a\" }"),
        "has no box",
    );
    has(with("Use it.", "Use it soon."), "promises no date");
    has(with("Use it.", "Use it in the planned version."), "promises no date");
    has(with("Use it.", "See https://example.org/x"), "only pages of this site");
    has(with("Use it.", "See <b>this</b>"), "no HTML");
    has(with("It fits.", ""), "`fits` is empty");
    has(with("A thing. It does one job.", "One. Two. Three."), "one or two sentences");
    has(with("Install it.", &"word ".repeat(300)), "words outside the code");
    has(format!("{MINIMAL}{MINIMAL}"), "is used twice");
    has(with("lights = \"ci\"", "lights = \"no-such-page\""), "no page of the site map");
    // a release the tool names itself, and a preview of a diagram
    let files = "files = { linux-x86_64 = \"a\" }";
    has(with("source = \"none\"", &format!("source = \"release\"\n{files}")), "needs `release`");
    has(
        with("source = \"none\"", &format!("source = \"release\"\n{files}\nrelease = {{ repo = \"nowhere\", tag = \"t\", checksums = \"S\" }}")),
        "`release.repo` is `owner/name`",
    );
    has(
        with("source = \"none\"", &format!("source = \"release\"\n{files}\nrelease = {{ repo = \"a/b\", tag = \"two words\", checksums = \"S\" }}")),
        "`release.tag` is one word",
    );
    has(
        with("source = \"none\"", "source = \"none\"\nrelease = { repo = \"a/b\", tag = \"t\", checksums = \"S\" }"),
        "only source `release` has a `release`",
    );
    has(with("source = \"none\"", "source = \"none\"\npreview = \"nothing\""), "the preview `nothing`");
    assert!(broken(&with("source = \"none\"", "source = \"none\"\npreview = \"sharedot_mesh\"")).is_empty());
    assert!(broken(&with("source = \"none\"", &format!("source = \"release\"\n{files}\nrelease = {{ repo = \"a/b\", tag = \"t\", checksums = \"S\" }}"))).is_empty());
    // a tool page has its entry under its product, or names the page it belongs to: not both and not none
    has(with("lights = \"ci\"\n", ""), "has its entry under its product");
    has(with("\"/ci/more\"", "\"/ci/ctl\""), "one of the two");
    // a tool with a documentation page: the page is one of the site map, the tool has at most one block (the install block), and the
    // three parts may be left out
    has(with("fits = \"It fits.\"", "fits = \"It fits.\"\ndocs = \"/ci/nowhere\""), "which is no page of the site map");
    assert!(broken(&with("fits = \"It fits.\"", "fits = \"It fits.\"\ndocs = \"/ci/docs\"\n[[tool.feature]]\nname = \"A\"\ntext = \"One.\"")).is_empty());
    has(
        with(
            "fits = \"It fits.\"",
            "fits = \"It fits.\"\ndocs = \"/ci/docs\"\n[[tool.feature]]\nname = \"A\"\ntext = \"One.\"\n[[tool.feature]]\nname = \"B\"\ntext = \"Two.\"",
        ),
        "at most one block between its band and its downloads",
    );
    assert!(broken(&with("install = \"Install it.\"\nuse = \"Use it.\"\nfits = \"It fits.\"", "docs = \"/ci/docs\"")).is_empty());
    has(with("fits = \"It fits.\"", ""), "`fits` is empty");
}

#[test]
fn code_blocks_do_not_count_as_words_and_may_hold_angle_brackets_and_urls() {
    let text = MINIMAL.replace(
        "Use it.",
        "Use it:\\n\\n```bash\\nazci wait <id> --url https://example.org/x later soon\\n```\\n",
    );
    assert!(broken(&text).is_empty(), "{:?}", broken(&text));
    assert_eq!(words_outside_code("One two.\n\n```\na b c d e\n```\nthree"), 3);
}

#[test]
fn the_copy_of_every_page_is_short_and_has_the_three_parts_unless_the_documentation_has_them() {
    for tool in embedded() {
        let words: usize = [&tool.summary, &tool.install, &tool.usage, &tool.fits]
            .iter()
            .map(|t| words_outside_code(t))
            .sum();
        let html = written(&tool.path);
        if tool.docs.is_some() {
            // the band and the downloads only: what is more is in the documentation
            assert!(words <= WORDS_MAX, "{}: {words} words", tool.name);
            assert!(tool.install.trim().is_empty() && tool.usage.trim().is_empty() && tool.fits.trim().is_empty(), "{}", tool.name);
            for heading in ["<h2>Install</h2>", "<h2>Use</h2>", "<h2>Where it fits</h2>"] {
                assert!(!html.contains(heading), "{}: {heading} is in the documentation", tool.name);
            }
            continue;
        }
        assert!((80..=WORDS_MAX).contains(&words), "{}: {words} words", tool.name);
        for heading in ["<h2>Install</h2>", "<h2>Use</h2>", "<h2>Where it fits</h2>"] {
            assert!(html.contains(heading), "{}: {heading}", tool.name);
        }
        assert!(html.contains("<pre><code class=\"language-bash\">"), "{}: the commands are code", tool.name);
    }
}

// ---- the pages ------------------------------------------------------------------------------------

#[test]
fn every_page_exists_at_its_slug_says_noindex_and_has_the_layout_of_an_app_page() {
    for tool in embedded() {
        let html = written(&tool.path);
        assert!(html.contains(NOINDEX), "{}: noindex", tool.path);
        assert_eq!(html.matches("<h1 id=\"hero-heading\">").count(), 1, "{}", tool.path);
        assert!(html.contains(&format!("<h1 id=\"hero-heading\">{}</h1>", tool.name)), "{}", tool.path);
        assert!(html.contains("<p class=\"hero-subtitle\">"), "{}: the two sentences are under the title", tool.path);
        assert!(
            html.contains("<a class=\"btn btn-primary app-main\" href=\"#downloads\">Download</a>"),
            "{}: the main button says Download and names no system",
            tool.path
        );
        assert!(html.contains("<h2 id=\"downloads\">Downloads</h2>"), "{}", tool.path);
        assert!(html.contains("<div class=\"docs-card-grid\">"), "{}", tool.path);
        assert_eq!(
            html.contains("<a class=\"docs-card\" data-os=\""),
            tool.source != Source::None,
            "{}: a tile names its system for the script, a grey box does not",
            tool.path
        );
        assert!(html.contains("document.currentScript.previousElementSibling"), "{}: the script of the app pages", tool.path);
        assert!(!html.contains("Download for"), "{}", tool.path);
    }
}

#[test]
fn the_page_of_a_tool_lights_the_tab_of_its_product() {
    let m = map();
    for tool in embedded() {
        let html = written(&tool.path);
        let id = tool.lights.clone().unwrap_or_else(|| {
            m.product(&tool.product).unwrap().pages().find(|p| p.path() == tool.path).expect("its entry").id.clone()
        });
        let lit = site_nav::orb_product(&m, &id).expect("the page belongs to a product");
        assert_eq!(lit.id, tool.product, "{}", tool.path);
        assert!(
            html.contains(&format!("data-accent=\"{}\" data-orb>", lit.accent)),
            "{}: the tab of {} is the lit one",
            tool.path,
            lit.name
        );
        if tool.lights.is_none() {
            assert!(
                html.contains(&format!("<li><a href=\"{}\" aria-current=\"page\">", tool.path)),
                "{}: its own entry in the menu is the current page",
                tool.path
            );
        }
    }
}

#[test]
fn a_tool_with_no_file_shows_the_grey_box_for_every_system_and_promises_no_date() {
    // no tool of the data is without a file: the box is still the one of a tool whose data has none
    let mut none: Tool = toml::from_str::<Content>(MINIMAL).unwrap().tools.remove(0);
    none.platforms = vec!["linux-x86_64".to_string(), "linux-arm64".to_string(), "macos-arm64".to_string()];
    let html = page_html(&map(), &none, None).unwrap();
    let block = downloads_block(&html);
    assert_eq!(headings(block), ["Linux x86-64", "Linux arm64", "macOS Apple Silicon"], "the fixed order of the systems");
    assert_eq!(block.matches("docs-card-unavailable").count(), 3);
    assert_eq!(block.matches("Not yet available").count(), 3);
    assert!(tile_links(&html).is_empty(), "no link to a file that does not exist");
    assert!(!html.contains(CHECKSUMS_HEADING), "no tile of the checksums without a file");
}

/// The words of the page under its title, from the first band to the footer.
fn main_of(html: &str) -> &str {
    let main = &html[html.find("<section class=\"hero\"").unwrap()..];
    &main[..main.find("<footer").unwrap_or(main.len())]
}

#[test]
fn the_pages_of_azlin_ci_and_page_proxy_show_the_file_of_each_system_with_the_link_of_its_release_and_say_nothing_of_a_missing_one() {
    for (path, systems, tag) in [
        ("/ci/ctl", vec!["Linux x86-64", "Linux arm64", "macOS Apple Silicon", "macOS Intel"], "azlin-ci-latest"),
        ("/pages/proxy", vec!["Linux x86-64", "Linux arm64"], "page-proxy-latest"),
    ] {
        let tool = tool(path);
        assert_eq!(tool.source, Source::Release, "{path}");
        let html = written(path);
        let block = downloads_block(&html);
        assert_eq!(headings(block), and_checksums(&systems), "{path}: the fixed order of the systems, then the checksums");
        let mut want: Vec<String> = PLATFORMS
            .iter()
            .filter(|p| tool.platforms.iter().any(|id| id == p.id))
            .map(|p| downloads::release_asset_url("fschutt/azul", tag, &tool.files[p.id]))
            .collect();
        want.push(downloads::release_asset_url("fschutt/azul", tag, "SHA256SUMS"));
        assert_eq!(tile_links(&html), want, "{path}: one link for each system and one for the checksums, from the one address builder");
        assert_eq!(block.matches("docs-card-unavailable").count(), 0, "{path}");
        let lower = main_of(&html).to_lowercase();
        for gone in ["not yet available", "not published", "no file is published", "not built", "not yet built"] {
            assert!(!lower.contains(gone), "{path}: the page says `{gone}`");
        }
        for word in PROMISE_WORDS.iter().chain(["q1", "q2", "q3", "q4", "2027", "2028"].iter()) {
            assert!(
                !lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == *word),
                "{path}: the page says `{word}`, and it promises no date"
            );
        }
        // the names of the files are the ones the other tools use: <Name>-<system>-<cpu>.<tar.gz or zip>
        for file in tool.files.values() {
            assert!(file.ends_with(".tar.gz") || file.ends_with(".zip"), "{file}");
        }
    }
}

#[test]
fn page_proxy_shows_the_diagram_of_the_pages_page_in_its_band_and_only_there() {
    let html = written("/pages/proxy");
    let svg = product_page::sharedot_hero_svg();
    assert_eq!(html.matches(svg.as_str()).count(), 1, "the one drawing of the product page, byte for byte");
    assert_eq!(html.matches("class=\"pages-hero-svg\"").count(), 1);
    assert_eq!(html.matches("class=\"pf-media-diagram\"").count(), 1, "one diagram on the page");
    // it is in the band: between the start of the band and the end of its section, in the container of the title
    let band_start = html.find("<section class=\"hero\"").expect("the band");
    let band_end = band_start + html[band_start..].find("</section>").unwrap();
    let band = &html[band_start..band_end];
    assert!(band.contains("<div class=\"pf-media-diagram\">") && band.contains(svg.as_str()), "the diagram is in the band: {band}");
    assert!(band.find("hero-content").unwrap() < band.find("pf-media-diagram").unwrap(), "the title block first, the drawing in the right column");
    assert!(band.contains("class=\"btn btn-primary app-main\" href=\"#downloads\">Download</a>"), "the button stays");
    // the diagram is the markup of the band of /pages, and the body of the page holds no second copy
    let pages = product_page::hero_diagram_html(Some("sharedot_mesh"));
    assert!(band.contains(pages.as_str()), "the same markup as the band of /pages");
    let body = &html[band_end..];
    for gone in ["pf-media-diagram", "pages-hero-svg", "pf-tool-preview", "pf-hero-media", "<svg class=\"pages-hero-svg\""] {
        assert!(!body.contains(gone), "the body of the page has no `{gone}`");
    }
    // no other tool page has a diagram, and the page says nothing about a screenshot to come
    for path in ["/ci/ctl", "/storage/ctl", "/apps/drive/server"] {
        assert!(!written(path).contains("pages-hero-svg"), "{path}");
    }
    assert!(!main_of(&html).to_lowercase().contains("screenshot"), "no words about a picture to come");
    // the page links the landing sheet, which has the rule of the band picture, and the common sheet has no rule of a second block
    assert!(html.contains("href=\"/ui-landing.css\""));
    let landing = LANDING;
    assert!(landing.contains(".hero .pf-media-diagram {"), "the rule of the picture in the band");
    let css = FLORA;
    assert!(!css.contains(".pf-tool-preview"), "the rule of the small drawing under the band is gone");
}

#[test]
fn every_page_with_a_picture_in_its_band_has_it_in_the_container_of_the_band() {
    // The picture is the right column of `.hero .container`; one shared rule places it. A page that held it in a block under
    // the band is the page that floated it in the middle of the page.
    for tool in embedded() {
        if tool.preview.is_none() {
            continue;
        }
        let html = written(&tool.path);
        let band_start = html.find("<section class=\"hero\"").expect("the band");
        let band_end = band_start + html[band_start..].find("</section>").unwrap();
        assert!(html[band_start..band_end].contains("pf-media-diagram"), "{}", tool.path);
        assert!(!html[band_end..].contains("pf-media-diagram"), "{}", tool.path);
    }
}

#[test]
fn the_three_tool_pages_have_the_beta_banner_of_their_product_with_the_notify_button() {
    for (path, product, id) in [("/storage/ctl", "storage", "storage-ctl"), ("/ci/ctl", "ci", "ci-ctl"), ("/pages/proxy", "pages", "pages-proxy")] {
        let html = written(path);
        assert!(html.contains(&format!("<div class=\"fl-beta\" role=\"region\" aria-label=\"Beta notice\" data-beta=\"{product}\">")), "{path}");
        assert!(html.contains("<span>Product still in Beta:</span>"), "{path}");
        assert!(html.contains(&format!("data-notify=\"{product}\">Get notified</button>")), "{path}");
        assert!(html.contains(&format!("href=\"/notify.html?product={product}\"")), "{path}: the link without script");
        assert!(html.contains("<link rel=\"stylesheet\" href=\"/notify.css\">") && html.contains("<script src=\"/notify.js\" defer></script>"), "{path}");
        // the banner of the page is the one the menu gives the pages of its product
        let banner = site_nav::banner_html(&map(), id);
        assert!(html.contains(&banner), "{path}: the banner of the page is in it");
        assert_eq!(banner, site_nav::banner_html(&map(), product), "{path}: the same banner as the page of the product");
    }
}

#[test]
fn the_page_of_azctl_links_the_files_of_the_storage_release_with_the_one_url_builder() {
    let html = written("/storage/ctl");
    let content = server::Content::parse(&server::content_text()).unwrap();
    let settings = content.downloads.as_ref().unwrap();
    let azctl = content.download.iter().find(|d| d.label == "Download Azlin Control").unwrap();
    let mut want: Vec<String> = azctl.files.iter().map(|f| downloads::url(settings, &f.file)).collect();
    want.push(downloads::url(settings, "SHA256SUMS"));
    assert_eq!(tile_links(&html), want, "one link for each system, then the checksums");
    assert_eq!(
        headings(downloads_block(&html)),
        and_checksums(&["Linux x86-64", "macOS Apple Silicon", "macOS Intel", "Windows x86-64", "Android arm64 APK"])
    );
    assert!(!html.contains("docs-card-unavailable"), "the build knows the files; the deploy greys out the missing ones");
}

#[test]
fn the_page_of_azdrive_links_the_two_files_of_the_server_tools_release_exactly_as_the_list_has_them() {
    let html = written("/apps/drive/server");
    let list: serde_json::Value = serde_json::from_str(SERVER_BINARIES).unwrap();
    let urls: Vec<String> = list["binaries"].as_array().unwrap().iter().map(|b| b["url"].as_str().unwrap().to_string()).collect();
    assert_eq!(urls.len(), 2);
    for url in &urls {
        assert!(tile_links(&html).contains(url), "{url} is a tile of the page: {:?}", tile_links(&html));
    }
    assert_eq!(headings(downloads_block(&html)), and_checksums(&["Linux x86-64", "Linux arm64"]));
    let release = server_tools_release(SERVER_BINARIES).unwrap();
    assert!(
        html.contains(&format!(
            "<a class=\"docs-card\" href=\"{}\"><h4>SHA-256 of every file</h4><p class=\"docs-card-file\">server-binaries.json</p></a>",
            downloads::release_asset_url(SERVER_TOOLS_REPO, &release.tag, "server-binaries.json")
        )),
        "the checksums of the release"
    );
}

#[test]
fn the_release_of_the_server_tools_is_read_from_the_list_and_a_list_of_two_versions_is_refused() {
    let release = server_tools_release(SERVER_BINARIES).unwrap();
    assert_eq!(release.repo, "fschutt/azul");
    assert!(release.tag.starts_with("server-tools-"), "{}", release.tag);
    assert!(release.files.contains(&"azdrive-x86_64-unknown-linux-musl".to_string()));
    assert!(release.files.contains(&"azdrive-aarch64-unknown-linux-musl".to_string()));
    let two = r#"{"binaries":[{"name":"a","version":"1","target":"x"},{"name":"a","version":"2","target":"y"}]}"#;
    assert!(server_tools_release(two).unwrap_err().contains("two versions"));
    assert!(server_tools_release("{\"binaries\":[]}").unwrap_err().contains("no file"));
}

#[test]
fn a_file_the_release_does_not_have_fails_the_build_not_the_reader() {
    let mut azdrive = tool("/apps/drive/server");
    azdrive.files.insert("linux-x86_64".to_string(), "azdrive-nowhere".to_string());
    let release = server_tools_release(SERVER_BINARIES).unwrap();
    let error = page_html(&map(), &azdrive, Some(&release)).unwrap_err();
    assert!(error.contains("azdrive-nowhere") && error.contains("does not have it"), "{error}");
}

#[test]
fn a_system_the_tool_does_not_list_has_no_box_and_a_listed_one_without_a_file_has_the_grey_box() {
    let mut azdrive = tool("/apps/drive/server");
    azdrive.files.remove("linux-arm64");
    let release = server_tools_release(SERVER_BINARIES).unwrap();
    let html = page_html(&map(), &azdrive, Some(&release)).unwrap();
    let block = downloads_block(&html);
    assert_eq!(headings(block), and_checksums(&["Linux x86-64", "Linux arm64"]));
    assert_eq!(block.matches("docs-card-unavailable").count(), 1);
    assert!(!block.contains("macOS") && !block.contains("Windows"), "a server program has no box for a system it is not built for");
}

#[test]
fn the_grey_box_is_the_one_of_the_app_pages_and_of_the_deploy_script() {
    let b = unavailable_box_html("Linux x86-64");
    assert_eq!(
        b,
        "<div class=\"docs-card docs-card-unavailable\" role=\"group\" aria-disabled=\"true\"><h4>Linux x86-64</h4><p class=\"docs-card-file\">Not yet available</p></div>\n"
    );
    let script = include_str!("../../../scripts/prune_dead_release_links.py");
    assert!(script.contains("<div class=\"docs-card docs-card-unavailable\" role=\"group\" aria-disabled=\"true\">"));
}

// ---- unlisted ---------------------------------------------------------------------------------------

#[test]
fn the_three_tools_are_in_the_search_and_in_the_menus_of_their_product_and_not_in_the_sitemap_and_azdrive_is_in_none() {
    let m = map();
    let paths = paths();
    assert_eq!(paths.len(), 4);
    let sitemap = m.sitemap_xml(&[]);
    let search = m.search_json();
    for path in &paths {
        let listed = MENU_TOOLS.iter().any(|(_, _, href)| href == path);
        assert!(!sitemap.contains(&format!("{path}<")), "{path}: sitemap");
        assert_eq!(search.contains(&format!("\"{path}\"")), listed, "{path}: search index");
        assert_eq!(m.public_paths().contains(path), listed, "{path}: a page of the site map");
    }
    // the tabs, the flyovers and the drawer of every product page: each tool in the flyover of its product, and not azdrive
    for product in &m.products {
        let Some(home) = product.home() else { continue };
        let tabs = site_nav::tabs_html(&m, &home.id);
        let drawer = site_nav::drawer_html(&m, &home.id);
        for path in &paths {
            let own = MENU_TOOLS.iter().any(|(_, id, href)| *id == product.id && href == path);
            assert_eq!(flyover_of(&tabs, &product.id).contains(&format!("href=\"{path}\"")), own, "{path}: flyover of {}", product.id);
            let block = drawer_block_of(&drawer, &product.name);
            assert_eq!(block.contains(&format!("href=\"{path}\"")), own, "{path}: drawer block of {}", product.id);
        }
    }
    // the list of the apps
    let manifest = crate::dllgen::demo_apps::Manifest::embedded();
    let list = apps::index_html(&m, &manifest);
    assert!(!list.contains("/apps/drive/server"));
}

/// The flyover of the product `id` in the tabs: from its opening tag to the one of the next.
fn flyover_of<'a>(tabs: &'a str, id: &str) -> &'a str {
    let start = tabs.find(&format!("id=\"fly-{id}\"")).unwrap_or_else(|| panic!("no flyover of {id}"));
    let rest = &tabs[start..];
    let end = rest[1..].find("id=\"fly-").map_or(rest.len(), |e| e + 1);
    &rest[..end]
}

/// The block of the product called `name` in the drawer: from its group to the next one.
fn drawer_block_of<'a>(drawer: &'a str, name: &str) -> &'a str {
    let start = drawer.find(&format!("role=\"group\" aria-label=\"{name}\"")).unwrap_or_else(|| panic!("no block of {name}"));
    let rest = &drawer[start..];
    let end = rest[1..].find("<div class=\"fl-m\"").map_or(rest.len(), |e| e + 1);
    &rest[..end]
}

#[test]
fn the_sitemap_of_the_build_leaves_the_tool_pages_out_even_below_apps() {
    // what main.rs does with the pages it found below /apps
    let mut hidden = apps::hidden_paths();
    hidden.extend(paths());
    let mut listed = vec!["/apps/drive".to_string(), "/apps/drive/server".to_string(), "/apps/drive/docs".to_string()];
    listed.retain(|path| !apps::is_hidden_path(&hidden, path));
    assert_eq!(listed, ["/apps/drive", "/apps/drive/docs"]);
}

// ---- the buttons ------------------------------------------------------------------------------------

#[test]
fn the_product_pages_have_a_button_that_leads_to_the_page_of_their_tool_and_it_names_no_system() {
    let all = product_page::pages(&SiteMap::embedded());
    let button = |page: &str, label: &str, href: &str| {
        let html = &all.iter().find(|(p, _)| p == page).unwrap_or_else(|| panic!("{page}")).1;
        assert!(
            html.contains(&format!("<a class=\"btn btn-primary\" href=\"{href}\">{label}</a>")),
            "{page}: {label} -> {href}"
        );
    };
    button("pages", "Download Page Proxy", "/pages/proxy");
    button("ci", "Download Azlin CI", "/ci/ctl");
    // the Storage Server page is built from its own data
    let content = server::Content::parse(&server::content_text()).unwrap();
    let map = SiteMap::embedded();
    let storage = crate::docgen::storage_pages::server_page(map.product("storage").unwrap(), &content, "/storage/releases");
    assert!(storage.contains("<a class=\"btn btn-primary\" href=\"/storage/ctl\">Download Azlin Control</a>"), "{storage}");
    assert_eq!(path_of("storage").as_deref(), Some("/storage/ctl"));
    assert_eq!(path_of("pages").as_deref(), Some("/pages/proxy"));
    assert_eq!(path_of("ci").as_deref(), Some("/ci/ctl"));
}

#[test]
fn every_download_button_of_a_product_page_leads_to_a_tool_page_or_an_app_and_names_no_system() {
    let tools = paths();
    for data in product_page::embedded() {
        for button in &data.buttons {
            if button.label.starts_with("Download ") {
                assert!(!button.label.contains(" for "), "{}: {}", data.product, button.label);
                assert!(
                    tools.contains(&button.href) || button.href.starts_with("/apps/"),
                    "{}: `{}` leads to {}",
                    data.product,
                    button.label,
                    button.href
                );
            }
        }
    }
}

#[test]
fn where_it_fits_links_a_page_of_the_site() {
    let m = map();
    let known = m.public_paths();
    for tool in embedded() {
        if tool.docs.is_some() {
            // the page has no `Where it fits`: its band links the documentation, which is a page of the site map
            let docs = tool.docs.as_deref().unwrap();
            assert!(known.contains(docs), "{}: `{docs}` is no page of the site map", tool.name);
            assert!(written(&tool.path).contains(&format!("<a href=\"{docs}\">Documentation</a>")), "{}: the link to the documentation", tool.name);
            continue;
        }
        let mut links = 0;
        let mut rest = tool.fits.as_str();
        while let Some(i) = rest.find("](/") {
            let from = i + 2;
            let end = rest[from..].find(')').unwrap();
            let href = &rest[from..from + end];
            assert!(known.contains(href), "{}: `{href}` is no page of the site map", tool.name);
            links += 1;
            rest = &rest[from + end..];
        }
        assert!(links >= 1, "{}: a link to the page of its product", tool.name);
        let product_home = m.product(&tool.product).unwrap().home().unwrap().path().to_string();
        let html = written(&tool.path);
        let fits = &html[html.find("<h2>Where it fits</h2>").unwrap()..];
        assert!(
            fits.contains(&format!("href=\"{product_home}\"")) || tool.product == "workspace" && fits.contains("href=\"/apps/drive\""),
            "{}: the page of its product is linked in `Where it fits`",
            tool.name
        );
    }
}

// ---- one address builder -----------------------------------------------------------------------------

#[test]
fn only_one_function_writes_the_address_of_a_release_file() {
    let own = include_str!("tool_pages.rs");
    let downloads = include_str!("storage_pages/downloads.rs");
    let code = |text: &str| -> usize {
        text.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| l.matches("releases/download/").count())
            .sum()
    };
    assert_eq!(code(own), 0, "tool_pages.rs builds no address of its own");
    assert_eq!(code(include_str!("release_downloads.rs")), 0, "release_downloads.rs asks the one function for the start of an address");
    assert_eq!(code(downloads), 1, "downloads.rs has the one place");
}

// ---- the deploy ----------------------------------------------------------------------------------------

#[test]
fn the_deploy_marks_the_missing_files_of_every_page_that_links_a_release_from_the_list_the_build_writes() {
    let yml = include_str!("../../../.github/workflows/rust.yml");
    let step = yml.split("- name: Mark the downloads of the releases that are not published yet").nth(1).expect("the step");
    // the step ends where the comment of the next step or the next step starts
    let end = ["\n      #", "\n      - name:"].iter().filter_map(|marker| step.find(marker)).min().unwrap();
    let step = &step[..end];
    assert!(step.contains("website/release-downloads.json"), "the list of releases and pages is the one the build writes: {step}");
    assert!(step.contains("--releases"), "{step}");
    assert!(step.contains("--missing-label \"Not yet available\""), "{step}");
    assert!(!step.contains(".html"), "no page is named in the workflow: the pages come from the list: {step}");
    assert!(!step.contains("website/storage") && !step.contains("website/pages") && !step.contains("website/ci/"), "{step}");
    let script = include_str!("../../../scripts/prune_dead_release_links.py");
    assert!(script.contains("--releases"), "the script reads the list");
}

/// The exact shape of a tile and of the tile of the checksums. scripts/test_prune_dead_release_links.py holds the same
/// text: the deploy reads it with a regular expression and rewrites it into the grey box.
#[test]
fn the_tile_and_the_tile_of_the_checksums_are_the_text_the_deploy_script_reads() {
    assert_eq!(
        tile_html("linux", "https://github.com/o/r/releases/download/t/AzX-linux-x86_64.tar.gz", "Linux x86-64", "AzX-linux-x86_64.tar.gz"),
        "<a class=\"docs-card\" data-os=\"linux\" href=\"https://github.com/o/r/releases/download/t/AzX-linux-x86_64.tar.gz\"><h4>Linux x86-64</h4><p class=\"docs-card-file\">AzX-linux-x86_64.tar.gz</p></a>\n"
    );
    let release = Release {
        repo: "o/r".to_string(),
        tag: "t".to_string(),
        checksums: "SHA256SUMS".to_string(),
        files: vec!["AzX-linux-x86_64.tar.gz".to_string(), "SHA256SUMS".to_string()],
    };
    assert_eq!(
        checksums_tile_html(&release),
        "<a class=\"docs-card\" href=\"https://github.com/o/r/releases/download/t/SHA256SUMS\"><h4>SHA-256 of every file</h4><p class=\"docs-card-file\">SHA256SUMS</p></a>\n"
    );
    assert_eq!(CHECKSUMS_HEADING, "SHA-256 of every file");
}

#[test]
fn the_checksums_are_one_more_tile_of_the_grid_of_the_systems_the_last_one_with_no_system_and_no_line_of_its_own() {
    for path in ["/ci/ctl", "/pages/proxy", "/storage/ctl", "/apps/drive/server"] {
        let html = written(path);
        let block = downloads_block(&html);
        // one grid, one tile of the checksums in it, after the tiles of the systems
        assert_eq!(block.matches("<div class=\"docs-card-grid\">").count(), 1, "{path}");
        assert_eq!(block.matches(CHECKSUMS_HEADING).count(), 1, "{path}: one tile of the checksums");
        let grid = &block[block.find("<div class=\"docs-card-grid\">").unwrap()..];
        let grid = &grid[..grid.find("</div>\n<script>").expect("the grid ends where the script of the page starts")];
        let last = &grid[grid.rfind("<a class=\"docs-card\"").unwrap()..];
        assert!(last.contains(CHECKSUMS_HEADING) && last.ends_with("</a>\n"), "{path}: the checksums are the last tile: {last}");
        // no system: the script of the page moves the tiles of the systems and leaves this one where it is
        assert!(!last.contains("data-os"), "{path}: {last}");
        assert_eq!(grid.matches("data-os").count(), grid.matches("<a class=\"docs-card\"").count() - 1, "{path}");
        // the line of the old page is gone, and the file is no link anywhere else on the page
        assert!(!html.contains("SHA-256 of every file:"), "{path}: the line of the checksums is gone");
        assert!(!block.contains("<p class=\"app-copy\">"), "{path}: no paragraph in the block of the downloads");
    }
    // a tool with no file has no tile of the checksums
    let none: Tool = toml::from_str::<Content>(MINIMAL).unwrap().tools.remove(0);
    assert!(!page_html(&map(), &none, None).unwrap().contains(CHECKSUMS_HEADING));
}

#[test]
fn the_releases_of_the_tools_are_the_ones_the_data_names() {
    let list = releases().unwrap();
    for tool in embedded() {
        match release_of(&tool).unwrap() {
            None => assert_eq!(tool.source, Source::None, "{}", tool.path),
            Some(release) => assert!(list.contains(&release), "{}: {release:?} is not in {list:?}", tool.path),
        }
    }
    let tags: Vec<&str> = list.iter().map(|r| r.tag.as_str()).collect();
    for tag in ["azlin-ci-latest", "page-proxy-latest"] {
        assert!(tags.contains(&tag), "{tag}: {tags:?}");
    }
    for release in &list {
        assert!(release.files.contains(&release.checksums), "{}: the file of the checksums is one of its files", release.tag);
    }
}

// ---- the tools in the menus, the footer and the hero ------------------------------------------------------

#[test]
fn the_three_tools_are_pages_of_their_product_in_the_group_about() {
    let m = map();
    for (id, product, href) in MENU_TOOLS {
        let product = m.product(product).unwrap_or_else(|| panic!("{product}"));
        let page = product.pages().find(|p| p.id == id).unwrap_or_else(|| panic!("{id}: no page in {}", product.id));
        assert_eq!(page.href, href, "{id}");
        assert!(page.noindex && !page.external && !page.planned, "{id}: carries noindex, is no link away");
        let group = product.groups.iter().find(|g| g.pages.iter().any(|p| p.id == id)).unwrap();
        assert_eq!(group.title, "About", "{id}");
        assert_eq!(product_page::tile_for(id), product_page::tile_for(&product.id), "{id}: the band has the pattern of its product");
    }
    // The menus follow the pages: the entry of the menu has the name of the tool on its page (2026-12-15). Each name is pinned on
    // its own, so a change of one is a change on purpose.
    for (id, product, menu_label, page_name) in [
        ("storage-ctl", "storage", "Azlin Control", "Azlin Control"),
        ("ci-ctl", "ci", "Azlin CI", "Azlin CI"),
        ("pages-proxy", "pages", "Page Proxy", "Page Proxy"),
    ] {
        let page = m.product(product).unwrap().pages().find(|p| p.id == id).unwrap();
        assert_eq!(page.title, menu_label, "{id}: the entry of the menu");
        assert_eq!(tool(&page.href).name, page_name, "{id}: the name on its page");
        let html = written(&page.href);
        assert!(html.contains(&format!("<h1 id=\"hero-heading\">{page_name}</h1>")), "{id}");
        assert!(html.contains(&format!("<title>{page_name} - Azlin</title>")), "{id}");
        // the words of the page, not the menu above it (filenames of the release keep their own prefix)
        let main = &html[html.find("<main").unwrap()..html.find("</main>").unwrap()];
        let prose = main.replace("AzPageProxy-", "");
        for gone in ["AzCtl is", "AzCI is", "AzPageProxy", "Control Plane", "PageProxy"] {
            assert!(!prose.contains(gone), "{id}: `{gone}` is not the name of the tool on its page");
        }
    }
    // no group "Server tools" in the map and none in any menu
    assert!(m.products.iter().all(|p| p.groups.iter().all(|g| g.title != "Server tools")));
    for active in ["workspace", "ci", "pages", "storage", "nowhere"] {
        assert!(!site_nav::tabs_html(&m, active).contains("Server tools"), "{active}: tabs");
        assert!(!site_nav::drawer_html(&m, active).contains("Server tools"), "{active}: drawer");
    }
    // the group of the Workspace has no entry of a tool
    assert!(m.product("workspace").unwrap().pages().all(|p| !MENU_TOOLS.iter().any(|(id, _, _)| *id == p.id)));
}

#[test]
fn the_flyover_and_the_drawer_of_a_product_link_its_tool_once_after_its_overview() {
    let m = map();
    for (_, product, href) in MENU_TOOLS {
        let name = m.product(product).unwrap().pages().find(|p| p.path() == href).expect("its entry").title.clone();
        let entry = format!("<li><a href=\"{href}\">{name}</a></li>\n");
        for active in ["workspace", product, "nowhere"] {
            let tabs = site_nav::tabs_html(&m, active);
            let fly = flyover_of(&tabs, product);
            assert_eq!(fly.matches(&entry).count(), 1, "{href}: once in the flyover ({active})");
            assert_eq!(tabs.matches(&entry).count(), 1, "{href}: in no other flyover ({active})");
            let overview = fly.find("<li><a href=\"/").unwrap();
            assert!(overview < fly.find(&entry).unwrap(), "{href}: after the overview");
            let drawer = site_nav::drawer_html(&m, active);
            assert_eq!(drawer.matches(&entry).count(), 1, "{href}: once in the drawer ({active})");
            let block = drawer_block_of(&drawer, &m.product(product).unwrap().name);
            assert!(block.contains(&entry), "{href}: in the block of its product ({active})");
        }
    }
}

#[test]
fn the_tabs_keep_the_short_labels_and_the_entries_have_one_rule() {
    let m = map();
    let products = m.public_products().len();
    let tabs = site_nav::tabs_html(&m, "ci");
    assert_eq!(tabs.matches("fl-tab\"").count(), products, "the tools are no tabs");
    assert_eq!(tabs.matches("<span class=\"fl-tab-long\">").count(), products);
    assert_eq!(tabs.matches("<span class=\"fl-tab-short\" aria-hidden=\"true\">").count(), products);
    for product in m.public_products() {
        assert!(tabs.contains(&format!("aria-label=\"{}\" aria-expanded", product.name)), "{}", product.id);
    }
    // the entries are the entries of every menu: the stylesheet underlines them under the pointer and the finger
    let css = FLORA;
    assert!(css.contains(".fl-fly a,\n.fl-fly a:visited,\n.mobile-menu li a,"), "the one rule of the entries");
    assert!(css.contains(".fl-m-group p {") && css.contains(".fl-fly-group p {"), "the title of a group");
}

#[test]
fn the_footer_keeps_its_paper_background_and_the_closing_band_wears_the_pattern_of_the_top_band() {
    let footer = crate::docgen::azlin_footer();
    assert!(!footer.contains("docs-footer-tools") && !footer.contains("Server tools"));
    assert!(!footer.contains("<ul") && !footer.contains("<nav"));
    assert!(footer.contains("A.M.D.G."), "the line of the project stays");
    // a footer is a footer on every kind of page: a product page and a tool page
    assert!(!written("/ci/ctl").contains("docs-footer-tools"));
    for (name, html) in product_page::pages(&SiteMap::embedded()) {
        assert!(html.contains("<footer role=\"contentinfo\" class=\"docs-footer\">"), "{name}");
        assert!(!html.contains("docs-footer-tools"), "{name}");
    }
    // the closing band joins the four rules of the top band; the footer has no pattern plumbing of its own
    let css = FLORA;
    assert!(css.contains(".hero::before,\n.ui-hero::before,\n.cta-band::after {"), "the figure layer");
    assert!(css.contains("html[data-tile] .hero::before,\nhtml[data-tile] .cta-band::after {"), "the tile layer");
    assert!(css.contains("html[data-tile=\"rauten\"] .hero::before,\nhtml[data-tile=\"rauten\"] .cta-band::after {"));
    assert!(css.contains(".ui-hero::before,\nhtml:has(.ui-hero) .cta-band::after {"));
    assert_eq!(css.matches(".cta-band::after").count(), 4, "the closing band is named in the four rules of the top band");
    assert!(!css.contains(".docs-footer::before") && !css.contains(".docs-footer .container"), "the footer has no pattern layer");
    assert!(!css.contains(".docs-footer-tools"), "the old block has no rule left");
    // the footer returns to its quiet paper ground and accent-coloured links
    let footer_rule = rule_of(css, "\n.docs-footer {");
    assert!(footer_rule.contains("background-color: var(--fl-desk);"), "{footer_rule}");
    assert!(footer_rule.contains("background-image: var(--fl-grain);"), "{footer_rule}");
    assert!(footer_rule.contains("color: var(--fl-soft1);"), "{footer_rule}");
    assert!(css.contains(".docs-footer a:visited { color: var(--color-accent); text-decoration: underline; }"));
    assert!(css.contains(".docs-footer a:hover { text-decoration-color: var(--color-accent); }"));
    // the words and actions of the closing band stand on the right; the phone rule still stacks full-width buttons
    let band_rule = rule_of(css, "\n.cta-band {");
    assert!(band_rule.contains("background: var(--fl-band);") && band_rule.contains("text-align: right;"), "{band_rule}");
    let actions_rule = rule_of(css, "\n.cta-band-actions {");
    assert!(actions_rule.contains("justify-content: flex-end;"), "{actions_rule}");
    let pages_cta = include_str!("../../page_cta.toml").split("[[cta]]").find(|entry| entry.contains("product = \"pages\"")).unwrap();
    assert!(!pages_cta.contains("cta_title"), "the Pages closing band has its buttons only: {pages_cta}");
}

#[test]
fn every_entry_of_a_tool_in_the_site_map_is_a_page_the_build_writes() {
    let m = map();
    let written_paths: Vec<String> = pages(&m)
        .expect("the pages of the tools")
        .into_iter()
        .map(|(p, _)| format!("/{p}"))
        .collect();
    for (_, _, href) in MENU_TOOLS {
        assert!(written_paths.contains(&href.to_string()), "{href}: no such page");
        assert!(paths().contains(&href.to_string()), "{href}");
    }
    // the build writes each page at both addresses, and the check of the finished tree finds both
    let dir = tempfile::tempdir().unwrap();
    for (_, _, href) in MENU_TOOLS {
        let page = dir.path().join(href.trim_matches('/'));
        std::fs::create_dir_all(&page).unwrap();
        std::fs::write(page.join("index.html"), "").unwrap();
    }
    let problems = m.verify_tree(dir.path());
    for (id, _, _) in MENU_TOOLS {
        assert!(!problems.iter().any(|p| p.contains(&format!("`{id}`"))), "{id}: {problems:?}");
    }
}

#[test]
fn no_page_has_a_line_about_a_server_tool_under_its_title() {
    let all = product_page::pages(&SiteMap::embedded());
    let content = server::Content::parse(&server::content_text()).unwrap();
    let storage = crate::docgen::storage_pages::server_page(map().product("storage").unwrap(), &content, "/storage/releases");
    let mut pages: Vec<(String, String)> = all;
    pages.push(("storage".to_string(), storage));
    for (page, html) in &pages {
        let from = html.find("<section class=\"hero\"").unwrap_or_else(|| panic!("{page}: no top band"));
        let rest = &html[from..];
        let top = &rest[..rest.find("</section>").unwrap()];
        assert!(!top.contains("hero-tool") && !top.contains("Server tool"), "{page}: {top}");
    }
    let css = FLORA;
    assert!(!css.contains(".hero-tool"), "the rule of the line is gone");
}

// ---- Azlin CI and Page Proxy: what the AzCI session's input says ------------------------------------------------

#[test]
fn the_page_of_azlin_ci_shows_the_command_with_no_os_flag_the_check_with_its_exit_code_and_no_windows_box() {
    let tool = tool("/ci/ctl");
    assert!(tool.usage.contains("azci run -- 'cargo test'"), "{}", tool.usage);
    assert!(!tool.usage.contains("--os") && !tool.usage.contains("azci nodes"), "the program has no --os flag and no `nodes` command: {}", tool.usage);
    assert!(tool.usage.contains("azci wait CODE") && tool.usage.contains("azci logs CODE --tail 50"), "a job has a code: {}", tool.usage);
    assert!(tool.usage.contains("azci check .github/workflows/rust.yml") && tool.usage.contains("echo $?"), "{}", tool.usage);
    assert!(tool.usage.contains("0, or 3 when a job cannot run"), "{}", tool.usage);
    assert!(tool.usage.contains("azci node ls"), "{}", tool.usage);
    assert_eq!(tool.platforms, ["linux-x86_64", "linux-arm64", "macos-arm64", "macos-x86_64"], "no Windows build is claimed");
    assert!(!tool.files.contains_key("windows-x86_64"));
    let html = written("/ci/ctl");
    assert!(!html.contains("Windows") && !html.contains("--os linux"), "{html}");
    // the one block of the page installs the program: the sections of WASM CI are on its product page, not here
    assert_eq!(tool.features.len(), 1, "{:?}", tool.features.iter().map(|f| &f.name).collect::<Vec<_>>());
    let install = &tool.features[0];
    assert_eq!(install.name, "Install with one command");
    assert_eq!(
        install.terminal,
        [
            "$ curl -fsSL ci.azlin.io/install.sh | bash",
            "$ irm ci.azlin.io/install.sh | iex",
            "$ curl -fsSLo install.sh ci.azlin.io/install.sh",
            "$ less install.sh",
            "$ bash install.sh",
        ],
        "the one-liner first, then the read-first form"
    );
    // the manual download stays below it, with the sudo that it needs
    assert!(tool.install.contains("sudo install azci /usr/local/bin/") && tool.install.contains("with sudo"), "{}", tool.install);
    assert!(!install.items.iter().any(|i| i.contains("sudo") && !i.contains("never uses sudo")), "the one-liner never uses sudo: {:?}", install.items);
    let band_end = html.find("</section>").unwrap();
    assert!(html[band_end..].contains("<section class=\"feature-section\" aria-label=\"Install with one command\">"), "the install block is under the band");
    assert!(html.find("Install with one command").unwrap() < html.find("<h2 id=\"downloads\">").unwrap(), "the one-liner comes before the downloads");
}

#[test]
fn page_proxy_is_the_band_the_install_block_the_downloads_and_the_link_to_the_documentation_and_nothing_else() {
    let tool = tool("/pages/proxy");
    assert!(tool.summary.starts_with("Page Proxy keeps your pages in memory and serves many sites from one computer."), "line 1: {}", tool.summary);
    assert_eq!(tool.docs.as_deref(), Some("/pages/proxy/docs"));
    // the first thing on the page is to install azproxy locally: the one-liner of the program, then the read-first form
    assert_eq!(tool.features.len(), 1, "the one block of Page Proxy installs it; the rest is in the documentation");
    assert_eq!(tool.features[0].name, "Install it locally");
    assert_eq!(
        tool.features[0].terminal,
        [
            "$ curl -fsSL proxy.azlin.io/install.sh | bash",
            "$ irm proxy.azlin.io/install.sh | iex",
            "$ curl -fsSLo install.sh proxy.azlin.io/install.sh",
            "$ less install.sh",
            "$ bash install.sh",
        ],
    );
    let html = written("/pages/proxy");
    assert!(html.contains(&format!("<p class=\"hero-subtitle\">{}</p>", esc(&tool.summary))), "the summary is under the title");
    // the band has the Download button and the link to the documentation under it
    let band_end = html.find("</section>").unwrap();
    let band = &html[..band_end];
    assert!(
        band.contains("href=\"#downloads\">Download</a></p>\n<p class=\"app-links\"><a href=\"/pages/proxy/docs\">Documentation</a></p>"),
        "{band}"
    );
    // the next section of the page is the install block, and the one after it is the downloads: no other block, no screen, no sentence
    let rest = &html[band_end..];
    let block_start = rest.find("<section").unwrap();
    assert!(
        rest[block_start..].starts_with("<section class=\"feature-section\" aria-label=\"Install it locally\">"),
        "{}",
        &rest[block_start..block_start + 200]
    );
    let block_end = block_start + rest[block_start..].find("</section>").unwrap() + "</section>".len();
    let after_block = &rest[block_end..];
    let section_start = after_block.find("<section").unwrap();
    assert!(after_block[section_start..].starts_with("<section class=\"app-section\">\n<div class=\"container\">\n<h2 id=\"downloads\">Downloads</h2>"), "{}", &after_block[section_start..section_start + 200]);
    let between = &after_block[..section_start];
    assert!(!between.contains("feature-section") && !between.contains("<h2"), "nothing between the install block and the downloads: {between}");
    let section_end = section_start + after_block[section_start..].find("</section>").unwrap();
    let after = &after_block[section_end..];
    assert!(!after.contains("feature-section") && !after.contains("<h2 class=\"feature-title\">"), "nothing under the downloads either");
    assert_eq!(main_of(&html).matches("<h2").count(), 2, "the headings of the page, below the title, are the install block and `Downloads`");
    assert!(!html.contains("pf-caption") && !html.contains("role=\"region\" aria-label=\"Screen:"), "no screen on the page");
    // the downloads are the boxes of the two systems and the tile of the checksums
    assert_eq!(headings(downloads_block(&html)), and_checksums(&["Linux x86-64", "Linux arm64"]));
}

#[test]
fn the_blocks_of_a_tool_have_the_limits_of_the_blocks_of_a_product_page() {
    let with = |feature: &str| broken(&format!("{MINIMAL}\n[[tool.feature]]\n{feature}\n"));
    assert!(with("name = \"A\"\ntext = \"One sentence.\"\nscreen = [\"Backends\", \"  main\"]").is_empty());
    let long = "word ".repeat(41);
    assert!(with(&format!("name = \"A\"\ntext = \"{}\"", long.trim())).iter().any(|p| p.contains("40 words")));
    assert!(with("name = \"A\"\ntext = \"One.\"\nscreen = [\"$ azci run\"]").iter().any(|p| p.contains("shows no command")));
    assert!(with("name = \"A\"\ntext = \"One.\"\ncaption = \"alone\"").iter().any(|p| p.contains("not readable")), "the caption of a screen is gone");
    assert!(with("name = \"A\"\ntext = \"One.\"\nterminal = [\"$ x\"]\nscreen = [\"y\"]").iter().any(|p| p.contains("one of code, terminal and screen")));
    assert!(with("name = \"A\"\ntext = \"One.\"\nstatus = \"planned\"").iter().any(|p| p.contains("not readable")), "a key the blocks do not have is refused");
}
