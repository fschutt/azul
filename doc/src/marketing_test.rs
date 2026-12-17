use super::*;

#[test]
fn no_argument_leaves_both_folders_to_the_defaults() {
    assert_eq!(parse_args(&[]).unwrap(), Options::default());
}

#[test]
fn the_site_and_the_checkout_are_read_in_any_order() {
    let options = parse_args(&["--checkout", "/work/azul", "--site", "/work/site"]).unwrap();
    assert_eq!(options.site, Some(PathBuf::from("/work/site")));
    assert_eq!(options.checkout, Some(PathBuf::from("/work/azul")));
}

#[test]
fn the_pages_of_the_documentation_are_written_only_when_asked_for() {
    assert!(!parse_args(&["--site", "s"]).unwrap().with_docs);
    let options = parse_args(&["--with-docs", "--site", "s"]).unwrap();
    assert!(options.with_docs);
    assert_eq!(options.site, Some(PathBuf::from("s")));
}

#[test]
fn an_unknown_argument_is_refused_with_the_usage() {
    let problem = parse_args(&["--out", "x"]).unwrap_err();
    assert!(problem.contains("unknown argument `--out`"), "{problem}");
    assert!(problem.contains("usage: azul-doc marketing"), "{problem}");
}

#[test]
fn a_flag_without_its_folder_is_refused() {
    let problem = parse_args(&["--site"]).unwrap_err();
    assert!(problem.contains("`--site` needs a folder"), "{problem}");
}

#[test]
fn a_flag_given_twice_is_refused() {
    let problem = parse_args(&["--site", "a", "--site", "b"]).unwrap_err();
    assert!(problem.contains("`--site` is given twice"), "{problem}");
}

