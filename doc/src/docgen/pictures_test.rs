//! The pass that puts every picture of a finished page into a link: which pictures it takes, what the link says, where a cutout lies.

use super::*;

fn list() -> List {
    listed(
        "[[picture]]\naddress = \"/apps/a/desktop-1\"\nwide = [320, 100, 640, 400]\nphone = [320, 200, 400, 400]\n\
         [[picture]]\naddress = \"/heroes/*\"\nwhole = true\n",
    )
    .unwrap()
}

fn dress(page: &str, body: &str) -> (Option<String>, Report) {
    let mut report = Report::default();
    let html = format!("<html><head><title>x</title></head><body>{body}</body></html>");
    let out = dress_page(page, &html, &list(), &["de".to_string()], "Enlarge", &mut report);
    (out, report)
}

#[test]
fn a_picture_becomes_a_window_on_its_cutout_and_a_link_to_its_file() {
    let (out, report) = dress("apps/a.html", "<p><img class=\"shot big\" src=\"/apps/a/desktop-1.webp\" alt=\"The list\" width=\"1280\" height=\"800\"></p>");
    let out = out.unwrap();
    assert!(out.contains("<a class=\"pic shot big\" href=\"/apps/a/desktop-1.webp\" title=\"Enlarge\" data-i18n-attr=\"title:shell-enlarge\" data-text=\"13\""), "{out}");
    assert!(out.contains("--w:640;--r:1.6000;--z:200.000%;--x:-25.000%;--y:-12.500%;--r2:1.0000;--z2:320.000%;--x2:-25.000%;--y2:-25.000%"), "{out}");
    assert!(out.contains("<img src=\"/apps/a/desktop-1.webp\" alt=\"The list\" width=\"1280\" height=\"800\"><span class=\"pic-zoom\"></span></a></p>"), "{out}");
    assert!(out.contains("<script src=\"/gallery.js\" defer></script></head>"), "{out}");
    assert_eq!((report.pictures, report.cut, report.pages), (1, 1, 1));
}

#[test]
fn the_german_file_and_a_relative_address_have_the_same_cutout() {
    for (page, src) in [("de/a.html", "/apps/a/desktop-1.de.webp"), ("apps/a/docs/x.html", "../desktop-1.webp")] {
        let (out, _) = dress(page, &format!("<img src=\"{src}\" alt=\"x\" width=\"1280\" height=\"800\">"));
        assert!(out.unwrap().contains("--z:200.000%"), "{page} {src}");
    }
}

#[test]
fn a_picture_that_is_whole_on_purpose_says_no_size_of_words() {
    let (out, report) = dress("x.html", "<img src=\"/heroes/ci.webp\" alt=\"x\" width=\"600\" height=\"380\">");
    let out = out.unwrap();
    assert!(!out.contains("data-text") && out.contains("--z:100.000%;--x:0.000%;--y:0.000%"), "{out}");
    assert!(report.met.contains("/heroes/*"));
}

#[test]
fn a_small_a_silent_and_a_linked_picture_stay_as_they_are() {
    for body in [
        "<img src=\"/i.png\" alt=\"x\" width=\"32\" height=\"32\">",
        "<img src=\"/i.png\" alt=\"\" width=\"1280\" height=\"800\">",
        "<img src=\"/i.png\" alt=\"x\" aria-hidden=\"true\" width=\"1280\" height=\"800\">",
        "<a href=\"/x\"><img src=\"/i.png\" alt=\"x\" width=\"1280\" height=\"800\"></a>",
        "<nav><img src=\"/i.png\" alt=\"x\" width=\"1280\" height=\"800\"></nav>",
    ] {
        assert!(dress("x.html", body).0.is_none(), "{body}");
    }
    assert!(dress("x.html", "<a href=\"/x\">x</a><img src=\"/i.png\" alt=\"x\" width=\"1280\" height=\"800\">").0.is_some());
}

#[test]
fn a_cutout_that_is_not_in_its_picture_is_a_problem() {
    let (out, report) = dress("x.html", "<img src=\"/apps/a/desktop-1.webp\" alt=\"x\" width=\"800\" height=\"500\">");
    assert!(out.is_none() && report.problems.len() == 1, "{:?}", report.problems);
}

#[test]
fn the_list_of_the_repository_is_readable() {
    let list = listed(include_str!("../../../scripts/site_screens.toml")).unwrap();
    assert!(list.contains_key("/docs-flow/*") && list.values().any(|k| k.cuts.phone.is_some()));
}
