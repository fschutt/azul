use super::*;

use crate::docgen::site_map::SiteMap;

/// A small scene data: the sizes and two heroes.
const SMALL: &str = r#"
schema = 1

[heroes]
width = 1200
height = 760
max_bytes = 2000
total_bytes = 3000

[[hero]]
product = "workspace"
alt = "AzWorkspace on a desktop and on a phone."

[[hero]]
product = "ui"
alt = "The widget showcase on a desktop and on a phone."
"#;

/// A lossy WebP of 16 x 8 pixels, made by cwebp (the header is all the reader looks at).
const LOSSY_16X8: [u8; 78] = [
    0x52, 0x49, 0x46, 0x46, 0x46, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x20, 0x3a, 0x00, 0x00, 0x00, 0xd0,
    0x01, 0x00, 0x9d, 0x01, 0x2a, 0x10, 0x00, 0x08, 0x00, 0x02, 0xc0, 0x4c, 0x25, 0xb0, 0x02, 0x74, 0x01, 0x0e, 0xbb, 0x05, 0x8e,
    0x00, 0x00, 0xfe, 0xf4, 0xa0, 0xde, 0xa6, 0xb3, 0x6d, 0x38, 0x2c, 0xe8, 0xa4, 0x36, 0x4f, 0x6e, 0xa1, 0x49, 0x12, 0x2b, 0xbb,
    0x77, 0x5a, 0x0a, 0xbf, 0xd8, 0x11, 0xcb, 0x4f, 0xf9, 0x5b, 0xf9, 0x79, 0xf0, 0x00, 0x00,
];

/// A file with the lossy header of a picture of `w` x `h` pixels and `len` bytes in all.
fn lossy_file(w: u16, h: u16, len: usize) -> Vec<u8> {
    let mut b = LOSSY_16X8.to_vec();
    b[26..28].copy_from_slice(&w.to_le_bytes());
    b[28..30].copy_from_slice(&h.to_le_bytes());
    assert!(len >= b.len());
    b.resize(len, 0);
    b
}

fn manifest() -> String {
    r#"{
 "schema": 1,
 "heroes": [
  {"product": "workspace", "name": "workspace", "file": "workspace.webp", "alt": "AzWorkspace on a desktop and on a phone.", "width": 1200, "height": 760, "bytes": 1200},
  {"product": "ui", "name": "ui", "file": "ui.webp", "alt": "The widget showcase on a desktop and on a phone.", "width": 1200, "height": 760, "bytes": 1100}
 ]
}"#
    .to_string()
}

/// The folder `heroes/` in a temp root, with the two files and the manifest of the small data.
fn folder(root: &Path) -> PathBuf {
    let dir = root.join("heroes");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("workspace.webp"), lossy_file(1200, 760, 1200)).unwrap();
    fs::write(dir.join("ui.webp"), lossy_file(1200, 760, 1100)).unwrap();
    fs::write(dir.join(MANIFEST), manifest()).unwrap();
    dir
}

fn problems_of(dir: &Path) -> String {
    check_against(SMALL, dir).expect_err("the folder is not fit").join("\n")
}