/// The checkout the tests run in, and the site written from it.
fn written_site() -> (tempfile::TempDir, Vec<PathBuf>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let api_data = crate::load_api_json(&root.join("api.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pages = write_site(&root, dir.path(), &api_data, &settings::ToolSettings::default()).unwrap();
    (dir, pages)
}

#[test]
fn the_home_page_and_the_pages_of_the_products_are_written() {
    let (dir, pages) = written_site();
    for name in ["index.html", "ci/index.html", "sdk/index.html", "storage/index.html", "pages/index.html"] {
        let file = dir.path().join(name);
        assert!(pages.contains(&file), "{name} is not in the list of the pages written");
        assert!(file.is_file(), "{name} is not written");
    }
    // the files that are only copied, and the icon that is drawn
    for name in ["flora.css", "site-nav.js", "logo.svg", "notify.js", "storage-pages.css"] {
        assert!(dir.path().join(name).is_file(), "{name} is not copied");
    }
    assert!(dir.path().join("favicon.ico").is_file(), "favicon.ico is not written");
}

#[test]
fn every_page_with_the_navigation_has_one_theme_script_and_one_script_that_closes_the_drawer() {
    let (_dir, pages) = written_site();
    let mut checked = 0;
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let html = fs::read_to_string(page).unwrap_or_else(|e| panic!("{}: {e}", page.display()));
        if !html.contains("<nav class=\"navbar\"") {
            continue;
        }
        checked += 1;
        let name = page.display();
        assert_eq!(html.matches("localStorage.getItem('flora-theme')").count(), 1, "the theme script of {name}");
        assert_eq!(html.matches("document.querySelectorAll('.mobile-menu a, .nav-links a')").count(), 1, "the drawer script of {name}");
        assert!(!html.contains("THEME-BOOT"), "{name}");
    }
    assert!(checked >= 10, "only {checked} pages with the navigation");
}

#[test]
fn the_deploy_and_the_writer_of_the_site_copy_the_same_brand_files() {
    // Two places write the logo and the icon of the site to the root: `dllgen/deploy.rs` for the deploy and
    // `marketing.rs` for the site build. Each keeps its own copy of the names, so a name that changes in one
    // place and not in the other fails here. Both draw the icon with `favicon::ico`.
    let deploy = include_str!("dllgen/deploy.rs");
    let writer = include_str!("marketing.rs");
    let templates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
    let copy = "templates_dir.join(\"logo.svg\")";
    assert!(deploy.contains(copy), "dllgen/deploy.rs does not copy logo.svg");
    assert!(writer.contains(copy), "marketing.rs does not copy logo.svg");
    assert!(templates.join("logo.svg").is_file(), "doc/templates/logo.svg is missing");
    for (name, text) in [("dllgen/deploy.rs", deploy), ("marketing.rs", writer)] {
        assert!(text.contains("join(\"favicon.ico\")") && text.contains("favicon::ico()"), "{name} does not draw favicon.ico");
        assert!(!text.contains("templates_dir.join(\"favicon.ico\")"), "{name} copies an old favicon.ico");
    }
    assert!(!templates.join("favicon.ico").exists(), "doc/templates/favicon.ico is drawn now, not kept");
}

#[test]
fn the_blog_is_written_at_the_root_and_the_old_addresses_forward_to_it() {
    let (dir, pages) = written_site();
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    for name in ["blog.html", "blog/index.html"] {
        assert!(pages.contains(&dir.path().join(name)), "{name} is not in the list of the pages written");
        assert!(read(name).contains("<h1>Blog</h1>"), "{name}");
    }
    for post in docgen::blog::get_blog_list() {
        // the post is at its address without the date
        for name in [format!("blog/{}.html", post.slug), format!("blog/{}/index.html", post.slug)] {
            assert!(pages.contains(&dir.path().join(&name)), "{name} is not in the list of the pages written");
            assert!(read(&name).contains(&post.title), "{name}");
        }
        // both old addresses of the post forward to it: the one below /ui and the one with the date
        for name in [
            format!("ui/blog/{}.html", post.file_name),
            format!("ui/blog/{}/index.html", post.file_name),
            format!("blog/{}.html", post.file_name),
            format!("blog/{}/index.html", post.file_name),
        ] {
            let stub = read(&name);
            let to = format!("/blog/{}", post.slug);
            assert!(stub.contains(&format!("http-equiv=\"refresh\" content=\"0; url={to}\"")), "{name}: {stub}");
            assert!(stub.contains(&format!("<link rel=\"canonical\" href=\"{to}\">")) && stub.contains("noindex"), "{name}: {stub}");
            assert!(!stub.contains("<h1>") && !stub.contains(&post.title), "{name} is a small page, not a copy of the post");
        }
    }
    // the index of the old address forwards by the site map
    for name in ["ui/blog.html", "ui/blog/index.html"] {
        assert!(read(name).contains("url=/blog"), "{name}");
    }
    // the front page lists it in the menu below the FAQ
    let front = read("index.html");
    assert!(front.find(">FAQ</a>").unwrap() < front.find("href=\"/blog\"").unwrap());
    assert!(!front.contains("/ui/blog"));
}

#[test]
fn the_sitemap_and_the_search_index_know_the_post_at_its_address_only() {
    let (dir, _) = written_site();
    let listed = docgen::blog::listed_paths(&dir.path().join("blog"));
    assert_eq!(listed, ["/blog/hello-world"]);
    let map = docgen::apps::site_map();
    let sitemap = map.sitemap_xml(&listed);
    assert!(sitemap.contains("/blog/hello-world</loc>"), "{sitemap}");
    assert!(!sitemap.contains("2025-12-13-hello-world"), "the dated address is in the sitemap");
    assert!(!map.search_json().contains("2025-12-13-hello-world"));
    // no link of any page of the blog and no entry of the menu has the date in it
    for name in ["blog/index.html", "blog/hello-world/index.html", "index.html"] {
        let html = fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(!html.contains("blog/2025-12-13"), "{name} links the dated address");
    }
    // the pages name this site by a path, never by its full address
    assert!(docgen::site_urls::lint(dir.path()).iter().all(|line| !line.starts_with("blog/")), "{:?}", docgen::site_urls::lint(dir.path()));
    // the video of the post is the frame of the player, and the site has no script of its own for it
    assert!(!dir.path().join("embed.js").exists(), "embed.js is written");
    let post = fs::read_to_string(dir.path().join("blog/hello-world/index.html")).unwrap();
    assert!(!post.contains("/embed.js"), "{post}");
    assert_eq!(post.matches("<iframe src=\"https://www.youtube-nocookie.com/embed/kWL0ehf4wwI\" title=\"").count(), 1, "the video of the post is a frame");
}

#[test]
fn the_icons_of_the_products_are_written_and_the_pages_link_them() {
    let (dir, _) = written_site();
    for product in docgen::apps::site_map().products.iter().map(|p| p.id.clone()) {
        assert!(dir.path().join(format!("favicons/{product}.svg")).is_file(), "{product}.svg");
        for size in docgen::favicon::SIZES {
            let file = dir.path().join(format!("favicons/{product}-{size}.png"));
            assert!(fs::read(&file).unwrap().starts_with(b"\x89PNG"), "{}", file.display());
        }
    }
    // the blog belongs to no product: its orb has the three files, and its pages link them
    assert!(dir.path().join("favicons/blog.svg").is_file(), "blog.svg");
    for size in docgen::favicon::SIZES {
        let file = dir.path().join(format!("favicons/blog-{size}.png"));
        assert!(fs::read(&file).unwrap().starts_with(b"\x89PNG"), "{}", file.display());
    }
    for name in ["blog/index.html", "blog/hello-world/index.html"] {
        let html = fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(html.contains("href=\"/favicons/blog.svg\""), "{name}");
        assert!(html.contains("href=\"/favicons/blog-180.png\""), "{name}");
        assert!(!html.contains("favicon.ico"), "{name}");
    }
    assert!(dir.path().join("favicon.ico").is_file(), "the default icon stays for a page of no product");
    for (name, product) in [("index.html", "workspace"), ("ci/index.html", "ci"), ("pages/index.html", "pages"), ("storage/index.html", "storage")] {
        let html = fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(html.contains(&format!("href=\"/favicons/{product}.svg\"")), "{name}");
        assert!(!html.contains("favicon.ico"), "{name}");
    }
}

#[test]
fn the_pages_of_the_tools_are_written_at_both_addresses_with_noindex() {
    let (dir, pages) = written_site();
    for path in ["ci/ctl", "pages/proxy", "storage/ctl", "apps/drive/server"] {
        for name in [format!("{path}.html"), format!("{path}/index.html")] {
            let file = dir.path().join(&name);
            assert!(pages.contains(&file), "{name} is not in the list of the pages written");
            let html = fs::read_to_string(&file).unwrap();
            assert!(html.contains("<meta name=\"robots\" content=\"noindex\">"), "{name}");
        }
    }
}

#[test]
fn no_page_keeps_a_marker_of_its_template() {
    let (_dir, pages) = written_site();
    assert!(!pages.is_empty());
    for page in pages {
        let html = fs::read_to_string(&page).unwrap();
        for marker in ["<!-- NAV -->", "<!-- FOOTER -->", "<!-- APP_CARDS -->", "<!-- HEAD -->", "<!-- FAVICON -->", "@FAVICON@"] {
            assert!(!html.contains(marker), "{} keeps {marker}", page.display());
        }
    }
}

#[test]
fn every_page_is_written_at_both_addresses_with_the_same_bytes() {
    let (_dir, pages) = written_site();
    assert!(!pages.is_empty());
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let name = page.file_name().unwrap().to_string_lossy().to_string();
        if name == "index.html" {
            continue;
        }
        let twin = page.with_extension("").join("index.html");
        assert!(pages.contains(&twin), "{} has no twin in the list", page.display());
        assert_eq!(fs::read(page).unwrap(), fs::read(&twin).unwrap(), "{}", page.display());
    }
}

