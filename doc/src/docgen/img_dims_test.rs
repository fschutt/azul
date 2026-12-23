use super::*;

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    b.extend_from_slice(&13u32.to_be_bytes());
    b.extend_from_slice(b"IHDR");
    b.extend_from_slice(&w.to_be_bytes());
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0]);
    b.extend_from_slice(&[0, 0, 0, 0]);
    b
}

fn gif_bytes(w: u16, h: u16) -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend_from_slice(&w.to_le_bytes());
    b.extend_from_slice(&h.to_le_bytes());
    b.extend_from_slice(&[0, 0, 0]);
    b
}

fn jpeg_bytes(w: u16, h: u16) -> Vec<u8> {
    let mut b = vec![0xff, 0xd8];
    b.extend_from_slice(&[0xff, 0xe0, 0x00, 0x10]);
    b.extend_from_slice(b"JFIF\0");
    b.extend_from_slice(&[1, 1, 0, 0, 1, 0, 1, 0, 0]);
    b.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 8]);
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&w.to_be_bytes());
    b.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    b
}

fn webp_bytes(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"RIFF".to_vec();
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(b"WEBPVP8X");
    b.extend_from_slice(&10u32.to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&(w - 1).to_le_bytes()[0..3]);
    b.extend_from_slice(&(h - 1).to_le_bytes()[0..3]);
    b
}

#[test]
fn the_size_is_read_from_the_header_of_each_kind_of_picture() {
    assert_eq!(dimensions(&png_bytes(640, 480)), Ok((640, 480)));
    assert_eq!(dimensions(&jpeg_bytes(1024, 768)), Ok((1024, 768)));
    assert_eq!(dimensions(&gif_bytes(120, 90)), Ok((120, 90)));
    assert_eq!(dimensions(&webp_bytes(412, 843)), Ok((412, 843)));
    assert_eq!(
        dimensions(b"<svg xmlns=\"x\" width=\"100\" height=\"50\"></svg>"),
        Ok((100, 50))
    );
}

#[test]
fn an_svg_has_the_size_of_its_width_and_height_else_of_its_view_box() {
    let both = "<svg width=\"1512\" height=\"810\" viewBox=\"0 0 10 5\"></svg>";
    assert_eq!(dimensions(both.as_bytes()), Ok((1512, 810)));
    let pixels = "<svg width=\"64px\" height=\"32px\"></svg>";
    assert_eq!(dimensions(pixels.as_bytes()), Ok((64, 32)));
    let view_box = "<svg viewBox=\"0 0 200 100\"></svg>";
    assert_eq!(dimensions(view_box.as_bytes()), Ok((200, 100)));
    let percent = "<svg width=\"100%\" height=\"100%\" viewBox=\"0, 0, 30, 20\"></svg>";
    assert_eq!(dimensions(percent.as_bytes()), Ok((30, 20)));
    assert!(dimensions(b"<svg></svg>").is_err());
}

/// A damaged file is an error with a reason. It is never a panic, whatever is cut off.
#[test]
fn a_damaged_file_is_an_error_and_not_a_panic() {
    assert!(dimensions(b"").is_err());
    assert!(dimensions(b"hello").is_err());
    assert!(dimensions(&png_bytes(0, 5)).unwrap_err().contains("zero"));
    for good in [png_bytes(9, 9), jpeg_bytes(9, 9), gif_bytes(9, 9), webp_bytes(9, 9), b"<svg width=\"9\" height=\"9\">".to_vec()] {
        for n in 0..good.len() {
            let _ = dimensions(&good[..n]);
        }
    }
    assert!(dimensions(&png_bytes(9, 9)[..10]).unwrap_err().contains("PNG"));
    assert!(dimensions(&jpeg_bytes(9, 9)[..12]).unwrap_err().contains("JPEG"));
    assert!(dimensions(&[0xff; 64]).is_err());
    let mut noise = vec![0xff, 0xd8];
    noise.extend((0..200u8).map(|i| i.wrapping_mul(37)));
    let _ = dimensions(&noise);
}

// ---- the pages ---------------------------------------------------------------------------------

struct Site {
    dir: tempfile::TempDir,
}

impl Site {
    fn new() -> Site {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("images")).unwrap();
        fs::create_dir_all(dir.path().join("guide")).unwrap();
        fs::write(dir.path().join("images/a.png"), png_bytes(300, 200)).unwrap();
        Site { dir }
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn page(&self, name: &str, html: &str) -> PathBuf {
        let path = self.root().join(name);
        fs::write(&path, html).unwrap();
        path
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root().join(name)).unwrap()
    }
}

