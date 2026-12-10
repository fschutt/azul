use super::*;
use crate::docgen::{product_page, site_map::SiteMap};

fn map() -> SiteMap {
    apps::site_map()
}

fn tones_of(product: &str) -> Tones {
    orb::accent_tones(&map().product(product).unwrap_or_else(|| panic!("{product}")).accent)
}

/// The icon links of a page, as written in its head.
fn icon_hrefs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tag in html.split("<link ").skip(1) {
        let tag = &tag[..tag.find('>').unwrap()];
        if tag.contains("rel=\"icon\"") || tag.contains("rel=\"apple-touch-icon\"") || tag.contains("rel='icon'") {
            let at = tag.find("href=").unwrap() + 6;
            let quote = tag.as_bytes()[at - 1] as char;
            out.push(tag[at..at + tag[at..].find(quote).unwrap()].to_string());
        }
    }
    out
}

/// The product pages as the build writes them, by the path of the page.
fn page(path: &str) -> String {
    product_page::pages(&SiteMap::embedded())
        .into_iter()
        .find(|(p, _)| p == path)
        .unwrap_or_else(|| panic!("{path}"))
        .1
}

// ---- the drawing -------------------------------------------------------------------------------

#[test]
fn the_svg_is_the_logo_without_its_blur_in_the_tones_of_the_product() {
    for product in &map().products {
        let tones = orb::accent_tones(&product.accent);
        let svg = svg(&tones);
        assert!(svg.contains(&format!("stop-color=\"{}\"", tones.hi)), "{}", product.id);
        assert!(svg.contains(&format!("stop-color=\"{}\"", tones.lo)), "{}", product.id);
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 26.458 26.458\">"), "{svg}");
        for absent in ["filter", "feGaussianBlur", "<text", "<script", "<image", "style="] {
            assert!(!svg.contains(absent), "{}: {absent}", product.id);
        }
        assert!(svg.len() < 2000, "{}: {} bytes", product.id, svg.len());
        // the same shapes: one disc, one arrow
        assert_eq!(svg.matches("<circle").count(), 1);
        assert_eq!(svg.matches("<path").count(), 1);
    }
}

#[test]
fn the_numbers_are_the_ones_of_the_logo() {
    let logo = include_str!("../../templates/logo.svg");
    for needle in [
        "viewBox=\"0 0 26.458 26.458\"",
        "cx=\"13.229\" cy=\"13.229\" r=\"12.434\"",
        "stroke-width=\"1.1815\"",
        "cx=\"7.0852\" cy=\"6.1995\" r=\"10.268\"",
        "matrix(1.9882 1.4077 -1.6338 2.3076 3.6338 -19.845)",
        "x1=\"3.8576\" x2=\"21.816\" y1=\"7.9598\" y2=\"18.835\"",
        "matrix(1.2604 0 0 1.2604 -3.4443 -3.4443)",
        "matrix(1.2604 0 0 1.2604 -3.5158 -344.46)",
        "matrix(1.3553,0,0,1.3553,147.44,126.88)",
        ARROW_PATH,
        "stop-color=\"#bf953f\" offset=\"0\"",
        "stop-color=\"#b38728\" offset=\".49454\"",
        "stop-color=\"#aa771c\" offset=\"1\"",
    ] {
        assert!(logo.contains(needle), "the logo has no `{needle}`");
    }
    let drawn = svg(&tones_of("ci"));
    for needle in ["matrix(1.9882 1.4077 -1.6338 2.3076 3.6338 -19.845)", "matrix(1.2604 0 0 1.2604 -3.4443 -3.4443)", ARROW_PATH] {
        assert!(drawn.contains(needle), "the icon has no `{needle}`");
    }
}