#[test]
fn the_list_of_what_is_not_done_names_the_ui_pages_and_the_code() {
    let all = NOT_DONE.join("\n");
    assert!(all.contains("/ui"), "{all}");
    assert!(all.contains("code"), "{all}");
    assert!(all.contains("codegen"), "{all}");
}

#[test]
fn a_relative_folder_is_relative_to_where_the_command_was_started() {
    let start = Path::new("/work/azul");
    assert_eq!(resolve(Path::new("doc/target/local-site"), Some(start)), Path::new("/work/azul/doc/target/local-site"));
    assert_eq!(resolve(Path::new("/other/site"), Some(start)), Path::new("/other/site"), "an absolute folder stays");
    assert_eq!(resolve(Path::new("site"), None), Path::new("site"), "no start folder: as given");
}

#[test]
fn the_home_template_has_the_hero_actions_marker_and_the_suite_section_above_the_apps() {
    // the words of the template are keys: the page as English reads them
    let template = crate::l10n::fill(include_str!("../templates/azlin-index.template.html"));
    assert_eq!(template.matches("<!-- HERO_ACTIONS -->").count(), 1);
    assert_eq!(template.matches("<!-- SUITE_SECTION -->").count(), 1);
    assert!(template.find("class=\"hero\"").unwrap() < template.find("<!-- HERO_ACTIONS -->").unwrap());
    assert!(template.find("<!-- HERO_ACTIONS -->").unwrap() < template.find("<!-- SUITE_SECTION -->").unwrap());
    assert!(template.find("<!-- SUITE_SECTION -->").unwrap() < template.find("id=\"apps\"").unwrap());
    // the section of the apps has the words of the owner, one heading and one label that say the same
    assert!(template.contains("<h2 id=\"suite-heading\">Discover the<br>Azlin Apps</h2>"));
    assert!(template.contains("aria-label=\"Discover the Azlin Apps\""));
    assert!(!template.contains("Inside Azlin Workspace"));
    // it is no longer the first section after the hero: the section of the suite is
    let apps_tag = &template[template.find("<section class=\"features-section").unwrap()..];
    assert!(!apps_tag[..apps_tag.find('>').unwrap()].contains("first-content-section"), "{apps_tag}");
}