#[test]
fn a_picture_without_a_size_gets_the_size_of_its_file_and_the_loading_hints() {
    let site = Site::new();
    site.page("index.html", "<p><img src=\"/images/a.png\" alt=\"x\"></p>");
    let report = annotate_tree(site.root()).unwrap();
    assert_eq!(
        site.read("index.html"),
        "<p><img src=\"/images/a.png\" alt=\"x\" width=\"300\" height=\"200\" loading=\"lazy\" decoding=\"async\"></p>"
    );
    assert_eq!((report.sized, report.had_size, report.pages_changed), (1, 0, 1));
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert!(verify_tree(site.root()).is_empty());
}

#[test]
fn sizing_the_listed_pages_leaves_the_other_pages_alone() {
    let site = Site::new();
    let mine = site.page("mine.html", "<img src=\"/images/a.png\" alt=\"\">");
    site.page("other.html", "<img src=\"/images/a.png\" alt=\"\">");
    let report = annotate_pages(site.root(), &[mine]).unwrap();
    assert_eq!((report.sized, report.pages_changed), (1, 1));
    assert!(site.read("mine.html").contains("width=\"300\" height=\"200\""));
    assert_eq!(site.read("other.html"), "<img src=\"/images/a.png\" alt=\"\">");
}

#[test]
fn sizing_the_listed_pages_gives_the_same_markup_as_sizing_the_tree() {
    let html = "<p><img src=\"/images/a.png\" alt=\"x\"></p>";
    let tree = Site::new();
    tree.page("index.html", html);
    annotate_tree(tree.root()).unwrap();
    let pages = Site::new();
    let page = pages.page("index.html", html);
    annotate_pages(pages.root(), &[page]).unwrap();
    assert_eq!(pages.read("index.html"), tree.read("index.html"));
}

#[test]
fn a_relative_address_is_read_from_the_folder_of_the_page() {
    let site = Site::new();
    site.page("guide/x.html", "<img src=\"../images/a.png\" alt=\"\">");
    annotate_tree(site.root()).unwrap();
    assert!(site.read("guide/x.html").contains("width=\"300\" height=\"200\""));
}

#[test]
fn an_address_with_a_query_or_a_percent_escape_finds_its_file() {
    let site = Site::new();
    fs::write(site.root().join("images/with space.png"), png_bytes(40, 20)).unwrap();
    site.page("index.html", "<img src=\"/images/with%20space.png?v=2\"><img src=\"/images/a.png#top\">");
    annotate_tree(site.root()).unwrap();
    let html = site.read("index.html");
    assert!(html.contains("width=\"40\" height=\"20\""), "{html}");
    assert!(html.contains("width=\"300\" height=\"200\""), "{html}");
}

#[test]
fn a_picture_that_has_its_size_keeps_it() {
    let site = Site::new();
    site.page("index.html", "<img src=\"/images/a.png\" width=\"10\" height=\"20\">");
    let report = annotate_tree(site.root()).unwrap();
    let html = site.read("index.html");
    assert!(html.contains("width=\"10\" height=\"20\""), "{html}");
    assert_eq!(html.matches("width=").count(), 1, "{html}");
    assert_eq!((report.sized, report.had_size), (0, 1));
}

#[test]
fn a_picture_with_one_side_gets_the_other_in_the_ratio_of_the_file() {
    let site = Site::new();
    site.page("index.html", "<img src=\"/images/a.png\" width=\"150\">");
    annotate_tree(site.root()).unwrap();
    assert!(site.read("index.html").contains("width=\"150\" height=\"100\""));
}

#[test]
fn a_picture_at_the_top_is_loaded_at_once_and_one_that_says_how_keeps_its_way() {
    let site = Site::new();
    site.page(
        "index.html",
        "<img class=\"hero-shot\" src=\"/images/a.png\"><img src=\"/images/a.png\" loading=\"eager\"><img class=\"nav-brand-logo\" src=\"/images/a.png\">",
    );
    annotate_tree(site.root()).unwrap();
    let html = site.read("index.html");
    assert!(!html.contains("loading=\"lazy\""), "{html}");
    assert_eq!(html.matches("width=\"300\"").count(), 3, "{html}");
}

#[test]
fn text_that_looks_like_a_picture_is_left_alone() {
    let site = Site::new();
    let html = "<script>var t = '<img src=\"x.png\">';</script><style>/* <img src=\"y.png\"> */</style><!-- <img src=\"z.png\"> -->";
    site.page("index.html", html);
    let report = annotate_tree(site.root()).unwrap();
    assert_eq!(site.read("index.html"), html);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
}

