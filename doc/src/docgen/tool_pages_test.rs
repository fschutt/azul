use super::*;
use crate::docgen::{apps, product_page, site_nav};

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

/// The part of a page with the boxes of the systems: from the heading `Downloads` to `Install`.
fn downloads_block(html: &str) -> &str {
    let from = html.find("<h2 id=\"downloads\">").expect("the downloads heading");
    &html[from..from + html[from..].find("<h2>Install</h2>").expect("the install heading")]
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

fn broken(text: &str) -> Vec<String> {
    parse(text).err().unwrap_or_default()
}

const MINIMAL: &str = r#"
[[tool]]
path = "/ci/more"
product = "ci"
name = "Thing"
summary = "A thing. It does one job."
source = "none"
platforms = ["linux-x86_64"]
install = "Install it."
use = "Use it."
fits = "It fits."
"#;

/// The three server tools, in the order of the menus.
const SERVER_TOOL_PATHS: [&str; 3] = ["/storage/ctl", "/ci/ctl", "/pages/proxy"];
const SERVER_TOOL_NAMES: [&str; 3] = ["AzCtl", "AzCI", "AzPageProxy"];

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
    has(with("product = \"ci\"", "product = \"ci\"\nlights = \"no-such-page\""), "no page of the site map");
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
fn the_copy_of_every_page_is_short_and_has_the_three_parts() {
    for tool in embedded() {
        let words: usize = [&tool.summary, &tool.install, &tool.usage, &tool.fits]
            .iter()
            .map(|t| words_outside_code(t))
            .sum();
        assert!((80..=WORDS_MAX).contains(&words), "{}: {words} words", tool.name);
        let html = written(&tool.path);
        for heading in ["<h2>Install</h2>", "<h2>Use</h2>", "<h2>Where it fits</h2>"] {
            assert!(html.contains(heading), "{}: {heading}", tool.name);
        }
        assert!(html.contains("<pre><code class=\"language-bash\">") || tool.name == "AzPageProxy", "{}: the commands are code", tool.name);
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
        let id = tool.lights.clone().unwrap_or_else(|| m.product(&tool.product).unwrap().home().unwrap().id.clone());
        let lit = site_nav::orb_product(&m, &id).expect("the page belongs to a product");
        assert_eq!(lit.id, tool.product, "{}", tool.path);
        assert!(
            html.contains(&format!("data-accent=\"{}\" data-orb>", lit.accent)),
            "{}: the tab of {} is the lit one",
            tool.path,
            lit.name
        );
    }
}

#[test]
fn a_tool_with_no_published_file_shows_the_grey_box_for_every_system_and_promises_no_date() {
    for (path, systems) in [
        ("/pages/proxy", vec!["Linux x86-64", "Linux arm64"]),
        (
            "/ci/ctl",
            vec!["Linux x86-64", "Linux arm64", "macOS Apple Silicon", "macOS Intel", "Windows x86-64", "Android arm64 APK"],
        ),
    ] {
        let html = written(path);
        let block = downloads_block(&html);
        assert_eq!(headings(block), systems, "{path}: the fixed order of the systems");
        assert_eq!(block.matches("docs-card-unavailable").count(), systems.len(), "{path}");
        assert_eq!(block.matches("Not yet available").count(), systems.len(), "{path}");
        assert!(tile_links(&html).is_empty(), "{path}: no link to a file that does not exist");
        assert!(!html.contains("<a class=\"docs-card\""), "{path}: a grey box is no link, and no script moves it");
        assert!(!html.contains("SHA-256 of every file"), "{path}: no checksums line without a file");
        let main = &html[html.find("<section class=\"hero\"").unwrap()..];
        let main = &main[..main.find("<footer").unwrap_or(main.len())];
        let lower = main.to_lowercase();
        for word in PROMISE_WORDS.iter().chain(["q1", "q2", "q3", "q4", "2027", "2028"].iter()) {
            assert!(
                !lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == *word),
                "{path}: the page says `{word}`, and it promises no date"
            );
        }
    }
}