#[test]
fn the_home_page_links_the_workspace_app_from_the_hero_and_shows_its_section_above_the_apps() {
    let (dir, _) = written_site();
    let html = std::fs::read_to_string(dir.path().join("index.html")).unwrap();
    assert!(!html.contains("<!-- HEAD -->") && !html.contains("<!-- HERO_ACTIONS -->") && !html.contains("<!-- SUITE_SECTION -->"), "a marker is left");
    let hero_from = html.find("<section class=\"hero\"").unwrap();
    let hero_end = hero_from + html[hero_from..].find("</section>").unwrap();
    let hero = &html[hero_from..hero_end];
    if let Some(suite) = docgen::apps::site_map().suite_app() {
        assert!(hero.contains(&format!("href=\"/apps/{}\"", suite.slug)), "{hero}");
        assert!(hero.contains("class=\"app-web\""), "the hero carries the Web link: {hero}");
        assert!(!hero.contains("Get notified"), "hero links the product page instead of Get notified: {hero}");
        // the section of the app is between the hero and the apps, with the link to its page
        let at = html.find("suite-section").expect("the section of the suite");
        assert!(hero_end < at && at < html.find("id=\"apps\"").unwrap(), "{html}");
        // the heading is the name as plain text, the button under the lede leads to the page of the app
        let title = format!("<h2 class=\"suite-title\">{} <span class=\"pill\">Beta</span></h2>", suite.name);
        assert!(html.contains(&title), "{title}");
        let button = format!("<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/apps/{}\">Download</a></p>", suite.slug);
        let button_at = html.find(&button).unwrap_or_else(|| panic!("{button}"));
        assert!(at < button_at && button_at < html.find("id=\"apps\"").unwrap(), "the button is in the section of the suite: {button}");
        // what it shows is what the page of the app shows
        let page = std::fs::read_to_string(dir.path().join(format!("apps/{}.html", suite.slug))).unwrap();
        let block = |h: &str| h.find("<div class=\"app-features\">").map(|i| h[i..].split("</section>").next().unwrap().to_string());
        assert_eq!(block(&html), block(&page), "the sections of the front page are the ones of /apps/{}", suite.slug);
        assert!(!html.contains("id=\"downloads\""), "the list of downloads stays on the page of the app");
    }
    assert!(html.contains("<h2 id=\"suite-heading\">Discover the<br>Azlin Apps</h2>"));
    assert!(dir.path().join("apps/placeholder-mobile.svg").is_file());
    assert!(dir.path().join("apps/placeholder-desktop.svg").is_file());
}

#[test]
fn a_site_written_without_hero_pictures_names_none_of_them_and_the_check_of_the_site_passes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    if docgen::hero_devices::input_dir(&root).is_dir() {
        return; // a checkout that holds the pictures of the screenshot job writes them into its pages
    }
    let (dir, pages) = written_site();
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let text = std::fs::read_to_string(page).unwrap_or_default();
        assert!(!text.contains("/heroes/"), "{} names a hero picture of a build that has none", page.display());
    }
    assert_eq!(docgen::hero_devices::verify_tree(dir.path()), Vec::<String>::new());
}

/// Every address of a file of a release in a page, as (repository, tag).
fn release_links_in(html: &str) -> Vec<(String, String)> {
    let start = "https://github.com/";
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(start) {
        rest = &rest[i + start.len()..];
        let parts: Vec<&str> = rest.splitn(6, '/').collect();
        if parts.len() >= 5 && parts[2] == "releases" && parts[3] == "download" {
            out.push((format!("{}/{}", parts[0], parts[1]), parts[4].to_string()));
        }
    }
    out
}

