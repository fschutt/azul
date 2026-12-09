use super::*;

/// A small scene data: one app with a phone scene and two desktop scenes.
const SMALL: &str = r#"
schema = 1

[platform.mobile]
width = 412
height = 915
scale = 2
preset = "pixel8"
crop_top = 48
crop_bottom = 24
quality = 80
max_bytes = 1000

[platform.desktop]
width = 1280
height = 800
scale = 1
quality = 82
max_bytes = 1000

[budget]
app_bytes = 2500

[look]
theme = "flora"
mode = "light"

[[app]]
package = "AzWriter"
slug = "docs"
name = "Azlin Docs"

[[app.scene]]
platform = "mobile"
name = "Document"
key = "document"
alt = "A document on a phone."

[[app.scene]]
platform = "desktop"
name = "Document"
key = "document"
alt = "A document with its sidebar."

[[app.scene]]
platform = "desktop"
name = "Insert"
alt = "The Insert tab."
key = "insert-tab"
strip = false
"#;

/// A lossy WebP of 16 x 8 pixels, made by cwebp.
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

/// The manifest of the small data, with the sizes of its scenes.
fn manifest() -> String {
    r#"{
 "schema": 1, "slug": "docs", "name": "Azlin Docs", "package": "AzWriter",
 "screens": [
  {"id": "mobile-1", "platform": "mobile", "name": "Document", "alt": "A document on a phone.", "key": "document", "file": "mobile-1.webp",
   "width": 412, "height": 843, "scale": 2, "pixel_width": 824, "pixel_height": 1686, "bytes": 800},
  {"id": "desktop-1", "platform": "desktop", "name": "Document", "alt": "A document with its sidebar.", "key": "document", "file": "desktop-1.webp",
   "width": 1280, "height": 800, "scale": 1, "pixel_width": 1280, "pixel_height": 800, "bytes": 900},
  {"id": "desktop-2", "platform": "desktop", "name": "Insert", "alt": "The Insert tab.", "key": "insert-tab", "strip": false, "file": "desktop-2.webp",
   "width": 1280, "height": 800, "scale": 1, "pixel_width": 1280, "pixel_height": 800, "bytes": 700}
 ]
}"#
    .to_string()
}

/// A folder `docs/` in a temp root with the three files and the manifest of the small data.
fn folder(root: &Path) -> PathBuf {
    let dir = root.join("docs");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("mobile-1.webp"), lossy_file(824, 1686, 800)).unwrap();
    fs::write(dir.join("desktop-1.webp"), lossy_file(1280, 800, 900)).unwrap();
    fs::write(dir.join("desktop-2.webp"), lossy_file(1280, 800, 700)).unwrap();
    fs::write(dir.join("screens.json"), manifest()).unwrap();
    dir
}

#[test]
fn the_header_of_a_lossy_file_gives_its_size() {
    assert_eq!(webp_dimensions(&LOSSY_16X8), Some((16, 8)));
    assert_eq!(webp_dimensions(&lossy_file(824, 1686, 100)), Some((824, 1686)));
}

#[test]
fn the_header_of_a_lossless_file_gives_its_size() {
    let mut buf = Vec::new();
    let pixels = vec![200u8; 20 * 12 * 3];
    image::codecs::webp::WebPEncoder::new_lossless(&mut buf)
        .encode(&pixels, 20, 12, image::ExtendedColorType::Rgb8)
        .unwrap();
    assert_eq!(webp_dimensions(&buf), Some((20, 12)));
}

#[test]
fn the_header_of_an_extended_file_gives_its_canvas() {
    let mut b = vec![0u8; 40];
    b[0..4].copy_from_slice(b"RIFF");
    b[8..12].copy_from_slice(b"WEBP");
    b[12..16].copy_from_slice(b"VP8X");
    b[24..27].copy_from_slice(&[0x03, 0x01, 0x00]); // the width minus one: 259
    b[27..30].copy_from_slice(&[0x07, 0x00, 0x00]);
    assert_eq!(webp_dimensions(&b), Some((260, 8)));
}