#[test]
fn the_hero_data_of_the_repository_has_the_top_band_pictures_and_feature_pictures() {
    let (sizes, list) = data(site_screens::DATA_TOML).expect("scripts/site_screens.toml reads");
    // the hero of each product comes first, in the order of the products of the site; the pictures for a block further down follow
    let heroes: Vec<&str> = list.iter().filter(|h| h.name.is_none()).map(|h| h.product.as_str()).collect();
    assert_eq!(heroes, HERO_PICTURE_PRODUCTS, "the heroes are in the order of the products that use them");
    assert!(list.iter().take(HERO_PICTURE_PRODUCTS.len()).all(|h| h.name.is_none()), "the heroes of the products come before the other pictures");
    for extra in list.iter().filter(|h| h.name.is_some()) {
        let name = extra.name().to_string();
        assert!(name.starts_with(&format!("{}-", extra.product)), "{name} starts with its product and a dash");
    }
    let names: Vec<&str> = list.iter().map(HeroData::name).collect();
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "a picture is listed twice: {names:?}");
    let map = SiteMap::embedded();
    for product in HERO_PICTURE_PRODUCTS {
        assert!(map.product(product).is_some(), "{product} is no product of doc/site_map.toml");
    }
    assert_eq!(map.products.len(), CTA_PRODUCTS.len(), "the CTA list still covers every product of the site");
    // about 40 to 70 KB for a picture; the page shows the picture at half its pixels
    assert_eq!((sizes.width, sizes.height), (1200, 760));
    assert_eq!(sizes.width % SCALE, 0);
    assert_eq!(sizes.height % SCALE, 0);
    assert!(sizes.max_bytes <= 70_000, "{}", sizes.max_bytes);
    assert!(sizes.total_bytes <= 600_000, "{}", sizes.total_bytes);
}

#[test]
fn the_alt_text_of_a_hero_is_one_short_sentence() {
    let (_, list) = data(site_screens::DATA_TOML).unwrap();
    for hero in &list {
        let words = hero.alt.split_whitespace().count();
        assert!((5..=32).contains(&words), "{}: {words} words", hero.product);
        assert!(hero.alt.ends_with('.'), "{}: {:?}", hero.product, hero.alt);
        assert_eq!(hero.alt.matches(". ").count(), 0, "{}: more than one sentence", hero.product);
        assert!(!hero.alt.contains('\n'), "{}", hero.product);
        assert!(!hero.alt.to_lowercase().contains("lorem"), "{}", hero.product);
    }
}

#[test]
fn the_ci_page_shows_the_picture_of_the_runs_in_its_block_about_azdrive_and_nowhere_else() {
    let (sizes, list) = data(site_screens::DATA_TOML).unwrap();
    let spec = list.iter().find(|h| h.name() == "ci-runs").expect("the scene data has the picture of the runs");
    assert_eq!(spec.product, "ci");
    let pages = crate::docgen::product_page::embedded();
    let ci = pages.iter().find(|d| d.product == "ci").expect("the page of ci");
    let block = ci.features.iter().find(|f| f.name == "Integrated with AzDrive").expect("the block about AzDrive");
    let image = block.image.as_ref().expect("the block has the picture of the runs");
    assert_eq!(image.src, format!("/{DIR}/ci-runs.webp"));
    assert_eq!(image.alt, spec.alt, "the alt text is the one of the scene data");
    assert_eq!((image.width * SCALE, image.height * SCALE), (sizes.width, sizes.height), "half the size of the file");
    assert!(block.terminal.is_empty() && block.code.is_none(), "the block has a picture, no session or code");
    // no other block of any page names a picture of the heroes folder
    for page in &pages {
        for feature in &page.features {
            let named = feature.image.as_ref().is_some_and(|i| i.src.starts_with(&format!("/{DIR}/")));
            assert_eq!(named, page.product == "ci" && feature.name == "Integrated with AzDrive", "{}: {}", page.product, feature.name);
        }
    }
}

#[test]
fn the_picture_of_a_block_has_no_frame_because_the_file_has_rounded_corners_and_gets_the_shadow_of_the_top_band() {
    let css = include_str!("../../templates/ui-landing.css");
    let at = css.find(".feature-image .pf-shot[src^=\"/heroes/\"] {").expect("a rule for the pictures of the heroes folder in a block");
    let rule = &css[at..at + css[at..].find('}').unwrap()];
    for part in ["border: 0;", "border-radius: 0;", "box-shadow: none;", "filter: drop-shadow("] {
        assert!(rule.contains(part), "{part}: {rule}");
    }
    // it comes after the rule that frames the picture of a block, so it wins
    assert!(css.find(".feature-image .pf-shot {").unwrap() < at);
}