#[test]
fn the_corners_of_the_arrow_are_the_ones_of_its_path() {
    // `m` then `l`-style relative pairs, as the logo writes the path
    let path = ARROW_PATH.trim_end_matches('z');
    let mut numbers: Vec<f64> = Vec::new();
    let mut token = String::new();
    for c in path.trim_start_matches('m').chars() {
        if c == ' ' || (c == '-' && !token.is_empty()) {
            if !token.is_empty() {
                numbers.push(token.parse().unwrap());
                token.clear();
            }
        }
        if c != ' ' {
            token.push(c);
        }
    }
    numbers.push(token.parse().unwrap());
    assert_eq!(numbers.len(), 12);
    let mut at = (numbers[0], numbers[1]);
    let mut corners = vec![at];
    for pair in numbers[2..].chunks(2) {
        at = (at.0 + pair[0], at.1 + pair[1]);
        corners.push(at);
    }
    assert_eq!(corners.len(), ARROW_CORNERS.len());
    for (a, b) in corners.iter().zip(ARROW_CORNERS.iter()) {
        assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3, "{a:?} against {b:?}");
    }
}

#[test]
fn the_png_is_a_png_of_the_size_with_a_clear_corner_a_disc_and_a_white_arrow() {
    for size in SIZES {
        let bytes = png(&tones_of("storage"), size).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (size, size));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        let px = |x: u32, y: u32| {
            let i = ((y * size + x) * 4) as usize;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };
        assert_eq!(px(0, 0)[3], 0, "{size}: the corner is clear");
        assert_eq!(px(size - 1, size - 1)[3], 0, "{size}: the other corner is clear");
        let side = px(size / 8 + 1, size / 2);
        assert_eq!(side[3], 255, "{size}: the disc is solid");
        assert!(side[0] > side[2], "{size}: the Storage Server is pink, not blue: {side:?}");
        let white = buf.chunks(4).filter(|p| p[0] > 245 && p[1] > 245 && p[2] > 245 && p[3] == 255).count();
        assert!(white > (size * size / 40) as usize, "{size}: the arrow is white, {white} pixels");
    }
}

#[test]
fn a_png_is_small() {
    let tones = tones_of("ci");
    assert!(png(&tones, 32).unwrap().len() < 6_000);
    assert!(png(&tones, 180).unwrap().len() < 60_000);
}

#[test]
fn the_products_have_different_icons_and_the_ui_keeps_the_blue_of_the_logo() {
    let all = files(&map()).unwrap();
    let get = |path: &str| all.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("{path}")).1.clone();
    let m = map();
    let products: Vec<&str> = m.products.iter().map(|p| p.id.as_str()).collect();
    assert!(products.len() >= 6, "{products:?}");
    for (i, a) in products.iter().enumerate() {
        for b in &products[i + 1..] {
            assert_ne!(get(&svg_path(a)), get(&svg_path(b)), "{a} and {b} share an svg");
            assert_ne!(get(&png_path(a, 32)), get(&png_path(b, 32)), "{a} and {b} share a png");
            assert_ne!(get(&png_path(a, 180)), get(&png_path(b, 180)), "{a} and {b} share a big png");
        }
    }
    let ui = String::from_utf8(get(&svg_path("ui"))).unwrap();
    assert!(ui.contains("#0071d3") && ui.contains("#000741"), "{ui}");
}

#[test]
fn two_runs_write_the_same_bytes() {
    let first = files(&map()).unwrap();
    let second = files(&map()).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.len(), map().products.len() * (1 + SIZES.len()));
    assert!(first.iter().all(|(path, bytes)| path.starts_with("/favicons/") && !bytes.is_empty()));
    let mut paths: Vec<&str> = first.iter().map(|(p, _)| p.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths.len(), first.len(), "no path twice");
}

// ---- the links ------------------------------------------------------------------------------------

#[test]
fn the_links_of_a_product_name_its_three_files() {
    let links = links_for_product("ci");
    assert!(links.contains("<link rel=\"icon\" type=\"image/svg+xml\" sizes=\"any\" href=\"/favicons/ci.svg\">"), "{links}");
    assert!(links.contains("<link rel=\"icon\" type=\"image/png\" sizes=\"32x32\" href=\"/favicons/ci-32.png\">"), "{links}");
    assert!(links.contains("<link rel=\"apple-touch-icon\" sizes=\"180x180\" href=\"/favicons/ci-180.png\">"), "{links}");
    assert!(!links.contains("favicon.ico"), "no generic icon next to the one of the product");
}