#[test]
fn a_file_that_is_no_webp_has_no_size() {
    assert_eq!(webp_dimensions(b""), None);
    assert_eq!(webp_dimensions(&[0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 16, 0, 0, 0, 8, 8, 2, 0, 0, 0, 1]), None);
    let mut b = LOSSY_16X8.to_vec();
    b[24] = 0; // the start code is broken
    assert_eq!(webp_dimensions(&b), None);
}

#[test]
fn the_scene_data_of_the_repository_reads() {
    let d = data(DATA_TOML).expect("scripts/site_screens.toml reads");
    assert!(!d.apps.is_empty());
    let mut slugs: Vec<&str> = d.apps.iter().map(|a| a.slug.as_str()).collect();
    slugs.sort_unstable();
    slugs.dedup();
    assert_eq!(slugs.len(), d.apps.len(), "a slug is used twice");
    for app in &d.apps {
        // An app may show the desktop only (`platforms = ["desktop"]` in the data), so it needs one scene, not one of each platform.
        assert!(!app.scenes.is_empty(), "{} has no scene", app.slug);
        for scene in &app.scenes {
            assert!(!scene.name.trim().is_empty() && !scene.alt.trim().is_empty(), "{}: a scene has no name or no alt", app.slug);
            assert!(
                !scene.key.is_empty() && scene.key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{}: the key {:?} is not lowercase words",
                app.slug,
                scene.key
            );
        }
        for platform in [Platform::Mobile, Platform::Desktop] {
            let mut keys: Vec<&str> = app.scenes.iter().filter(|s| s.platform == platform).map(|s| s.key.as_str()).collect();
            keys.sort_unstable();
            let before = keys.len();
            keys.dedup();
            assert_eq!(keys.len(), before, "{}: a key is used twice on {}", app.slug, platform.word());
        }
    }
    for p in ["mobile", "desktop"] {
        let spec = &d.platform[p];
        assert!(spec.scale == 1 || spec.scale == 2, "{p}: at most 2x");
        assert!(spec.max_bytes <= d.budget.app_bytes);
    }
}

#[test]
fn a_fit_folder_loads_in_the_order_of_the_manifest() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    let app = check_against(SMALL, &dir).expect("fit");
    assert_eq!(app.slug, "docs");
    assert_eq!(app.mobile().count(), 1);
    assert_eq!(app.desktop().count(), 2);
    assert_eq!(app.url(&app.screens[1]), "/apps/docs/desktop-1.webp");
    // The phone screens come first.
    let first: Vec<&str> = app.screens.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(first, ["mobile-1", "desktop-1", "desktop-2"]);
}

fn problems_of(dir: &Path) -> String {
    check_against(SMALL, dir).expect_err("not fit").join("\n")
}

#[test]
fn the_strip_leaves_out_a_picture_made_for_a_feature_section() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    let app = check_against(SMALL, &dir).expect("fit");
    let strip: Vec<&str> = app.strip_screens().map(|s| s.id.as_str()).collect();
    assert_eq!(strip, ["mobile-1", "desktop-1"]);
    assert_eq!(app.by_key(Platform::Desktop, "insert-tab").map(|s| s.id.as_str()), Some("desktop-2"));
    assert_eq!(app.by_key(Platform::Mobile, "insert-tab"), None, "a key belongs to its platform");
    assert_eq!(app.by_key(Platform::Mobile, "document").map(|s| s.id.as_str()), Some("mobile-1"));
    assert_eq!(app.by_key(Platform::Desktop, "document").map(|s| s.id.as_str()), Some("desktop-1"));
    assert_eq!(app.by_key(Platform::Desktop, "nothing"), None);
}

#[test]
fn a_key_or_a_strip_flag_that_differs_from_the_data_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("screens.json"), manifest().replace("\"key\": \"insert-tab\"", "\"key\": \"other\"")).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs desktop-2 (Insert): the key or the strip flag differs from the data"), "{p}");
    fs::write(dir.join("screens.json"), manifest().replace("\"strip\": false", "\"strip\": true")).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs desktop-2 (Insert): the key or the strip flag differs from the data"), "{p}");
}