#[test]
fn a_fit_folder_loads_in_the_order_of_the_data() {
    let root = tempfile::tempdir().unwrap();
    let heroes = check_against(SMALL, &folder(root.path())).expect("fit");
    assert_eq!(heroes.iter().map(|h| h.product.as_str()).collect::<Vec<_>>(), ["workspace", "ui"]);
    assert_eq!(heroes[0].url(), "/heroes/workspace.webp");
    assert_eq!((heroes[0].width, heroes[0].height, heroes[0].bytes), (1200, 760, 1200));
}

#[test]
fn a_missing_picture_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::remove_file(dir.join("ui.webp")).unwrap();
    assert!(problems_of(&dir).contains("hero ui: ui.webp is not readable"), "{}", problems_of(&dir));
}

#[test]
fn a_picture_of_the_wrong_size_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("ui.webp"), lossy_file(600, 380, 1100)).unwrap();
    assert!(problems_of(&dir).contains("hero ui: the file is 600x380 pixels, heroes.json says 1200x760"), "{}", problems_of(&dir));
}

#[test]
fn a_file_that_is_no_webp_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("ui.webp"), vec![7u8; 1100]).unwrap();
    assert!(problems_of(&dir).contains("hero ui: ui.webp is not a WebP file"), "{}", problems_of(&dir));
}

#[test]
fn a_picture_over_its_budget_and_six_over_theirs_are_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("ui.webp"), lossy_file(1200, 760, 2500)).unwrap();
    fs::write(dir.join(MANIFEST), manifest().replace("\"bytes\": 1100", "\"bytes\": 2500")).unwrap();
    let problems = problems_of(&dir);
    assert!(problems.contains("hero ui: 2500 bytes, the budget of a hero picture is 2000"), "{problems}");
    assert!(problems.contains("the hero pictures are 3700 bytes together, the budget is 3000"), "{problems}");
}

#[test]
fn bytes_the_manifest_gets_wrong_are_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join(MANIFEST), manifest().replace("\"bytes\": 1200", "\"bytes\": 900")).unwrap();
    assert!(problems_of(&dir).contains("hero workspace: heroes.json says 900 bytes, the file has 1200"), "{}", problems_of(&dir));
}

#[test]
fn an_alt_text_or_a_size_that_differs_from_the_data_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join(MANIFEST), manifest().replace("AzWorkspace on a desktop", "Something else on a desktop").replace("\"height\": 760, \"bytes\": 1100", "\"height\": 700, \"bytes\": 1100")).unwrap();
    let problems = problems_of(&dir);
    assert!(problems.contains("hero workspace: the alt text differs from the data"), "{problems}");
    assert!(problems.contains("hero ui: the size is 1200x700, the data says 1200x760"), "{problems}");
}

#[test]
fn a_manifest_that_lists_other_products_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join(MANIFEST), manifest().replace("\"ui\"", "\"sdk\"")).unwrap();
    assert!(problems_of(&dir).contains("lists [\"workspace\", \"sdk\"], the data has [\"workspace\", \"ui\"]"), "{}", problems_of(&dir));
}

#[test]
fn a_file_no_hero_owns_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("extra.webp"), lossy_file(1200, 760, 800)).unwrap();
    assert!(problems_of(&dir).contains("heroes/extra.webp is in the folder but not in heroes.json"), "{}", problems_of(&dir));
}

#[test]
fn a_folder_without_a_manifest_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::remove_file(dir.join(MANIFEST)).unwrap();
    assert!(problems_of(&dir).contains("heroes/heroes.json is not readable"), "{}", problems_of(&dir));
}

#[test]
fn without_an_input_folder_nothing_is_published_unless_it_is_required() {
    let project = tempfile::tempdir().unwrap();
    let site = tempfile::tempdir().unwrap();
    assert_eq!(load_input(project.path(), false).unwrap(), None);
    assert!(load_for_pages(project.path(), false).unwrap().is_empty());
    let err = load_input(project.path(), true).expect_err("required");
    assert!(err[0].contains("the build requires the hero pictures"), "{err:?}");
    assert_eq!(publish(project.path(), site.path(), false).unwrap(), 0);
    assert!(!site.path().join("heroes").exists());
    let err = publish(project.path(), site.path(), true).expect_err("required");
    assert!(err.to_string().contains("the build requires the hero pictures"), "{err}");
}