#[test]
fn the_page_of_azctl_links_the_files_of_the_storage_release_with_the_one_url_builder() {
    let html = written("/storage/ctl");
    let content = server::Content::parse(&server::content_text()).unwrap();
    let settings = content.downloads.as_ref().unwrap();
    let azctl = content.download.iter().find(|d| d.label == "Download AzCtl").unwrap();
    let want: Vec<String> = azctl.files.iter().map(|f| downloads::url(settings, &f.file)).collect();
    assert_eq!(tile_links(&html), want);
    assert_eq!(
        headings(downloads_block(&html)),
        ["Linux x86-64", "macOS Apple Silicon", "macOS Intel", "Windows x86-64", "Android arm64 APK"]
    );
    assert!(html.contains(&format!("href=\"{}\"", downloads::url(settings, "SHA256SUMS"))), "the checksums");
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
    assert_eq!(headings(downloads_block(&html)), ["Linux x86-64", "Linux arm64"]);
    let release = server_tools_release(SERVER_BINARIES).unwrap();
    assert!(
        html.contains(&format!(
            "href=\"{}\">server-binaries.json</a>",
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
    assert_eq!(headings(block), ["Linux x86-64", "Linux arm64"]);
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
fn a_tool_page_is_not_in_the_sitemap_the_search_or_the_list_of_apps_and_the_menus_link_only_the_three_server_tools() {
    let m = map();
    let paths = paths();
    assert_eq!(paths.len(), 4);
    let sitemap = m.sitemap_xml(&[]);
    let search = m.search_json();
    for path in &paths {
        assert!(!sitemap.contains(&format!("{path}<")), "{path}: sitemap");
        assert!(!search.contains(&format!("\"{path}\"")), "{path}: search index");
        assert!(!m.public_paths().contains(path), "{path}: a page of the site map");
    }
    // the tabs, the flyovers and the drawer of every product page: the three server tools, and not azdrive
    for product in &m.products {
        let Some(home) = product.home() else { continue };
        let nav = format!("{}{}{}", site_nav::tabs_html(&m, &home.id), site_nav::drawer_html(&m, &home.id), site_nav::banner_html(&m, &home.id));
        for path in &paths {
            assert_eq!(
                nav.contains(&format!("href=\"{path}\"")),
                SERVER_TOOL_PATHS.contains(&path.as_str()),
                "{path}: in the navigation of {}",
                product.id
            );
        }
    }
    // the list of the apps
    let manifest = crate::dllgen::demo_apps::Manifest::embedded();
    let list = apps::index_html(&m, &manifest, &Default::default());
    assert!(!list.contains("/apps/drive/server"));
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
    button("pages", "Download AzPageProxy", "/pages/proxy");
    button("ci", "Download AzCI", "/ci/ctl");
    // the Storage Server page is built from its own data
    let content = server::Content::parse(&server::content_text()).unwrap();
    let map = SiteMap::embedded();
    let storage = crate::docgen::storage_pages::server_page(map.product("storage").unwrap(), &content, "/storage/releases");
    assert!(storage.contains("<a class=\"btn btn-primary\" href=\"/storage/ctl\">Download AzCtl</a>"), "{storage}");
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
    assert_eq!(code(downloads), 1, "downloads.rs has the one place");
}

// ---- the deploy ----------------------------------------------------------------------------------------

#[test]
fn the_deploy_marks_the_missing_files_of_the_azctl_page_and_the_storage_pages_only() {
    let yml = include_str!("../../../.github/workflows/rust.yml");
    let step = yml.split("Mark the Storage Server downloads that are not published yet").nth(1).expect("the step");
    let step = &step[..step.find("- name:").unwrap()];
    assert!(step.contains("website/storage/ctl.html website/storage/ctl/index.html"), "{step}");
    assert!(step.contains("--missing-label \"Not yet available\""), "{step}");
}

// ---- the server tools in the menus, the footer and the hero ----------------------------------------------

#[test]
fn the_server_tools_are_azctl_azci_and_azpageproxy_with_plain_names_and_the_address_of_their_page() {
    let tools = server_tools();
    assert_eq!(tools.title, "Server tools");
    let links: Vec<(&str, &str)> = tools.links.iter().map(|l| (l.name.as_str(), l.href.as_str())).collect();
    assert_eq!(links, SERVER_TOOL_NAMES.iter().copied().zip(SERVER_TOOL_PATHS.iter().copied()).collect::<Vec<_>>());
    // the site map the menus are drawn from carries the same links
    assert_eq!(map().server_tools, tools);
    // a map from the file alone has none, so a test map has the menus it always had
    assert!(SiteMap::embedded().server_tools.links.is_empty());
}

#[test]
fn every_flyover_and_the_drawer_end_with_the_group_server_tools_with_the_three_links() {
    let m = map();
    let products = m.public_products().len();
    let group = |class: &str| {
        let items: String = SERVER_TOOL_PATHS
            .iter()
            .zip(SERVER_TOOL_NAMES)
            .map(|(href, name)| format!("<li><a href=\"{href}\">{name}</a></li>\n"))
            .collect();
        format!("<div class=\"{class}\"><p aria-hidden=\"true\">Server tools</p>\n<ul aria-label=\"Server tools\">\n{items}</ul></div>\n")
    };
    for active in ["workspace", "ci", "pages", "storage", "nowhere"] {
        let tabs = site_nav::tabs_html(&m, active);
        assert_eq!(tabs.matches(&group("fl-fly-group")).count(), products, "{active}: one group in every flyover");
        // the group is the last one of its flyover
        assert_eq!(tabs.matches("</ul></div>\n</div>\n</div>\n</li>").count(), products, "{active}");
        let drawer = site_nav::drawer_html(&m, active);
        assert_eq!(drawer.matches(&group("fl-m-group")).count(), 1, "{active}: once in the drawer");
        assert!(drawer.contains("<div class=\"fl-m\" role=\"group\" aria-label=\"Server tools\">"), "{active}");
    }
}

#[test]
fn the_group_does_not_add_a_tab_and_the_tabs_keep_the_short_labels() {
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
    let css = include_str!("../../templates/flora.css");
    assert!(css.contains(".fl-fly a,\n.fl-fly a:visited,\n.mobile-menu li a,"), "the one rule of the entries");
    assert!(css.contains(".fl-m-group p {") && css.contains(".fl-fly-group p {"), "the title of a group");
}

#[test]
fn the_footer_links_the_three_tools_once_and_the_pages_carry_it() {
    let footer = crate::docgen::azlin_footer();
    assert_eq!(footer.matches("<nav class=\"docs-footer-tools\" aria-label=\"Server tools\">").count(), 1);
    assert!(footer.contains("<span class=\"docs-footer-label\" aria-hidden=\"true\">Server tools</span>"));
    for (href, name) in SERVER_TOOL_PATHS.iter().zip(SERVER_TOOL_NAMES) {
        assert_eq!(footer.matches(&format!("<li><a href=\"{href}\">{name}</a></li>")).count(), 1, "{href}");
    }
    assert!(!footer.contains("/apps/drive/server"), "azdrive is not one of the three");
    assert!(footer.contains("A.M.D.G."), "the line of the project stays");
    assert!(footer.find("docs-footer-tools").unwrap() < footer.find("A.M.D.G.").unwrap());
    // a footer is a footer on every kind of page: a product page, an app page, a tool page
    assert!(written("/ci/ctl").contains("<nav class=\"docs-footer-tools\""));
    for (name, html) in product_page::pages(&SiteMap::embedded()) {
        assert!(html.contains("<nav class=\"docs-footer-tools\""), "{name}");
    }
    // the same list any band of links can use (the bottom band of the front page)
    let list = links_html(&server_tools());
    assert_eq!(list.matches("<li>").count(), 3);
    assert!(footer.contains(&list));
    let css = include_str!("../../templates/flora.css");
    assert!(css.contains(".docs-footer-tools {") && css.contains(".docs-footer-label {"));
}

#[test]
fn every_link_of_the_server_tools_points_at_a_page_the_build_writes() {
    let m = map();
    let written_paths: Vec<String> = pages(&m)
        .expect("the pages of the tools")
        .into_iter()
        .map(|(p, _)| format!("/{p}"))
        .collect();
    for link in &m.server_tools.links {
        assert!(written_paths.contains(&link.href), "{} -> {}: no such page", link.name, link.href);
        assert!(paths().contains(&link.href), "{}", link.href);
    }
    // the build writes each page at both addresses, and the check of the finished tree finds both
    let dir = tempfile::tempdir().unwrap();
    for link in &m.server_tools.links {
        let page = dir.path().join(link.href.trim_matches('/'));
        std::fs::create_dir_all(&page).unwrap();
        std::fs::write(page.join("index.html"), "").unwrap();
    }
    let problems = m.verify_tree(dir.path());
    assert!(!problems.iter().any(|p| p.contains("server tool")), "{problems:?}");
}

#[test]
fn the_hero_of_the_storage_ci_and_pages_pages_has_one_line_with_the_link_of_their_tool_and_no_other_page_has_one() {
    let line = |href: &str, name: &str| format!("<p class=\"hero-tool\">Server tool: <a href=\"{href}\">{name}</a></p>\n");
    for (product, href, name) in [("ci", "/ci/ctl", "AzCI"), ("pages", "/pages/proxy", "AzPageProxy"), ("storage", "/storage/ctl", "AzCtl")] {
        assert_eq!(hero_line_html(product), line(href, name), "{product}");
    }
    assert!(hero_line_html("workspace").is_empty(), "azdrive is no menu tool");
    assert!(hero_line_html("ui").is_empty());
    let all = product_page::pages(&SiteMap::embedded());
    let hero = |html: &str| {
        let from = html.find("<section class=\"hero\"").unwrap();
        let rest = &html[from..];
        rest[..rest.find("</section>").unwrap()].to_string()
    };
    for (page, href, name, button) in [
        ("ci", "/ci/ctl", "AzCI", "Download AzCI"),
        ("pages", "/pages/proxy", "AzPageProxy", "Download AzPageProxy"),
    ] {
        let html = &all.iter().find(|(p, _)| p == page).unwrap_or_else(|| panic!("{page}")).1;
        let top = hero(html);
        assert_eq!(top.matches("hero-tool").count(), 1, "{page}");
        assert!(top.contains(&line(href, name)), "{page}: {top}");
        assert!(top.contains(&format!(">{button}</a>")), "{page}: the button stays");
        assert!(top.find("app-actions").unwrap() < top.find("hero-tool").unwrap(), "{page}: the line is under the buttons");
        assert!(top.find("hero-subtitle").unwrap() < top.find("app-actions").unwrap(), "{page}: the text is above the buttons");
    }
    for (page, html) in &all {
        // the page of the Storage Server is written by `storage_pages`, which has its own test below
        if !["ci", "pages", "storage"].contains(&page.as_str()) {
            assert!(!hero(html).contains("hero-tool"), "{page}");
        }
    }
    let content = server::Content::parse(&server::content_text()).unwrap();
    let storage = crate::docgen::storage_pages::server_page(map().product("storage").unwrap(), &content, "/storage/releases");
    let top = hero(&storage);
    assert!(top.contains(&line("/storage/ctl", "AzCtl")), "{top}");
    assert!(top.contains(">Download AzCtl</a>"), "the button stays");
    assert!(top.find("btn-primary").unwrap() < top.find("hero-tool").unwrap(), "the line is under the buttons");
    let css = include_str!("../../templates/flora.css");
    assert!(css.contains(".hero .hero-tool {"));
}

#[test]
fn the_words_of_the_menus_are_checked_and_a_product_has_at_most_one_tool_in_them() {
    let menu = |title: &str, line: &str| format!("[menu]\ntitle = \"{title}\"\nline = \"{line}\"\n");
    let listed = MINIMAL.replace("source = \"none\"", "source = \"none\"\nmenu = true");
    let ok = format!("{}{listed}", menu("Server tools", "Server tool"));
    assert!(broken(&ok).is_empty(), "{:?}", broken(&ok));
    let has = |text: String, words: &str| {
        let problems = broken(&text);
        assert!(problems.iter().any(|p| p.contains(words)), "{words}: {problems:?}");
    };
    has(format!("{}{listed}", menu("The tools of the server side", "Server tool")), "the title is one to three words");
    has(format!("{}{listed}", menu("Server tools", "")), "the line is one to three words");
    has(listed.clone(), "the title is one to three words");
    let twice = listed.clone() + &listed.replace("/ci/more", "/ci/other").replace("Thing", "Other");
    has(format!("{}{twice}", menu("Server tools", "Server tool")), "has another tool in the menus");
    // a file with no tool in the menus needs no words
    assert!(broken(MINIMAL).is_empty());
}