#[test]
fn a_self_closing_tag_keeps_its_slash() {
    let site = Site::new();
    site.page("index.html", "<img src=\"/images/a.png\"/>");
    annotate_tree(site.root()).unwrap();
    assert!(
        site.read("index.html").ends_with("width=\"300\" height=\"200\" loading=\"lazy\" decoding=\"async\" />"),
        "{}",
        site.read("index.html")
    );
}

#[test]
fn doing_it_twice_changes_nothing() {
    let site = Site::new();
    site.page("index.html", "<img src=\"/images/a.png\"><img src=\"/images/a.png\" width=\"5\" height=\"5\">");
    annotate_tree(site.root()).unwrap();
    let once = site.read("index.html");
    let report = annotate_tree(site.root()).unwrap();
    assert_eq!(site.read("index.html"), once);
    assert_eq!((report.sized, report.pages_changed), (0, 0));
}

// ---- the lint ----------------------------------------------------------------------------------

#[test]
fn a_picture_that_is_not_in_the_site_or_is_of_another_site_fails() {
    let site = Site::new();
    site.page("index.html", "<img src=\"/images/missing.png\"><img src=\"https://example.org/a.png\">");
    let report = annotate_tree(site.root()).unwrap();
    assert_eq!(report.problems.len(), 2, "{:?}", report.problems);
    assert!(report.problems[0].contains("index.html") && report.problems[0].contains("has no size"));
    assert!(report.problems.iter().any(|p| p.contains("its file is not in the site")));
}

#[test]
fn a_picture_in_a_box_with_an_aspect_ratio_passes() {
    let site = Site::new();
    site.page("index.html", "<img src=\"https://example.org/a.png\" style=\"aspect-ratio: 3 / 2\">");
    assert!(annotate_tree(site.root()).unwrap().problems.is_empty());
}

#[test]
fn a_size_that_is_not_a_number_of_pixels_is_named_and_not_overwritten() {
    let site = Site::new();
    site.page("index.html", "<img src=\"/images/a.png\" width=\"100%\" height=\"20\">");
    let report = annotate_tree(site.root()).unwrap();
    assert!(report.problems.iter().any(|p| p.contains("not a number of pixels")), "{:?}", report.problems);
    assert_eq!(site.read("index.html").matches("width=").count(), 1);
}

#[test]
fn a_file_that_cannot_be_read_as_a_picture_is_a_problem_with_its_reason() {
    let site = Site::new();
    fs::write(site.root().join("images/bad.png"), b"not a picture at all").unwrap();
    site.page("index.html", "<img src=\"/images/bad.png\">");
    let report = annotate_tree(site.root()).unwrap();
    assert!(
        report.problems.iter().any(|p| p.contains("bad.png") && p.contains("not a picture of a known kind")),
        "{:?}",
        report.problems
    );
}

#[test]
fn verifying_reports_and_does_not_write() {
    let site = Site::new();
    let html = "<img src=\"/images/a.png\">";
    site.page("index.html", html);
    let problems = verify_tree(site.root());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(site.read("index.html"), html);
}

/// The light and the dark file of a picture share one box. When their sizes differ, the page
/// shifts at the change of the theme.
#[test]
fn a_light_and_a_dark_picture_of_different_sizes_fail() {
    let site = Site::new();
    fs::write(site.root().join("images/b.light.png"), png_bytes(300, 200)).unwrap();
    fs::write(site.root().join("images/b.dark.png"), png_bytes(300, 201)).unwrap();
    site.page("index.html", "<img src=\"/images/b.light.png\"><img src=\"/images/b.dark.png\">");
    let report = annotate_tree(site.root()).unwrap();
    assert!(
        report.problems.iter().any(|p| p.contains("b.light.png") && p.contains("its dark twin is 300x201")),
        "{:?}",
        report.problems
    );
    fs::write(site.root().join("images/b.dark.png"), png_bytes(300, 200)).unwrap();
    let clean = Site::new();
    fs::write(clean.root().join("images/b.light.png"), png_bytes(300, 200)).unwrap();
    fs::write(clean.root().join("images/b.dark.png"), png_bytes(300, 200)).unwrap();
    clean.page("index.html", "<img src=\"/images/b.light.png\"><img src=\"/images/b.dark.png\">");
    assert!(annotate_tree(clean.root()).unwrap().problems.is_empty());
}