#[test]
fn a_missing_picture_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::remove_file(dir.join("desktop-2.webp")).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs desktop-2 (Insert): desktop-2.webp is not readable"), "{p}");
}

#[test]
fn a_picture_of_the_wrong_size_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("mobile-1.webp"), lossy_file(412, 843, 800)).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs mobile-1 (Document): the file is 412x843 pixels, screens.json says 824x1686"), "{p}");
}

#[test]
fn a_file_that_is_no_webp_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("desktop-1.webp"), vec![7u8; 900]).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs desktop-1 (Document): desktop-1.webp is not a WebP file"), "{p}");
}

#[test]
fn a_picture_over_its_budget_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("desktop-1.webp"), lossy_file(1280, 800, 1200)).unwrap();
    let manifest = manifest().replace("\"bytes\": 900", "\"bytes\": 1200");
    fs::write(dir.join("screens.json"), manifest).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs desktop-1 (Document): 1200 bytes, the budget of a desktop picture is 1000"), "{p}");
}

#[test]
fn the_bytes_of_all_pictures_of_an_app_have_a_budget() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    for (file, len) in [("mobile-1.webp", 1000), ("desktop-1.webp", 1000), ("desktop-2.webp", 1000)] {
        fs::write(dir.join(file), lossy_file(if file.starts_with("mobile") { 824 } else { 1280 }, if file.starts_with("mobile") { 1686 } else { 800 }, len)).unwrap();
    }
    let manifest = manifest()
        .replace("\"bytes\": 800", "\"bytes\": 1000")
        .replace("\"bytes\": 900", "\"bytes\": 1000")
        .replace("\"bytes\": 700", "\"bytes\": 1000");
    fs::write(dir.join("screens.json"), manifest).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs: 3000 bytes of pictures, the budget of this app is 2500"), "{p}");
}

#[test]
fn an_app_may_have_a_budget_of_its_own() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    for (file, len) in [("mobile-1.webp", 1000), ("desktop-1.webp", 1000), ("desktop-2.webp", 1000)] {
        let (w, h) = if file.starts_with("mobile") { (824, 1686) } else { (1280, 800) };
        fs::write(dir.join(file), lossy_file(w, h, len)).unwrap();
    }
    let manifest = manifest().replace("\"bytes\": 800", "\"bytes\": 1000").replace("\"bytes\": 900", "\"bytes\": 1000").replace("\"bytes\": 700", "\"bytes\": 1000");
    fs::write(dir.join("screens.json"), manifest).unwrap();
    let bigger = SMALL.replace("name = \"Azlin Docs\"", "name = \"Azlin Docs\"\napp_bytes = 3000");
    assert!(check_against(&bigger, &dir).is_ok(), "the app's own budget lets it through");
    let p = problems_of(&dir);
    assert!(p.contains("the budget of this app is 2500"), "{p}");
}

#[test]
fn bytes_that_the_manifest_gets_wrong_are_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("screens.json"), manifest().replace("\"bytes\": 700", "\"bytes\": 701")).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs desktop-2 (Insert): screens.json says 701 bytes, the file has 700"), "{p}");
}

#[test]
fn a_manifest_that_differs_from_the_data_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("screens.json"), manifest().replace("The Insert tab.", "Something else.")).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("docs desktop-2 (Insert): the name or the alt text differs from the data"), "{p}");
    fs::write(dir.join("screens.json"), manifest().replace("\"id\": \"desktop-2\"", "\"id\": \"desktop-3\"")).unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("screens.json lists"), "{p}");
}

#[test]
fn a_file_that_no_scene_owns_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    fs::write(dir.join("old-1.webp"), b"x").unwrap();
    let p = problems_of(&dir);
    assert!(p.contains("old-1.webp is in the folder but not in screens.json"), "{p}");
}