#[test]
fn the_screenshot_loader_leaves_the_hero_folder_alone() {
    // site-screens/heroes rides in the artifact of the screenshots: it is no app
    let root = tempfile::tempdir().unwrap();
    folder(root.path());
    let err = site_screens::load(root.path()).expect_err("the apps of the data have no folder");
    assert!(!err.iter().any(|p| p.contains("heroes/ is in")), "{err:?}");
    // the forge views are no app of a page: they have no folder, and none is asked for
    assert!(!err.iter().any(|p| p.contains("forge")), "{err:?}");
    fs::create_dir_all(root.path().join("another")).unwrap();
    let err = site_screens::load(root.path()).expect_err("another folder");
    assert!(err.iter().any(|p| p.contains("another/ is in")), "{err:?}");
}

fn hero(product: &str) -> Hero {
    Hero {
        product: product.to_string(),
        name: product.to_string(),
        file: format!("{product}.webp"),
        alt: "A desktop window & a phone, \"in front\".".to_string(),
        width: 1200,
        height: 760,
        bytes: 1000,
    }
}

#[test]
fn the_picture_is_one_figure_with_one_image_at_half_the_size_of_the_file() {
    let html = picture_html(&[hero("workspace"), hero("ui")], "ui");
    assert!(html.starts_with("<figure class=\"hero-devices\">"), "{html}");
    assert_eq!(html.matches("<img ").count(), 1, "{html}");
    assert!(html.contains("src=\"/heroes/ui.webp\""), "{html}");
    assert!(html.contains("width=\"600\" height=\"380\""), "{html}");
    assert!(html.contains("fetchpriority=\"high\""), "{html}");
    assert!(html.contains("alt=\"A desktop window &amp; a phone, &quot;in front&quot;.\""), "{html}");
    assert!(!html.contains("<svg") && !html.contains("<script"), "{html}");
}

#[test]
fn a_product_without_a_picture_has_no_figure() {
    assert_eq!(picture_html(&[], "ui"), "");
    assert_eq!(picture_html(&[hero("workspace")], "ui"), "");
}

#[test]
fn the_empty_panel_is_a_figure_of_the_class_of_the_picture_with_no_image_and_no_text() {
    let html = placeholder_html();
    assert!(html.starts_with("<figure class=\"hero-devices hero-devices-empty\" aria-hidden=\"true\"></figure>"), "{html}");
    assert!(!html.contains("<img") && !html.contains("<svg") && !html.contains("alt="), "{html}");
    let text: String = html.split('<').filter_map(|part| part.split_once('>').map(|(_, text)| text)).collect();
    assert!(text.trim().is_empty(), "no text in the panel: {html}");
    // the panel stands where the picture would stand: for a product the build has no picture of
    assert_eq!(picture_or_placeholder_html(&[], "ui"), html);
    assert_eq!(picture_or_placeholder_html(&[hero("workspace")], "ui"), html);
    let picture = picture_or_placeholder_html(&[hero("ui")], "ui");
    assert_eq!(picture, picture_html(&[hero("ui")], "ui"));
    assert!(!picture.contains("hero-devices-empty"), "{picture}");
    // the box of the panel is the box of the picture: 600 by 380, the file at half the size
    let css = include_str!("../../templates/flora.css");
    let at = css.find(".hero-devices-empty,\n.pf-shot-empty {").expect("flora.css has a rule for the empty panel");
    let rule = &css[at..at + css[at..].find('}').unwrap()];
    assert!(rule.contains("aspect-ratio: 600 / 380") && rule.contains("width: 100%"), "{rule}");
    assert!(!rule.contains("content:"), "no text in the panel: {rule}");
    assert!(picture_html(&[hero("ui")], "ui").contains("width=\"600\" height=\"380\""));
}