/// The releases of `release-downloads.json` as (repository, tag) with their pages.
fn listed_releases(site: &Path) -> std::collections::BTreeMap<(String, String), Vec<String>> {
    let text = fs::read_to_string(site.join(docgen::release_downloads::FILE)).expect("the site lists its releases");
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut out = std::collections::BTreeMap::new();
    for release in value["releases"].as_array().expect("a list of releases") {
        let text = |key: &str| release[key].as_str().unwrap_or_else(|| panic!("`{key}` is a string")).to_string();
        let pages = release["pages"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect();
        out.insert((text("repo"), text("tag")), pages);
    }
    out
}

/// The grep of the owner's rule: every page of the site that links a file of a release is a page the deploy marks, so a file that is
/// not published is never a dead link. Pages that nobody lists would show the dead link.
#[test]
fn every_page_that_links_a_release_is_listed_for_the_deploy_to_mark() {
    let (dir, pages) = written_site();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let api_data = crate::load_api_json(&root.join("api.json")).unwrap();
    let version = api_data.get_latest_version_str().unwrap_or("0.0.0").to_string();
    let listed = listed_releases(dir.path());
    let mut found: std::collections::BTreeMap<(String, String), Vec<String>> = std::collections::BTreeMap::new();
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let relative = page.strip_prefix(dir.path()).unwrap().to_string_lossy().replace('\\', "/");
        if relative.ends_with("index.html") {
            continue; // the twin of `<path>.html`
        }
        let name = relative.trim_end_matches(".html").to_string();
        for key in release_links_in(&fs::read_to_string(page).unwrap()) {
            let at = found.entry(key).or_default();
            if !at.contains(&name) {
                at.push(name.clone());
            }
        }
    }
    for ((repo, tag), mut at) in found {
        at.sort();
        let marked = listed
            .get(&(repo.clone(), tag.clone()))
            .unwrap_or_else(|| panic!("the pages {at:?} link the release {repo} {tag}, and release-downloads.json does not list it: {listed:?}"));
        assert_eq!(marked, &at, "{repo} {tag}: the pages that link it and the pages the deploy marks");
    }
    // the releases of the data, with the pages that must be there
    let storage = docgen::storage_pages::server::Content::parse(&docgen::storage_pages::server::content_text()).unwrap().downloads.unwrap();
    let must: [((String, String), &[&str]); 5] = [
        ((storage.repo, storage.tag), &["storage/ctl", "storage/docs", "storage/releases"]),
        (("fschutt/azul".to_string(), "azlin-ci-latest".to_string()), &["ci/ctl"]),
        (("fschutt/azul".to_string(), "page-proxy-latest".to_string()), &["pages/proxy"]),
        (("fschutt/azul".to_string(), docgen::tool_pages::releases().unwrap().iter().find(|r| r.tag.starts_with("server-tools-")).unwrap().tag.clone()), &["apps/drive/server"]),
        // the demos: the release of the version of the site, linked by the page of an app and by its releases page
        (("fschutt/azul".to_string(), version.clone()), &["apps/drive", "apps/drive/releases"]),
    ];
    for (key, want) in must {
        let at = listed.get(&key).unwrap_or_else(|| panic!("{key:?} is not listed: {listed:?}"));
        for page in want {
            assert!(at.iter().any(|p| p == page), "{key:?} lists {at:?}, and not {page}");
        }
    }
    // the pages that link the release of the version are the pages of the apps and nothing else, and none is left out
    let demos = listed.get(&("fschutt/azul".to_string(), version.clone())).expect("the release of the version is listed");
    assert!(demos.len() > 20, "{} pages", demos.len());
    for page in demos {
        assert!(page.starts_with("apps/"), "{page} links the release of the version, and is no page of the apps");
    }
    // every listed page is there, at both addresses
    for (key, at) in &listed {
        for page in at {
            for file in [format!("{page}.html"), format!("{page}/index.html")] {
                assert!(dir.path().join(&file).is_file(), "{key:?}: {file} is not in the site");
            }
        }
    }
}

/// A platform the demo list has no file for is a grey box in the page the build writes (`unavailable_box_html`). It is no link, so the
/// deploy has nothing to mark in it: the box is never marked twice, and its words are the words the deploy writes.
#[test]
fn a_grey_box_the_build_wrote_is_no_link_and_has_the_words_of_the_deploy() {
    let (_dir, pages) = written_site();
    let mut boxes = 0;
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let html = fs::read_to_string(page).unwrap();
        let mut rest = html.as_str();
        while let Some(at) = rest.find("<div class=\"docs-card docs-card-unavailable\"") {
            let tail = &rest[at..];
            let end = tail.find("</div>").expect("the box is closed");
            let element = &tail[..end];
            assert!(!element.contains("href") && !element.contains("<a "), "{}: a grey box with a link: {element}", page.display());
            assert!(element.contains("<p class=\"docs-card-file\">Not yet available</p>"), "{}: {element}", page.display());
            boxes += 1;
            rest = &tail[end..];
        }
    }
    println!("{boxes} grey boxes in the pages the build wrote");
}


/// The text of every `<pre>` of a page: the tags are cut and the entities written back.
fn pre_texts(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<pre") {
        let after = &rest[at + 4..];
        let named = after.starts_with('>') || after.starts_with(' ');
        let Some(open) = after.find('>') else { break };
        let body = &after[open + 1..];
        let Some(close) = body.find("</pre>") else { break };
        if named {
            let mut text = String::new();
            let mut in_tag = false;
            for c in body[..close].chars() {
                match c {
                    '<' => in_tag = true,
                    '>' if in_tag => in_tag = false,
                    _ if !in_tag => text.push(c),
                    _ => {}
                }
            }
            let text = text
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&amp;", "&");
            out.push(text);
        }
        rest = &body[close + 6..];
    }
    out
}

/// The programs of the `var examples = {...};` script of a page, as (example, language, text).
fn script_programs(html: &str) -> Vec<(String, String, String)> {
    let Some(at) = html.find("var examples = ") else {
        return Vec::new();
    };
    let json = &html[at + "var examples = ".len()..];
    let value = serde_json::Deserializer::from_str(json)
        .into_iter::<serde_json::Value>()
        .next()
        .expect("the data of the examples")
        .expect("the data of the examples is json");
    let mut out = Vec::new();
    for (id, langs) in value.as_object().expect("an object") {
        for (lang, text) in langs.as_object().expect("an object") {
            if let Some(text) = text.as_str() {
                out.push((id.clone(), lang.clone(), text.to_string()));
            }
        }
    }
    out
}