#[test]
fn a_folder_with_another_slug_than_its_manifest_is_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder(root.path());
    let moved = root.path().join("sheets");
    fs::rename(&dir, &moved).unwrap();
    let p = check_against(SMALL, &moved).expect_err("not fit").join("\n");
    assert!(p.contains("screens.json names the slug docs"), "{p}");
    assert!(p.contains("no [[app]] of scripts/site_screens.toml has this slug"), "{p}");
}

#[test]
fn publishing_copies_the_images_to_the_apps_folder() {
    // The real data names the real apps, so the input is built from it: one folder per app of the data.
    let d = data(DATA_TOML).unwrap();
    let project = tempfile::tempdir().unwrap();
    let input = input_dir(project.path());
    for app in &d.apps {
        let dir = input.join(&app.slug);
        fs::create_dir_all(&dir).unwrap();
        let mut counts: BTreeMap<Platform, usize> = BTreeMap::new();
        let mut screens = Vec::new();
        for scene in &app.scenes {
            let n = counts.entry(scene.platform).or_insert(0);
            *n += 1;
            let spec = &d.platform[scene.platform.word()];
            let id = format!("{}-{}", scene.platform.word(), n);
            let file = format!("{id}.webp");
            let (width, height) = (spec.width, spec.picture_height());
            let (pw, ph) = (width * spec.scale, height * spec.scale);
            fs::write(dir.join(&file), lossy_file(pw as u16, ph as u16, 400)).unwrap();
            screens.push(format!(
                r#"{{"id":"{id}","platform":"{}","name":{:?},"alt":{:?},"key":{:?},"strip":{},"file":"{file}","width":{},"height":{},"scale":{},"pixel_width":{pw},"pixel_height":{ph},"bytes":400}}"#,
                scene.platform.word(), scene.name, scene.alt, scene.key, scene.strip, width, height, spec.scale
            ));
        }
        fs::write(
            dir.join("screens.json"),
            format!(
                r#"{{"schema":1,"slug":{:?},"name":{:?},"package":{:?},"screens":[{}]}}"#,
                app.slug, app.name, app.package, screens.join(",")
            ),
        )
        .unwrap();
    }
    let site = tempfile::tempdir().unwrap();
    let copied = publish(project.path(), site.path(), false).expect("publishes");
    let total: usize = d.apps.iter().map(|a| a.scenes.len()).sum();
    assert_eq!(copied, total);
    for app in &d.apps {
        // the first scene of the app: its platform's first file (an app may show the desktop only)
        let first = format!("{}-1.webp", app.scenes[0].platform.word());
        assert!(site.path().join("apps").join(&app.slug).join(first).is_file());
        // The pages carry the texts. The manifest is not published.
        assert!(!site.path().join("apps").join(&app.slug).join("screens.json").exists());
    }
}

#[test]
fn a_folder_of_a_listed_app_that_is_missing_fails_the_load() {
    let root = tempfile::tempdir().unwrap();
    let problems = load(root.path()).expect_err("every app of the data needs its folder");
    assert!(problems.iter().any(|p| p.contains("screens.json is not readable")), "{problems:?}");
    fs::create_dir_all(root.path().join("stray")).unwrap();
    let problems = load(root.path()).expect_err("a stray folder is named");
    assert!(problems.iter().any(|p| p.contains("stray/ is in")), "{problems:?}");
}

