use super::*;
use crate::docgen::{apps, site_nav};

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

// ---- unlisted ---------------------------------------------------------------------------------------

// ---- the buttons ------------------------------------------------------------------------------------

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

// ---- Azlin CI and Page Proxy: what the AzCI session's input says ------------------------------------------------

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