#[test]
fn no_code_box_of_the_site_starts_or_ends_with_an_empty_line() {
    let (_dir, pages) = written_site();
    let mut bad = Vec::new();
    let mut boxes = 0;
    let mut programs = 0;
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let html = fs::read_to_string(page).unwrap();
        let name = page.display().to_string();
        for text in pre_texts(&html) {
            boxes += 1;
            if let Some(problem) = docgen::example_block::blank_edge(&text) {
                bad.push(format!("{name}: a <pre> {problem}: {:?}", text.lines().next().unwrap_or("")));
            }
        }
        for (id, lang, text) in script_programs(&html) {
            programs += 1;
            if let Some(problem) = docgen::example_block::blank_edge(&text) {
                bad.push(format!("{name}: {id}/{lang} {problem}"));
            }
        }
    }
    assert!(boxes > 20 && programs > 100, "the check saw {boxes} boxes and {programs} programs");
    assert!(bad.is_empty(), "{} code boxes\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn the_pre_check_finds_a_box_and_cuts_its_tags() {
    let html = "<p>x</p><pre class=\"o\"><code>\nfoo &lt;a&gt;\n</code></pre><pre>b</pre><preview>no</preview>";
    assert_eq!(pre_texts(html), vec!["\nfoo <a>\n".to_string(), "b".to_string()]);
}

#[test]
fn no_file_of_the_site_links_the_reader_and_its_pages_are_still_written() {
    let (dir, pages) = written_site();
    // an address typed by hand keeps working: the pages of the app are written at both addresses
    for name in ["apps/reader.html", "apps/reader/index.html", "apps/reader/releases.html", "apps/reader/docs.html"] {
        assert!(pages.contains(&dir.path().join(name)), "{name} is not in the list of the pages written");
    }
    // not one file of the site names it: no menu, card, list, button or web link
    let mut seen = 0;
    for entry in walkdir::WalkDir::new(dir.path()).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()) {
        let Ok(text) = fs::read_to_string(entry.path()) else { continue };
        seen += 1;
        for needle in ["href=\"/apps/reader", "href='/apps/reader", "url=/apps/reader", "reader.azlin.io"] {
            assert!(!text.contains(needle), "{} holds {needle}", entry.path().display());
        }
    }
    assert!(seen > 100, "the check saw {seen} files");
    // the Reader is in no group: no menu names it, not even as plain text. The other apps keep their links, Passwords among them.
    let front = fs::read_to_string(dir.path().join("index.html")).unwrap();
    assert!(!front.contains("<span class=\"fl-plain\">Reader</span>"), "no menu names the Reader");
    assert_eq!(front.matches("<li><a href=\"/apps/passwords\">Passwords</a></li>").count(), 2, "the flyover and the drawer");
    assert!(front.contains("<li><a href=\"/apps/builder\">Builder</a></li>"));
    // the sitemap of the deploy is the pages found below /apps without the hidden addresses
    let found = docgen::site_map::pages_in(&dir.path().join("apps"), "/apps");
    assert!(found.contains(&"/apps/reader".to_string()) && found.contains(&"/apps/builder".to_string()), "{found:?}");
    let hidden = docgen::apps::hidden_paths();
    let listed: Vec<String> = found.into_iter().filter(|path| !docgen::apps::is_hidden_path(&hidden, path)).collect();
    let xml = docgen::apps::site_map().sitemap_xml(&listed);
    assert!(!xml.contains("/apps/reader") && xml.contains("/apps/builder</loc>") && xml.contains("/apps/passwords</loc>"), "{xml}");
}

// ---- the blocks of the front page ----------------------------------------------------------------------------------

/// The sheet of the site with its comments cut out.
fn flora_without_comments() -> String {
    let css = include_str!("../templates/flora.css");
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i..].find("*/").map_or("", |j| &rest[i + j + 2..]);
    }
    out.push_str(rest);
    out
}

/// The selectors of the rules of flora.css that set a text in italic.
fn italic_selectors() -> Vec<String> {
    let css = flora_without_comments();
    css.match_indices("font-style: italic")
        .filter_map(|(at, _)| {
            let open = css[..at].rfind('{')?;
            let from = css[..open].rfind(|c| c == '}' || c == ';').map_or(0, |i| i + 1);
            Some(css[from..open].trim().to_string())
        })
        .collect()
}

/// The opening tags of the anchors of a piece of html.
fn anchor_tags(html: &str) -> Vec<&str> {
    html.match_indices("<a ").map(|(at, _)| &html[at..at + html[at..].find('>').unwrap_or(html.len() - at)]).collect()
}