#[test]
fn the_page_of_a_product_has_the_icon_of_that_product_and_two_products_differ() {
    let storage = {
        let content = crate::docgen::storage_pages::server::Content::parse(&crate::docgen::storage_pages::server::content_text()).unwrap();
        crate::docgen::storage_pages::server_page(SiteMap::embedded().product("storage").unwrap(), &content, "/storage/releases")
    };
    let mut seen: Vec<Vec<String>> = Vec::new();
    for (html, product) in [(page("ci"), "ci"), (page("pages"), "pages"), (storage, "storage")] {
        let hrefs = icon_hrefs(&html);
        assert_eq!(hrefs, [svg_path(product), png_path(product, 32), png_path(product, 180)], "{product}");
        assert!(!html.contains("favicon.ico"), "{product}");
        seen.push(hrefs);
    }
    assert_ne!(seen[0], seen[1]);
    assert_ne!(seen[1], seen[2]);
    assert_ne!(seen[0], seen[2]);
}

#[test]
fn the_pages_of_the_ui_the_apps_and_the_tools_have_their_products() {
    let m = map();
    for (page_id, product) in [
        ("overview", "ui"),
        ("guide", "ui"),
        ("api", "ui"),
        ("widgets", "ui"),
        ("donate", "ui"),
        ("workspace", "workspace"),
        ("workspace-apps", "workspace"),
        ("app-drive", "workspace"),
        ("storage-docs", "storage"),
        ("sdk-docs", "sdk"),
        ("ci", "ci"),
        ("pages", "pages"),
    ] {
        assert_eq!(product_of(&m, page_id).as_deref(), Some(product), "{page_id}");
    }
    let head = crate::docgen::get_docs_head_tags(false, None, "guide");
    assert_eq!(icon_hrefs(&head), [svg_path("ui"), png_path("ui", 32), png_path("ui", 180)]);
    assert!(!head.contains("favicon.ico"), "{head}");
    let landing = crate::docgen::get_landing_head_tags(false);
    assert_eq!(icon_hrefs(&landing), [svg_path("ui"), png_path("ui", 32), png_path("ui", 180)]);
    let tool = crate::docgen::tool_pages::pages(&m).unwrap();
    for (path, product) in [("ci/ctl", "ci"), ("pages/proxy", "pages"), ("storage/ctl", "storage"), ("apps/drive/server", "workspace")] {
        let html = &tool.iter().find(|(p, _)| p == path).unwrap().1;
        assert_eq!(icon_hrefs(html), [svg_path(product), png_path(product, 32), png_path(product, 180)], "{path}");
    }
    let list = apps::index_html(&m, &crate::dllgen::demo_apps::Manifest::embedded(), &Default::default());
    assert_eq!(icon_hrefs(&list)[0], svg_path("workspace"), "the list of the apps");
}

#[test]
fn a_page_of_no_product_keeps_the_one_icon_of_the_site() {
    assert_eq!(product_of(&map(), "no-such-page"), None);
    let shell = product_page::shell("T", "green", "no-such-page", "");
    assert!(shell.contains("href=\"/favicon.ico\""), "{shell}");
    assert_eq!(shell.matches("favicon.ico").count(), 2, "both lines of the default");
    assert!(!shell.contains("/favicons/"), "{shell}");
    let head = crate::docgen::get_docs_head_tags(false, None, "no-such-page");
    assert_eq!(head.matches("href='/ui/favicon.ico'").count(), 2, "{head}");
    assert!(!head.contains("/favicons/"), "{head}");
}

#[test]
fn no_template_keeps_the_old_generic_lines_or_a_marker() {
    for (name, text) in [
        ("product.template.html", include_str!("../../templates/product.template.html")),
        ("azlin-index.template.html", include_str!("../../templates/azlin-index.template.html")),
    ] {
        assert!(!text.contains("favicon.ico"), "{name} still names the one icon");
    }
    assert!(include_str!("../../templates/product.template.html").contains("@FAVICON@"));
    assert!(include_str!("../../templates/azlin-index.template.html").contains("<!-- FAVICON -->"));
    let reftest = include_str!("../reftest/report_template.html");
    assert!(reftest.contains("href=\"/favicons/ui.svg\"") && !reftest.contains("favicon.ico"));
}