#[test]
fn the_list_of_exceptions_is_empty_or_every_entry_has_a_reason() {
    for (part, reason) in ALLOWED {
        assert!(!part.is_empty() && reason.split_whitespace().count() >= 3, "{part}");
    }
}

/// `x/index.html` holds the same page as `x.html`. A relative address written for `x.html` does not
/// reach its file from the twin, and the pass makes it right for both.
#[test]
fn the_twin_of_a_page_gets_an_address_that_reaches_the_picture() {
    let site = Site::new();
    fs::create_dir_all(site.root().join("guide/topic")).unwrap();
    let html = "<img src=\"images/a.png\" alt=\"x\">";
    fs::create_dir_all(site.root().join("guide/images")).unwrap();
    fs::write(site.root().join("guide/images/a.png"), png_bytes(30, 20)).unwrap();
    site.page("guide/topic.html", html);
    site.page("guide/topic/index.html", html);
    let report = annotate_tree(site.root()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.fixed, 1);
    let twin = site.read("guide/topic/index.html");
    assert!(twin.contains("src=\"/guide/images/a.png\"") && twin.contains("width=\"30\" height=\"20\""), "{twin}");
    let flat = site.read("guide/topic.html");
    assert!(flat.contains("src=\"images/a.png\"") && flat.contains("width=\"30\" height=\"20\""), "{flat}");
}

#[test]
fn a_page_that_is_no_twin_keeps_an_address_that_does_not_reach_its_file() {
    let site = Site::new();
    fs::create_dir_all(site.root().join("lonely")).unwrap();
    site.page("lonely/index.html", "<img src=\"../images/a.png\">");
    let report = annotate_tree(site.root()).unwrap();
    assert_eq!(report.fixed, 0);
    assert!(site.read("lonely/index.html").contains("src=\"../images/a.png\""));
}

#[test]
fn every_html_page_below_the_root_is_sized_at_any_depth_and_no_other_file_is_touched() {
    let site = Site::new();
    fs::create_dir_all(site.root().join("guide/deep/er")).unwrap();
    let html = "<img src=\"/images/a.png\" alt=\"\">";
    for name in ["index.html", "guide/a.html", "guide/deep/er/b.html", "page.htm", "notes.txt"] {
        site.page(name, html);
    }
    let report = annotate_tree(site.root()).unwrap();
    assert_eq!((report.sized, report.pages_changed), (3, 3));
    for name in ["index.html", "guide/a.html", "guide/deep/er/b.html"] {
        assert!(site.read(name).contains("width=\"300\" height=\"200\""), "{name}");
    }
    for name in ["page.htm", "notes.txt"] {
        assert_eq!(site.read(name), html, "{name}");
    }
}

#[test]
fn a_picture_with_a_german_file_is_german_on_a_german_page_and_named_on_the_others() {
    let site = Site::new();
    fs::create_dir_all(site.root().join("de")).unwrap();
    fs::write(site.root().join("images/a.de.png"), png_bytes(300, 200)).unwrap();
    fs::write(site.root().join("images/b.png"), png_bytes(30, 20)).unwrap();
    let html = "<img src=\"/images/a.png\" alt=\"x\"><img src=\"/images/b.png\" alt=\"y\">";
    site.page("index.html", html);
    site.page("de/index.html", html);
    let report = annotate_tree(site.root()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.in_languages, 2);
    let (english, german) = (site.read("index.html"), site.read("de/index.html"));
    assert!(english.contains("<img src=\"/images/a.png\" alt=\"x\" data-src-de=\"/images/a.de.png\""), "{english}");
    assert!(german.contains("<img src=\"/images/a.de.png\" alt=\"x\" width=\"300\""), "{german}");
    for page in [&english, &german] {
        assert!(page.contains("<img src=\"/images/b.png\" alt=\"y\" width=\"30\""), "no German file: the English picture stays: {page}");
    }
    annotate_tree(site.root()).unwrap();
    assert_eq!((site.read("index.html"), site.read("de/index.html")), (english, german), "a second pass changes nothing");
}

#[test]
fn a_german_picture_of_another_size_is_a_problem() {
    let site = Site::new();
    fs::write(site.root().join("images/a.de.png"), png_bytes(300, 201)).unwrap();
    site.page("index.html", "<img src=\"/images/a.png\" alt=\"x\">");
    let report = annotate_tree(site.root()).unwrap();
    assert!(report.problems.iter().any(|p| p.contains("a.de.png is 300x201")), "{:?}", report.problems);
}