/// What is wrong with a block of the front page: its heading is a link, it has no lede in the italic of the site, or it has no
/// button to the page of its app. `slug` is the address of the app under /apps.
fn block_problems(name: &str, block: &str, slug: &str, italic: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    match ["<h1", "<h2", "<h3"].iter().filter_map(|h| block.find(h)).min() {
        None => out.push(format!("{name}: it has no heading")),
        Some(at) => {
            let end = block[at..].find("</h").map_or(block.len(), |e| at + e);
            if block[at..end].contains("<a ") {
                out.push(format!("{name}: the heading is a link: {}", &block[at..end]));
            }
        }
    }
    let ledes = [
        ("hero-subtitle", "<p class=\"hero-subtitle\""),
        ("app-card-text", "<div class=\"app-copy app-card-text\">"),
        ("app-description", "<div class=\"app-copy app-description\">"),
    ];
    match ledes.iter().find(|(_, tag)| block.contains(tag)) {
        None => out.push(format!("{name}: it has no lede")),
        Some((class, tag)) => {
            let from = block.find(tag).unwrap();
            let lede = &block[from..block[from..].find("</div>").map_or(block.len(), |e| from + e).max(from + 1)];
            if !(lede.contains("<p>") || lede.contains("<p ") || lede.contains("<li>")) {
                out.push(format!("{name}: the lede has no paragraph: {lede}"));
            }
            if !italic.iter().any(|sel| sel.contains(&format!(".{class}"))) {
                out.push(format!("{name}: the sheet sets `.{class}` in no italic"));
            }
        }
    }
    let want = format!("href=\"/apps/{slug}\"");
    let is_button = |tag: &&str| tag.contains(&want) && tag.split("class=\"").nth(1).is_some_and(|c| c.split('"').next().unwrap_or("").split_whitespace().any(|k| k == "btn"));
    if !anchor_tags(block).iter().any(is_button) {
        out.push(format!("{name}: it has no button to /apps/{slug}"));
    }
    out
}

#[test]
fn the_check_of_a_block_finds_a_link_in_the_heading_a_lede_out_of_the_italic_and_a_missing_button() {
    let italic = vec![".hero-subtitle, .tagline".to_string(), ":is(.description, .app-card-text) :is(p, li)".to_string()];
    let good = "<h3>Drive</h3>\n<div class=\"app-copy app-card-text\">\n<p>Words.</p>\n</div>\n<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/apps/drive\">Download</a></p>";
    assert_eq!(block_problems("card", good, "drive", &italic), Vec::<String>::new());
    let linked = good.replace("<h3>Drive</h3>", "<h3><a href=\"/apps/drive\">Drive</a></h3>");
    assert!(block_problems("card", &linked, "drive", &italic).iter().any(|p| p.contains("heading is a link")));
    let plain = good.replace("app-card-text", "app-description");
    assert!(block_problems("card", &plain, "drive", &italic).iter().any(|p| p.contains("no italic")));
    let bare = good.replace("<div class=\"app-copy app-card-text\">", "<div class=\"app-copy\">");
    assert!(block_problems("card", &bare, "drive", &italic).iter().any(|p| p.contains("no lede")));
    let none = good.replace("btn btn-primary", "app-web");
    assert!(block_problems("card", &none, "drive", &italic).iter().any(|p| p.contains("no button")));
    let elsewhere = good.replace("/apps/drive\">Download", "/apps/mail\">Download");
    assert!(block_problems("card", &elsewhere, "drive", &italic).iter().any(|p| p.contains("no button")));
    // the sheet sets the three ledes of the front page in italic
    let real = italic_selectors();
    for class in ["hero-subtitle", "app-card-text", "app-description"] {
        assert!(real.iter().any(|sel| sel.contains(&format!(".{class}"))), "{class} is in no italic rule: {real:?}");
    }
}

#[test]
fn every_block_of_the_front_page_has_a_plain_heading_a_lede_in_the_italic_and_a_button_to_its_app() {
    let (dir, _) = written_site();
    let html = fs::read_to_string(dir.path().join("index.html")).unwrap();
    let map = docgen::apps::site_map();
    let suite = map.suite_app().expect("the map names the app of the suite");
    let italic = italic_selectors();
    assert!(!italic.is_empty());
    let until = |from: usize, end: &str| html[from..from + html[from..].find(end).expect(end)].to_string();
    let mut blocks: Vec<(String, String, String)> = Vec::new();
    let hero = html.find("<section class=\"hero\"").expect("the hero");
    blocks.push(("the hero".to_string(), until(hero, "</section>"), suite.slug.clone()));
    let section = html.find("<section class=\"app-section suite-section").expect("the section of the suite");
    blocks.push((format!("the section of {}", suite.name), until(section, "</section>"), suite.slug.clone()));
    for front in map.front_apps.iter().filter(|f| !f.suite) {
        let card = html
            .find(&format!("<article class=\"feature-card app-card\" aria-label=\"{}\">", front.name))
            .unwrap_or_else(|| panic!("the card of {}", front.name));
        blocks.push((format!("the card of {}", front.name), until(card, "</article>"), front.slug.clone()));
    }
    assert!(blocks.len() >= 12, "the check saw {} blocks", blocks.len());
    let problems: Vec<String> = blocks.iter().flat_map(|(name, block, slug)| block_problems(name, block, slug, &italic)).collect();
    assert!(problems.is_empty(), "{} defects on the front page:\n{}", problems.len(), problems.join("\n"));
    // the closing band is asked for once, by the marker the finished site fills
    assert_eq!(html.matches("<!-- CLOSING_BAND workspace -->").count(), 1);
}

