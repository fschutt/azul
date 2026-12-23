use super::*;

/// What the makers write, one name of each form.
#[test]
fn the_names_that_build_tools_make_are_hashed() {
    let long = "6b1d4c8f0a2e9735".repeat(4);
    for (maker, path, look) in [
        ("webpack", "/static/js/main.3f9c1e2a.chunk.js".to_string(), Look::Hex),
        ("webpack, a map", "/app.3f9c1e2a.js.map".to_string(), Look::Hex),
        ("webpack, a picture", "/static/media/logo.6ce24c58023cc2f8fd88fe9d219db6c6.svg".to_string(), Look::Hex),
        ("Next", "/_next/static/chunks/webpack-8fa1640cc84ba8fe.js".to_string(), Look::Hex),
        ("Gatsby", "/webpack-runtime-5cad5a9ab8d8d43b8f9b.js".to_string(), Look::Hex),
        ("Docusaurus", "/assets/js/runtime~main.7cd42ab2.js".to_string(), Look::Hex),
        ("Parcel", "/index.4a1d6a13.css".to_string(), Look::Hex),
        ("Hugo, SHA-256", format!("/css/main.{long}.css"), Look::Hex),
        ("Hugo, SHA-512", format!("/css/main.{long}{long}.css"), Look::Hex),
        ("Azul", "/az/layout/home.3f9c1e2a7b4d6e80.wasm".to_string(), Look::Hex),
        ("Vite and Rollup", "/assets/index-B3xK9aZq.js".to_string(), Look::Mixed),
        ("Vite, a font", "/assets/inter-latin-B3xK9aZq.woff2".to_string(), Look::Mixed),
        ("SvelteKit", "/_app/immutable/entry/start.Dg3Wj6e9.js".to_string(), Look::Mixed),
        ("Astro", "/_astro/hoisted.C7uR2pXe.css".to_string(), Look::Mixed),
        ("esbuild and Angular", "/chunk-S4K7QX2D.js".to_string(), Look::Capitals),
    ] {
        assert_eq!(by_name(&path), Keep::Hash(look), "{maker}: {path}");
        assert!(by_name(&path).for_a_year());
    }
}

/// What people call their files, and what cameras, phones and shops do.
#[test]
fn ordinary_names_are_not_hashed() {
    for path in [
        "/galaxy-s24ultra5g.jpg",
        "/test-iphone14pro.webp",
        "/test-iPhone14.jpg",
        "/test-iPhone14Pro.jpg",
        "/bag-iPadPro11M4.png",
        "/setup-windows11.exe",
        "/covid19test-covid19test.png",
        "/logo-version2final.svg",
        "/logo-Version2.svg",
        "/party-decade2020.jpg",
        "/menu-cafe2024.jpg",
        "/front-facade2024.webp",
        "/photo-20241217a.jpg",
        "/photo-20241217.jpg",
        "/2024-12-17-20241217T103000.png",
        "/holiday_DSCN2345.jpg",
        "/holiday_IMG20241217.jpg",
        "/plan-Kw12Di14.png",
        "/plan-KW12DI14.png",
        "/list-Top5List.js",
        "/theme-iPhone14.css",
        "/flyer-SOMMER25.jpg",
        "/cover-dQw4w9WgXcQ.jpg",
        "/avatar-550e8400-e29b-41d4-a716-4466554a4b0c.png",
        "/shirt_550e8400-e29b-41d4-a716-4466554a4b0c_1024x1024.jpg",
        "/photo_65a1b2c3d4e5f6a7b8c9d0e1.jpg",
        "/flyer-14feb2025.jpg",
        "/party-2024dec31.jpg",
        "/bmw-e46e90e92.jpg",
        "/jet-a320b737.jpg",
        "/swatch-00ff7f80.png",
        "/logo.5d5d9eef.svg",
        "/550e8400-e29b-41d4-a716-4466554a4b0c.png",
        "/jquery-3.7.1.min.js",
        "/some-javascript-library.js",
        "/app.js",
        "/app.abcdefgh.js",
        "/app.12345678.js",
        "/3f9c1e2a.js",
        "/a.b/3f9c1e2a",
        "/a1b2c3d4e5.",
        "/README",
        "/",
        "",
    ] {
        assert_eq!(by_name(path), Keep::Ask(Why::NoHash), "{path}");
    }
}