#[test]
fn without_an_input_folder_nothing_is_published_unless_it_is_required() {
    let project = tempfile::tempdir().unwrap();
    let site = tempfile::tempdir().unwrap();
    assert_eq!(load_input(project.path(), false).unwrap(), None);
    let err = load_input(project.path(), true).expect_err("required");
    assert!(err[0].contains("the build requires the screenshots"), "{err:?}");
    assert_eq!(publish(project.path(), site.path(), false).unwrap(), 0);
    assert!(!site.path().join("apps").exists());
    let err = publish(project.path(), site.path(), true).expect_err("required");
    assert!(err.to_string().contains("the build requires the screenshots"), "{err}");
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
fn a_site_whose_pages_show_every_screenshot_is_fit() {
    let site = site_with(&[
        ("apps/docs/mobile-1.webp", "x"),
        ("apps/docs/desktop-1.webp", "x"),
        ("index.html", r#"<img src="/apps/docs/mobile-1.webp" alt="a">"#),
        ("apps/docs/index.html", r#"<img src="/apps/docs/mobile-1.webp"><img src="/apps/docs/desktop-1.webp">"#),
    ]);
    assert_eq!(verify_tree(site.path()), Vec::<String>::new());
}

#[test]
fn a_screenshot_that_no_page_shows_is_named() {
    let site = site_with(&[
        ("apps/docs/mobile-1.webp", "x"),
        ("apps/docs/desktop-1.webp", "x"),
        ("index.html", r#"<img src="/apps/docs/mobile-1.webp">"#),
    ]);
    assert_eq!(verify_tree(site.path()), ["/apps/docs/desktop-1.webp is in the site but no page shows it"]);
}

#[test]
fn a_page_that_shows_a_missing_screenshot_is_named() {
    let site = site_with(&[
        ("apps/docs/mobile-1.webp", "x"),
        ("index.html", r#"<img src="/apps/docs/mobile-1.webp"><img src="/apps/docs/desktop-9.webp" alt="b">"#),
    ]);
    assert_eq!(verify_tree(site.path()), ["index.html shows /apps/docs/desktop-9.webp, which is not in the site"]);
}

#[test]
fn a_site_without_screenshots_and_pages_that_show_none_is_fit() {
    let site = site_with(&[("index.html", "<p>a page</p>"), ("ui/index.html", r#"<a href="/apps/docs">x</a>"#)]);
    assert_eq!(verify_tree(site.path()), Vec::<String>::new());
}

/// A small scene data with a scene that crops the bands of its own: a desktop window on a phone display (48 and 58 points) and a
/// phone scene that keeps the band at the foot (crop_bottom 0).
const SMALL_CROPS: &str = r#"
schema = 1

[platform.mobile]
width = 412
height = 915
scale = 2
preset = "pixel8"
crop_top = 0
crop_bottom = 24
quality = 80
max_bytes = 1000

[platform.desktop]
width = 1280
height = 800
scale = 1
quality = 82
max_bytes = 1000

[budget]
app_bytes = 5000

[look]
theme = "flora"
mode = "light"

[[app]]
package = "AzCalendar"
slug = "calendar"
name = "AzCalendar"

[[app.scene]]
platform = "mobile"
name = "Week"
key = "week"
alt = "A week on a phone."

[[app.scene]]
platform = "mobile"
name = "Canvas"
key = "canvas"
alt = "A canvas on a phone, with its keys."
crop_bottom = 0

[[app.scene]]
platform = "desktop"
name = "Week"
key = "week"
alt = "The week view."

[[app.scene]]
platform = "desktop"
name = "Print"
key = "print"
alt = "The Print page."
preset = "pixel8"
crop_top = 48
crop_bottom = 58
"#;

fn manifest_crops() -> String {
    r#"{
 "schema": 1, "slug": "calendar", "name": "AzCalendar", "package": "AzCalendar",
 "screens": [
  {"id": "mobile-1", "platform": "mobile", "name": "Week", "alt": "A week on a phone.", "key": "week", "file": "mobile-1.webp",
   "width": 412, "height": 891, "scale": 2, "pixel_width": 824, "pixel_height": 1782, "bytes": 500},
  {"id": "mobile-2", "platform": "mobile", "name": "Canvas", "alt": "A canvas on a phone, with its keys.", "key": "canvas", "file": "mobile-2.webp",
   "width": 412, "height": 915, "scale": 2, "pixel_width": 824, "pixel_height": 1830, "bytes": 500},
  {"id": "desktop-1", "platform": "desktop", "name": "Week", "alt": "The week view.", "key": "week", "file": "desktop-1.webp",
   "width": 1280, "height": 800, "scale": 1, "pixel_width": 1280, "pixel_height": 800, "bytes": 500},
  {"id": "desktop-2", "platform": "desktop", "name": "Print", "alt": "The Print page.", "key": "print", "file": "desktop-2.webp",
   "width": 1280, "height": 694, "scale": 1, "pixel_width": 1280, "pixel_height": 694, "bytes": 500}
 ]
}"#
    .to_string()
}

fn folder_crops(root: &Path) -> PathBuf {
    let dir = root.join("calendar");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("mobile-1.webp"), lossy_file(824, 1782, 500)).unwrap();
    fs::write(dir.join("mobile-2.webp"), lossy_file(824, 1830, 500)).unwrap();
    fs::write(dir.join("desktop-1.webp"), lossy_file(1280, 800, 500)).unwrap();
    fs::write(dir.join("desktop-2.webp"), lossy_file(1280, 694, 500)).unwrap();
    fs::write(dir.join("screens.json"), manifest_crops()).unwrap();
    dir
}

#[test]
fn a_scene_may_crop_other_bands_than_its_platform() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder_crops(root.path());
    check_against(SMALL_CROPS, &dir).expect("the pictures have the heights their scenes declare");
}

#[test]
fn a_picture_of_the_height_of_its_platform_is_named_when_its_scene_crops_its_own_bands() {
    let root = tempfile::tempdir().unwrap();
    let dir = folder_crops(root.path());
    let wrong = manifest_crops().replace("\"height\": 694, \"scale\": 1, \"pixel_width\": 1280, \"pixel_height\": 694", "\"height\": 800, \"scale\": 1, \"pixel_width\": 1280, \"pixel_height\": 800");
    fs::write(dir.join("screens.json"), wrong).unwrap();
    fs::write(dir.join("desktop-2.webp"), lossy_file(1280, 800, 500)).unwrap();
    let p = check_against(SMALL_CROPS, &dir).expect_err("not fit").join("\n");
    assert!(p.contains("calendar desktop-2 (Print): the size 1280x800 at 1x is not the picture of the scene (1280x694 at 1x)"), "{p}");
}

#[test]
fn publishing_copies_the_images_of_every_scene_at_the_size_of_the_scene() {
    // The same as `publishing_copies_the_images_to_the_apps_folder`, with the height each scene declares: a scene may crop
    // other bands than its platform (the Print page of AzCalendar, a phone scene that keeps the band at the foot).
    let d = data(DATA_TOML).unwrap();
    let project = tempfile::tempdir().unwrap();
    let input = input_dir(project.path());
    for app in &d.apps {
        let dir = input.join(&app.slug);
        fs::create_dir_all(&dir).unwrap();
        let mut counts: BTreeMap<Platform, usize> = BTreeMap::new();
        let mut screens = Vec::new();
        for scene in &app.scenes {
            let n = counts.entry(scene.platform).or_insert(0);
            *n += 1;
            let spec = &d.platform[scene.platform.word()];
            let id = format!("{}-{}", scene.platform.word(), n);
            let file = format!("{id}.webp");
            let (width, height) = (spec.width, scene.picture_height(spec));
            let (pw, ph) = (width * spec.scale, height * spec.scale);
            fs::write(dir.join(&file), lossy_file(pw as u16, ph as u16, 400)).unwrap();
            screens.push(format!(
                r#"{{"id":"{id}","platform":"{}","name":{:?},"alt":{:?},"key":{:?},"strip":{},"file":"{file}","width":{},"height":{},"scale":{},"pixel_width":{pw},"pixel_height":{ph},"bytes":400}}"#,
                scene.platform.word(), scene.name, scene.alt, scene.key, scene.strip, width, height, spec.scale
            ));
        }
        fs::write(
            dir.join("screens.json"),
            format!(
                r#"{{"schema":1,"slug":{:?},"name":{:?},"package":{:?},"screens":[{}]}}"#,
                app.slug, app.name, app.package, screens.join(",")
            ),
        )
        .unwrap();
    }
    let site = tempfile::tempdir().unwrap();
    let copied = publish(project.path(), site.path(), false).expect("publishes");
    let total: usize = d.apps.iter().map(|a| a.scenes.len()).sum();
    assert_eq!(copied, total);
}
