use super::*;

static HOST: &str = "blog.example";

#[test]
fn the_links_of_a_front_page_are_read_menu_first() {
    let html = r##"<!doctype html><html><head>
        <link rel='stylesheet' href='https://blog.example/wp-content/a.css?ver=6&#038;x=1'>
        <link rel="alternate" type="application/rss+xml" href="/feed/">
        <link rel="canonical" href="/other/">
        <script src=/wp-includes/b.js></script><script>if (a < b) { document.write("<a href='/from-a-script'>") }</script>
        <style>a::before { content: "<a href='/from-a-style'>" }</style>
        </head><body>
        <a href="/first-post/">x</a> <!-- <a href="/in-a-comment/"> -->
        <nav><ul><li><a class="x>y" HREF="https://blog.example/about/#team">About</a><li><a href='/shop?cat=2&amp;page=1'>Shop</a></ul></nav>
        <a href="https://other.example/">x</a><a href="//blog.example">x</a><a href="mailto:a@b.c">x</a><a href="javascript:void(0)">x</a>
        <a href="/first-post/">again</a><a href="/admin/">x</a><a href="/file.pdf">x</a><a href="second-post/">x</a><a rel="nofollow" href="/reply">x</a><a rel="external nofollow" href="/shop?wish=3">x</a><a rel="nofollow ugc" href="/shop?color=3">a comment</a><a href="/item/5/delete">x</a><a href="/like/17">x</a>
        <img src="/a.png" alt="<a href='/in-an-attribute'>"><img src="data:image/png;base64,xx"></body>"##;
    let found = links(HOST, "/", html);
    let pages: Vec<(&str, &str)> = found.pages.iter().map(|(by, address)| (by.word(), address.as_str())).collect();
    assert_eq!(pages, [("menu", "/about/"), ("menu", "/shop?cat=2&page=1"), ("feed", "/feed/"), ("link", "/first-post/"), ("link", "/"), ("link", "/second-post/")]);
    assert_eq!(found.left_alone, ["/shop?wish=3"]);
    assert_eq!(found.files, ["/wp-content/a.css?ver=6&x=1", "/wp-includes/b.js", "/a.png"]);
}

#[test]
fn a_link_says_only_what_it_adds_to_the_address_of_its_page() {
    let cases = [
        ("stand=fair&x=1", "/item?stand=fair", None),
        ("stand=fair&x=1", "/item?x=1&stand=fair&buy=7", Some("/item?buy=7")),
        ("stand=fair", "/item?stand=other", Some("/item?stand=other")),
        ("stand=old+fair", "/item?st%61nd=old%20fair&page=2", Some("/item?page=2")),
        ("", "/item?stand=fair", Some("/item?stand=fair")),
        ("a=%ff", "/item?a=%fe", Some("/item?a=%fe")),
        ("", "/item?", None),
        ("a=1", "/item", None),
    ];
    for (own, link, wanted) in cases {
        assert_eq!(adds(own, link).as_deref(), wanted, "{link} on ?{own}");
    }
}

#[test]
fn an_address_is_read_as_a_browser_reads_it() {
    let cases = [
        ("/a/b?x=1", "c", Some("/a/c")),
        ("/a/b", "../c/./d", Some("/c/d")),
        ("/a/", "../../..", Some("/")),
        ("/a/", ".", Some("/a/")),
        ("/a/b?x=1", "?y=2", Some("/a/b?y=2")),
        ("/", "HTTPS://BLOG.example:443/x", Some("/x")),
        ("/", "https://blog.example?a=1", Some("/?a=1")),
        ("/", "//blog.example.evil/x", None),
        ("/", "https:page", None),
        ("/", "tel:123", None),
        ("/", "#top", None),
        ("/", "", None),
        ("/", "/caf\u{e9} x", Some("/caf%C3%A9%20x")),
        ("/", "/a//b/", Some("/a/b/")),
        ("/", "/a:b/c", Some("/a:b/c")),
    ];
    for (on, link, wanted) in cases {
        assert_eq!(resolve(HOST, on, link).as_deref(), wanted, "{link} on {on}");
    }
    assert_eq!(resolve(HOST, "/", &"a".repeat(MOST_ADDRESS + 1)), None);
}

#[test]
fn a_page_that_is_cut_or_nonsense_ends_the_reading() {
    for html in ["<a href=", "<a href='/x", "<", "<a", "<!-- ", "<script>", "<a href>", "<a =x>", "\u{e9}<\u{e9}>", "<a href=\"\u{20ac}\">"] {
        let _ = links(HOST, "/", html);
    }
    let many: String = (0..5000).map(|n| format!("<a href=/p{n}>")).collect();
    assert_eq!(links(HOST, "/", &many).pages.len(), MOST_LINKS);
}

#[test]
fn a_sitemap_gives_its_newest_pages_first_and_its_further_lists() {
    let xml = "<?xml version='1.0'?><urlset><url><loc>https://blog.example/old/</loc><lastmod>2020-01-01</lastmod></url><url><loc>https://blog.example/new/?a=1&amp;b=2</loc><lastmod>2026-12-01T10:00:00+00:00</lastmod></url><url><loc>https://other.example/x</loc></url><url><loc>https://blog.example/undated/</loc></url><url><loc>https://blog.example/a.pdf</loc></url></urlset>";
    assert_eq!(sitemap(HOST, xml).0, ["/new/?a=1&b=2", "/old/", "/undated/"]);
    let index = "<sitemapindex><sitemap><loc>https://blog.example/wp-sitemap-posts-post-1.xml</loc></sitemap></sitemapindex>";
    assert_eq!(sitemap(HOST, index), (Vec::new(), vec!["/wp-sitemap-posts-post-1.xml".to_string()]));
    assert_eq!(sitemap(HOST, "<url><loc>x"), (Vec::new(), Vec::new()));
}

#[test]
fn what_does_something_or_needs_a_login_is_no_page() {
    for address in ["/wp-admin/edit.php", "/wp-login.php?x=1", "/account/logout", "/a.JPG", "/cart/", "/wp-json/wp/v2"] {
        assert!(!is_a_page(address), "{address}");
    }
    assert!(is_a_page("/2026/12/hello-world/") && is_a_page("/product.php?id=5") && is_a_page("/"));
}