#[test]
fn what_is_read_under_a_fixed_name_does_not_count_whatever_the_name_holds() {
    for page in ["/review-iphone14pro.html", "/a.3f9c1e2a.html", "/a.3f9c1e2a.HTM", "/a-B3xK9aZq.xhtml"] {
        assert_eq!(by_name(page), Keep::Ask(Why::Page), "{page}");
    }
    for kind in ["xml", "txt", "json", "webmanifest", "md", "pdf", "ics", "rss", "atom", "csv", "PDF"] {
        assert_eq!(by_name(&format!("/a.3f9c1e2a.{kind}")), Keep::Ask(Why::ReadByName), "{kind}");
    }
    for worker in ["/sw.js", "/sw.3f9c1e2a.js", "/service-worker.3f9c1e2a.js", "/firebase-messaging-sw.js", "/ngsw-worker.js", "/serviceWorker-3f9c1e2a.js"] {
        assert_eq!(by_name(worker), Keep::Ask(Why::Worker), "{worker}");
    }
}

/// A page that is still open asks for the files of its own version: there a miss is what does harm.
#[test]
fn an_older_version_is_asked_for_every_script_that_may_have_a_hash_and_for_what_the_site_lists() {
    let list = Hashed::Patterns(vec!["/assets/*".to_string()]);
    for path in ["/app.3f9c1e2a.js", "/app-BRBmoGS9.js", "/chunk-S4K7QX2D.js", "/chunk-a1b2c3z4.css", "/logo.6ce24c58023cc2f8fd88fe9d219db6c6.svg"] {
        for rule in [&Hashed::Detect, &Hashed::Off, &list] {
            assert!(may_hold_hash(path, rule), "{path} {rule:?}");
        }
    }
    assert!(may_hold_hash("/assets/index-DiwrgTda.js", &list) && may_hold_hash("/assets/de-3f9c1e2a.json", &list));
    let all = Hashed::Patterns(vec!["/*".to_string()]);
    for path in ["/", "/docs/", "/docs", "/assets/price-list.pdf", "/assets/photo.jpg", "/sw.js", "/sw.3f9c1e2a.js", "/docs/a.3f9c1e2a.html"] {
        assert!(!may_hold_hash(path, &all), "{path} is what the live version says, also when it says nothing");
    }
    for path in ["/photo-iphone14pro.jpg", "/review-iphone14pro.html", "/report-3f9c1e2a.pdf", "/app.js", "/app.abcdefgh.js", "/app.12345678.js"] {
        assert!(!may_hold_hash(path, &Hashed::Detect), "{path}");
    }
}

#[test]
fn a_hash_has_8_to_128_hexadecimal_digits_or_8_other_signs() {
    let hex = |len: usize| "a1".repeat(len)[..len].to_string();
    for (len, found) in [(7, Keep::Ask(Why::NoHash)), (8, Keep::Hash(Look::Hex)), (128, Keep::Hash(Look::Hex)), (129, Keep::Ask(Why::NoHash))] {
        assert_eq!(by_name(&format!("/app.{}.js", hex(len))), found, "{len}");
    }
    assert_eq!(by_name("/app.B3xK9aZ.js"), Keep::Ask(Why::NoHash));
    assert_eq!(by_name("/app.B3xK9aZqT.js"), Keep::Ask(Why::NoHash));
}

#[test]
fn the_site_says_detect_off_or_a_list() {
    assert_eq!(keep("/app.3f9c1e2a.js", &Hashed::Detect), Keep::Hash(Look::Hex));
    assert_eq!(keep("/app.3f9c1e2a.js", &Hashed::Off), Keep::Ask(Why::Off));
    let list = Hashed::Patterns(vec!["/assets/*".to_string(), "/v1.css".to_string()]);
    for path in ["/assets/a.js", "/assets/data.json", "/v1.css"] {
        assert_eq!(keep(path, &list), Keep::Listed, "{path}");
    }
    for path in ["/app.3f9c1e2a.js", "/other/a.js"] {
        assert_eq!(keep(path, &list), Keep::Ask(Why::NotListed), "{path}");
    }
    assert_eq!(keep("/assets/demo.html", &list), Keep::Ask(Why::Page), "a page is on no list");
    let files = ["/assets/a.js", "/assets/demo.html", "/v1.css", "/app.3f9c1e2a.js"];
    assert_eq!(years(files.into_iter(), &list), Years { by_name: 0, listed: 2 });
    assert_eq!(years(files.into_iter(), &Hashed::Detect), Years { by_name: 1, listed: 0 });
    assert_eq!(years(files.into_iter(), &Hashed::Off), Years::default());
}