/// The pages the build writes for the products, as the finished site fills them.
fn filled_pages(heroes: &[Hero]) -> Vec<(String, String)> {
    let map = SiteMap::embedded();
    let mut pages = crate::docgen::product_page::pages_for(&map, Some(heroes));
    // The final /sdk page is built by storage_pages with its pricing box, not this placeholder page.
    pages.retain(|(path, _)| path != "sdk");
    pages.push(("front".to_string(), include_str!("../../templates/azlin-index.template.html").to_string()));
    pages.push(("ui".to_string(), include_str!("../../templates/index.template.html").to_string()));
    pages
        .into_iter()
        .map(|(path, html)| {
            let filled = fill_page(&html, heroes).unwrap_or_else(|| panic!("{path}: no marker in the page"));
            (path, filled)
        })
        .collect()
}

#[test]
fn only_workspace_and_storage_have_a_picture_or_placeholder_in_the_top_band() {
    for (path, html) in filled_pages(&[]) {
        let expected = usize::from(matches!(path.as_str(), "front" | "storage"));
        assert_eq!(html.matches("hero-devices-empty").count(), expected, "{path}: placeholder policy");
        assert!(!html.contains("hero-devices-img") && !html.contains(MARKER_START), "{path}");
        if expected == 1 {
            let band_end = html.find("</section>").unwrap_or_else(|| panic!("{path}"));
            assert!(html.find("hero-devices-empty").unwrap() < band_end, "{path}: the panel is in the top band");
        }
    }
    // The marker/fill machinery itself can still fill any product marker. The page builders decide
    // which pages emit one; /ci and /pages now emit their terminal/diagram instead, and /ui none.
    let all: Vec<Hero> = CTA_PRODUCTS.iter().map(|p| hero(p)).collect();
    for (path, html) in filled_pages(&all) {
        let expected = usize::from(matches!(path.as_str(), "front" | "storage"));
        assert!(!html.contains("hero-devices-empty"), "{path}: no placeholder in a build with pictures");
        assert_eq!(html.matches("class=\"hero-devices-img\"").count(), expected, "{path}: picture policy");
        if expected == 1 {
            let band_end = html.find("</section>").unwrap();
            assert!(html.find("hero-devices-img").unwrap() < band_end, "{path}: the picture is in the top band");
        }
    }
}

#[test]
fn publishing_copies_the_pictures_to_the_heroes_folder_of_the_site() {
    // a folder with the two top-band heroes and the picture of the CI feature block
    let (sizes, list) = data(site_screens::DATA_TOML).unwrap();
    let project = tempfile::tempdir().unwrap();
    let dir = input_dir(project.path());
    fs::create_dir_all(&dir).unwrap();
    let mut entries = Vec::new();
    for spec in &list {
        let bytes = 40_000usize;
        fs::write(dir.join(format!("{}.webp", spec.name())), lossy_file(sizes.width as u16, sizes.height as u16, bytes)).unwrap();
        entries.push(format!(
            "{{\"product\": {:?}, \"name\": {:?}, \"file\": \"{}.webp\", \"alt\": {:?}, \"width\": {}, \"height\": {}, \"bytes\": {bytes}}}",
            spec.product,
            spec.name(),
            spec.name(),
            spec.alt,
            sizes.width,
            sizes.height
        ));
    }
    fs::write(dir.join(MANIFEST), format!("{{\"schema\": 1, \"heroes\": [{}]}}", entries.join(","))).unwrap();
    let site = tempfile::tempdir().unwrap();
    assert_eq!(publish(project.path(), site.path(), true).unwrap(), list.len());
    for spec in &list {
        assert!(site.path().join("heroes").join(format!("{}.webp", spec.name())).is_file(), "{}", spec.name());
    }
    let heroes = load_for_pages(project.path(), true).unwrap();
    assert_eq!(heroes.len(), list.len());
    assert!(heroes.iter().any(|h| h.name == "ci-runs" && h.product == "ci"), "the picture of the block of /ci");
    // all the pictures together are in the budget of the data
    assert!(heroes.iter().map(|h| h.bytes).sum::<u64>() <= sizes.total_bytes);
}