// ---- no page ends with the name of a product as a link ------------------------------------------------------------

/// The link a page ends with, when its last paragraph is a link and nothing else, and no arrow says that it leads back: the address
/// and the text. A designed link back (`&larr; Back to blog`) is not one of them.
fn trailing_bare_link(html: &str) -> Option<(String, String)> {
    let end = html.find("</main>")?;
    let mut rest = html[..end].trim_end();
    while let Some(shorter) = ["</div>", "</section>", "</article>"].iter().find_map(|c| rest.strip_suffix(c)) {
        rest = shorter.trim_end();
    }
    let rest = rest.strip_suffix("</p>")?;
    let open = rest.rfind("<p")?;
    let paragraph = &rest[open..];
    if !paragraph[2..].starts_with(|c: char| c == '>' || c == ' ') {
        return None;
    }
    let inner = &paragraph[paragraph.find('>')? + 1..];
    if !(inner.starts_with("<a ") && inner.ends_with("</a>") && inner.matches("<a ").count() == 1) {
        return None;
    }
    let tag = &inner[..inner.find('>')?];
    let href = tag.split("href=\"").nth(1)?.split('"').next()?.to_string();
    let text = inner[inner.find('>')? + 1..inner.len() - "</a>".len()].to_string();
    (!text.contains("&larr;") && !text.contains('\u{2190}')).then_some((href, text))
}

#[test]
fn the_check_of_a_trailing_link_finds_the_bare_name_and_lets_a_link_back_with_an_arrow_pass() {
    let page = |last: &str| format!("<main>\n<section>\n<div class=\"container\">\n<h2>x</h2>\n<p>text</p>\n{last}</div>\n</section>\n</main>");
    assert_eq!(
        trailing_bare_link(&page("<p><a href=\"/apps/contacts\">Contacts</a></p>\n")),
        Some(("/apps/contacts".to_string(), "Contacts".to_string()))
    );
    assert_eq!(trailing_bare_link(&page("<p>Reader</p>\n")), None, "a name that is no link is not looked for here");
    assert_eq!(trailing_bare_link(&page("<p><a href=\"/blog\">&larr; Back to blog</a></p>\n")), None);
    assert_eq!(trailing_bare_link(&page("<p>Read the <a href=\"/apps/x\">page</a></p>\n")), None);
    assert_eq!(trailing_bare_link(&page("<p class=\"app-links\"><a href=\"/apps/x\">&larr; X</a></p>\n<p>text</p>\n")), None);
    assert_eq!(trailing_bare_link("<p><a href=\"/x\">X</a></p>"), None, "a page with no main part");
}

#[test]
fn no_page_of_the_site_ends_with_the_name_of_a_product_or_an_app_as_a_bare_link() {
    let (_dir, pages) = written_site();
    let mut seen = 0;
    let mut stray = Vec::new();
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let html = fs::read_to_string(page).unwrap();
        seen += 1;
        if let Some((href, text)) = trailing_bare_link(&html) {
            stray.push(format!("{}: ends with <a href=\"{href}\">{text}</a>", page.display()));
        }
    }
    assert!(seen > 100, "the check saw {seen} pages");
    assert!(stray.is_empty(), "{} pages end with a stray link:\n{}", stray.len(), stray.join("\n"));
}

#[test]
fn the_releases_page_of_an_app_leads_back_in_its_head_and_the_page_does_not_end_with_the_name() {
    let (dir, _) = written_site();
    for slug in ["contacts", "present", "passwords", "drive"] {
        let html = fs::read_to_string(dir.path().join(format!("apps/{slug}/releases/index.html"))).unwrap();
        let back = format!("<p class=\"app-links\"><a href=\"/apps/{slug}\">&larr; ");
        assert!(html.contains(&back), "apps/{slug}/releases has no link back: {html}");
        // the link back stands before the downloads, and the page ends with the notes of its last release
        assert!(html.find(&back).unwrap() < html.find("<h2>Downloads</h2>").unwrap_or(usize::MAX), "{slug}");
        assert!(trailing_bare_link(&html).is_none(), "apps/{slug}/releases ends with a link");
    }
}
