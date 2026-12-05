use super::*;

fn map() -> SiteMap {
    SiteMap::embedded()
}

fn page_of(id: &str) -> String {
    let m = map();
    product_page(&m, m.product(id).unwrap()).unwrap_or_else(|| panic!("{id} has no generated page"))
}

#[test]
fn the_products_with_text_get_a_page_and_the_others_do_not() {
    let m = map();
    for id in ["storage-server", "storage-sdk", "wasm-ci"] {
        assert!(product_page(&m, m.product(id).unwrap()).is_some(), "{id}");
    }
    for id in ["workspace", "ui"] {
        assert!(
            product_page(&m, m.product(id).unwrap()).is_none(),
            "{id} has a page of its own"
        );
    }
}

#[test]
fn the_pages_are_written_to_the_paths_of_the_map() {
    let paths: Vec<String> = pages(&map()).into_iter().map(|(path, _)| path).collect();
    assert_eq!(
        paths,
        ["storage-server", "storage-sdk", "wasm-ci", "roadmap"]
    );
}

#[test]
fn a_generated_page_is_where_its_overview_entry_points() {
    let m = map();
    for product in m.products.iter().filter(|p| p.page.is_some()) {
        let home = product.pages().next().unwrap();
        assert_eq!(
            home.id, product.id,
            "the page id of {} is the product id",
            product.id
        );
        assert_eq!(home.href, format!("/{}", product.id));
    }
}

#[test]
fn a_product_page_says_what_it_is_who_it_is_for_and_where_it_stands() {
    let m = map();
    for id in ["storage-server", "storage-sdk", "wasm-ci"] {
        let product = m.product(id).unwrap();
        let text = product.page.as_ref().unwrap();
        let html = page_of(id);
        assert!(
            html.contains(&format!("<h1 id=\"hero-heading\">{}</h1>", product.name)),
            "{id}"
        );
        assert!(
            html.contains(&format!(
                "<p class=\"hero-subtitle\">{}</p>",
                esc(&text.lede)
            )),
            "{id}"
        );
        for what in &text.what {
            assert!(
                html.contains(&format!("<p>{}</p>", esc(what))),
                "{id}: {what}"
            );
        }
        for who in &text.who {
            assert!(
                html.contains(&format!("<li>{}</li>", esc(who))),
                "{id}: {who}"
            );
        }
        assert!(html.contains(&esc(&text.status)), "{id}");
        assert!(html.contains(&esc(&m.roadmap.news)), "{id}");
        for heading in ["What it is", "Who it is for", "Where it stands"] {
            assert!(
                html.contains(&format!(">{heading}</h2>")),
                "{id}: {heading}"
            );
        }
    }
}

#[test]
fn a_product_page_wears_the_colour_of_its_product() {
    let m = map();
    for id in ["storage-server", "storage-sdk", "wasm-ci"] {
        let accent = &m.product(id).unwrap().accent;
        assert!(
            page_of(id).starts_with(&format!(
                "<!DOCTYPE html>\n<html lang=\"en\" data-accent=\"{accent}\">"
            )),
            "{id}"
        );
    }
}

#[test]
fn a_product_page_carries_the_nav_with_its_tab_lit_and_the_beta_banner() {
    for id in ["storage-server", "storage-sdk", "wasm-ci"] {
        let html = page_of(id);
        assert!(html.contains("btn-primary fl-tab"), "{id}: no lit tab");
        assert!(
            html.contains(&format!("href=\"/{id}\" aria-current=\"page\"")),
            "{id}: the tab is not the page"
        );
        assert!(
            html.contains("<p>This feature is still in beta</p>"),
            "{id}: no banner"
        );
        assert!(
            html.contains("<footer role=\"contentinfo\""),
            "{id}: no footer"
        );
    }
}

#[test]
fn a_page_has_one_main_and_one_h1() {
    for html in [page_of("storage-sdk"), overview_page(&map())] {
        assert_eq!(html.matches("<main ").count(), 1);
        assert_eq!(html.matches("<h1 ").count(), 1);
    }
}

#[test]
fn the_title_and_the_description_come_from_the_map() {
    let m = map();
    let html = page_of("wasm-ci");
    assert!(html.contains("<title>WASM CI - Azlin</title>"), "{html}");
    let product = m.product("wasm-ci").unwrap();
    assert!(html.contains(&format!(
        "content=\"{} {}\"",
        product.tagline, product.summary
    )));
}

#[test]
fn the_overview_lists_the_five_steps_in_order_with_their_status() {
    let html = overview_page(&map());
    let order = [
        ("1", "UI Framework", "Available"),
        ("2", "Workspace", "In beta"),
        ("3", "Storage Server", "Planned"),
        ("4", "Storage SDK", "Planned"),
        ("5", "WASM CI", "Planned"),
    ];
    let mut from = 0;
    for (n, name, status) in order {
        let at = html[from..]
            .find(&format!(
                "<span class=\"rm-n\" aria-hidden=\"true\">{n}</span>"
            ))
            .unwrap_or_else(|| panic!("step {n} is missing or out of order"));
        from += at;
        let step = &html[from..];
        let end = step.find("</li>").unwrap();
        let step = &step[..end];
        assert!(step.contains(name), "step {n} is not {name}: {step}");
        assert!(
            step.contains(&format!("<span class=\"rm-status\">{status}</span>")),
            "step {n}: {step}"
        );
        from += 1;
    }
    assert!(html.contains("<ol class=\"rm-steps\">"));
}

#[test]
fn each_step_links_to_the_page_of_its_product_and_wears_its_colour() {
    let html = overview_page(&map());
    for (accent, href) in [
        ("blue", "/ui/"),
        ("green", "/"),
        ("pink", "/storage-server"),
        ("red", "/storage-sdk"),
        ("violet", "/wasm-ci"),
    ] {
        assert!(
            html.contains(&format!("<li class=\"rm-step\" data-accent=\"{accent}\">")),
            "{accent}"
        );
        assert!(html.contains(&format!("<h3><a href=\"{href}\">")), "{href}");
    }
}

#[test]
fn the_overview_says_how_to_follow_the_news_without_a_date() {
    let html = overview_page(&map());
    assert!(html.contains("We announce a product when it ships."));
    assert!(html.contains("<a href=\"/ui/blog\">Read the blog</a>"));
    assert!(html.contains("<a href=\"/ui/releases\">release notes</a>"));
}

#[test]
fn the_overview_has_no_banner_and_marks_the_roadmap_page() {
    let html = overview_page(&map());
    assert!(!html.contains("fl-beta"));
    assert!(html.contains("<a class=\"fl-fly-foot\" href=\"/roadmap\" aria-current=\"page\">"));
}

#[test]
fn text_from_the_map_is_escaped() {
    assert_eq!(esc("a < b & \"c\""), "a &lt; b &amp; &quot;c&quot;");
}