fn site_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let site = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let full = site.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    site
}

#[test]
fn a_site_whose_pages_show_every_hero_picture_is_fit() {
    let site = site_with(&[
        ("ci/index.html", "<img src=\"/heroes/ci.webp\">"),
        ("heroes/ci.webp", "x"),
    ]);
    assert_eq!(verify_tree(site.path()), Vec::<String>::new());
}

#[test]
fn a_hero_picture_that_no_page_shows_is_named() {
    let site = site_with(&[("index.html", "<p>no picture</p>"), ("heroes/ci.webp", "x")]);
    assert_eq!(verify_tree(site.path()), vec!["/heroes/ci.webp is in the site but no page shows it".to_string()]);
}

#[test]
fn a_page_that_shows_a_missing_hero_picture_is_named() {
    let site = site_with(&[("sdk/index.html", "<img src=\"/heroes/sdk.webp\" alt=\"\">")]);
    assert_eq!(verify_tree(site.path()), vec!["sdk/index.html shows /heroes/sdk.webp, which is not in the site".to_string()]);
}

#[test]
fn a_site_without_hero_pictures_and_pages_that_show_none_is_fit() {
    let site = site_with(&[("index.html", "<p>hello</p>")]);
    assert!(verify_tree(site.path()).is_empty());
}

/// The page of `ci` as the site writes it for a build that has `heroes` (`None`: a caller that does not ask).
fn ci_page_for(heroes: Option<&[Hero]>) -> String {
    let map = SiteMap::embedded();
    let written = crate::docgen::product_page::pages_for(&map, heroes);
    written.into_iter().find(|(path, _)| path == "ci").expect("the page of ci").1
}

#[test]
fn a_build_without_hero_pictures_shows_the_empty_panel_in_the_block_of_the_runs_and_the_check_of_the_site_passes() {
    let page = ci_page_for(Some(&[]));
    assert!(!page.contains("/heroes/"), "no hero picture in a block of a build without pictures");
    assert_eq!(page.matches("<div class=\"pf-shot-empty\" aria-hidden=\"true\"></div>").count(), 1, "the panel stands where the picture was");
    assert!(!page.contains("<img class=\"pf-shot\""), "no image in the block");
    let block = &page[page.find("Integrated with AzDrive").unwrap()..];
    assert!(block.find("pf-shot-empty").unwrap() < block.find("</section>").unwrap(), "the panel is in the block");
    assert!(block.contains("<div class=\"feature-image\">"), "the block keeps its two columns");
    assert_eq!(page.matches("Azlin CI is integrated with AzDrive").count(), 1, "the words of the block stay, once");
    assert!(page.contains("Integrated with AzDrive"), "the block keeps its name");
    let site = site_with(&[("ci/index.html", &page)]);
    assert_eq!(verify_tree(site.path()), Vec::<String>::new());
}

#[test]
fn a_build_with_hero_pictures_keeps_every_block_picture_and_a_missing_one_fails_the_check_of_the_site() {
    // some pictures, but not the one of the block: the page keeps naming it, and the check names it
    let page = ci_page_for(Some(&[hero("ci")]));
    assert!(page.contains("src=\"/heroes/ci-runs.webp\""), "the block keeps its picture");
    assert!(!page.contains("pf-shot-empty"), "and shows no panel");
    let site = site_with(&[("ci/index.html", &page), ("heroes/ci.webp", "x")]);
    let problems = verify_tree(site.path()).join("\n");
    assert!(problems.contains("ci/index.html shows /heroes/ci-runs.webp, which is not in the site"), "{problems}");
    // all the pictures: nothing to say about the block
    let mut runs = hero("ci");
    runs.name = "ci-runs".to_string();
    runs.file = "ci-runs.webp".to_string();
    let page = ci_page_for(Some(&[hero("ci"), runs]));
    let site = site_with(&[("ci/index.html", &format!("{page}<img src=\"/heroes/ci.webp\">")), ("heroes/ci-runs.webp", "x"), ("heroes/ci.webp", "x")]);
    assert_eq!(verify_tree(site.path()), Vec::<String>::new());
}

#[test]
fn a_caller_that_does_not_ask_gets_every_picture_of_the_data_and_the_other_pages_are_the_same_in_every_case() {
    assert!(ci_page_for(None).contains("src=\"/heroes/ci-runs.webp\""));
    let map = SiteMap::embedded();
    let all = crate::docgen::product_page::pages(&map);
    let none = crate::docgen::product_page::pages_for(&map, Some(&[]));
    assert_eq!(all.len(), none.len());
    for ((path_a, html_a), (path_b, html_b)) in all.iter().zip(&none) {
        assert_eq!(path_a, path_b);
        assert_eq!(html_a == html_b, path_a != "ci", "{path_a}: only the page with a hero picture in a block differs");
    }
}

#[test]
fn the_pages_of_the_hero_scan_are_all_the_html_files_below_the_root_in_the_order_of_their_paths() {
    // a picture shown only by a deep page counts as shown, a name in a file that is no html page does not
    let site = site_with(&[
        ("a/b/c/page.html", "<img src=\"/heroes/deep.webp\">"),
        ("z.html", "<img src=\"/heroes/gone-z.webp\">"),
        ("a/p.html", "<img src=\"/heroes/gone-a.webp\">"),
        ("notes.txt", "/heroes/only-in-a-note.webp"),
        ("page.htm", "/heroes/only-in-a-htm.webp"),
        ("heroes/deep.webp", "x"),
        ("heroes/only-in-a-note.webp", "x"),
        ("heroes/only-in-a-htm.webp", "x"),
    ]);
    assert_eq!(
        verify_tree(site.path()),
        vec![
            "a/p.html shows /heroes/gone-a.webp, which is not in the site".to_string(),
            "z.html shows /heroes/gone-z.webp, which is not in the site".to_string(),
            "/heroes/only-in-a-htm.webp is in the site but no page shows it".to_string(),
            "/heroes/only-in-a-note.webp is in the site but no page shows it".to_string(),
        ]
    );
}

#[test]
fn the_markers_left_are_found_in_the_html_files_below_the_root_only_and_listed_in_the_order_of_their_paths() {
    let site = site_with(&[
        ("index.html", "<!-- HERO_PICTURE ci -->"),
        ("a/b/c/index.html", "<!-- CLOSING_BAND ci -->"),
        ("notes.txt", "<!-- HERO_PICTURE ci -->"),
        ("page.htm", "<!-- HERO_PICTURE ci -->"),
    ]);
    assert_eq!(
        markers_left(site.path()),
        vec![
            "a/b/c/index.html still has the marker <!-- CLOSING_BAND".to_string(),
            "index.html still has the marker <!-- HERO_PICTURE".to_string(),
        ]
    );
}

#[test]
fn the_markers_are_filled_in_the_html_files_below_the_root_and_in_no_other_file() {
    let site = site_with(&[
        ("index.html", "<!-- HERO_PICTURE ci -->"),
        ("a/b/c/index.html", "<!-- HERO_PICTURE ui -->"),
        ("notes.txt", "<!-- HERO_PICTURE ci -->"),
    ]);
    assert_eq!(fill_tree(site.path(), &[]).unwrap(), 2);
    assert_eq!(fs::read_to_string(site.path().join("notes.txt")).unwrap(), "<!-- HERO_PICTURE ci -->");
    assert!(markers_left(site.path()).is_empty());
}
