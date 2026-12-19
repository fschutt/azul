// Tests of notify.rs. This file is the body of the module `notify_test`.

use super::*;

const SET: &str = "worker_url = \"https://azul-notify.example.workers.dev\"\nconsent_version = \"1\"\nprivacy_href = \"\"\n";

fn config(worker: &str, privacy: &str) -> Config {
    Config::parse(&format!("worker_url = \"{worker}\"\nconsent_version = \"1\"\nprivacy_href = \"{privacy}\"\n"))
        .expect("valid settings")
}

fn map() -> SiteMap {
    SiteMap::embedded()
}

// ---- the settings --------------------------------------------------------------------------

#[test]
fn the_settings_of_the_site_are_valid() {
    let c = Config::embedded();
    assert!(c.worker_url.is_empty() || c.worker_url.starts_with("https://"));
}

#[test]
fn the_endpoint_is_the_worker_and_subscribe() {
    assert_eq!(config("https://azul-notify.example.workers.dev", "").endpoint(), "https://azul-notify.example.workers.dev/subscribe");
    assert_eq!(config("", "").endpoint(), "");
}

#[test]
fn bad_settings_are_refused() {
    let bad = [
        ("worker_url = \"http://example.com\"", "https"),
        ("worker_url = \"https://example.com/\"", "origin"),
        ("worker_url = \"https://example.com/path\"", "origin"),
        ("worker_url = \"https://exa mple.com\"", "origin"),
        ("worker_url = \"https://\"", "origin"),
        ("worker_url = \"http://127.0.0.1.evil.example\"", "https"),
        ("worker_url = \"http://localhost.evil.example\"", "https"),
        ("worker_url = \"http://127.0.0.1:80/x\"", "origin"),
        ("worker_url = \"https://example.com?x=1\"", "origin"),
        ("consent_version = \"\"", "version"),
        ("consent_version = \"a b\"", "version"),
        ("consent_version = \"x\"\nextra = 1", "unknown field"),
        ("privacy_href = \"https://example.com/privacy\"", "site path"),
        ("privacy_href = \"//example.com/privacy\"", "site path"),
    ];
    for (line, expected) in bad {
        // the last assignment of a key wins in TOML, so a line is appended to a valid file
        let key = line.split(' ').next().unwrap();
        let mut text: String = SET.lines().filter(|l| !l.starts_with(key)).map(|l| format!("{l}\n")).collect();
        text.push_str(line);
        text.push('\n');
        let error = Config::parse(&text).unwrap_err();
        assert!(error.contains(expected), "{line:?} gave {error:?}");
    }
    assert!(Config::parse("worker_url = \"http://127.0.0.1:8787\"\nconsent_version = \"1\"\nprivacy_href = \"\"").is_ok());
}

// ---- the texts -------------------------------------------------------------------------------

#[test]
fn the_texts_are_short_plain_sentences() {
    for text in [BUTTON, PAGE_TITLE, PAGE_LINE, NEWS_ABOUT, EMAIL_LABEL, SUBMIT, PRODUCT_LABEL, SENT, INVALID, FAILED, PRIVACY_PRODUCT, PRIVACY_BLOG, PRIVACY_LINK] {
        let words = text.split_whitespace().count();
        assert!(words <= 14, "{text:?} has {words} words");
        assert!(text.matches(['.', '?', '!']).count() <= 2, "{text:?}");
        assert!(!text.contains(['(', ')', ';', ':', '"', '\'', '&', '<']), "{text:?}");
    }
}

#[test]
fn the_consent_version_matches_the_lines_the_form_shows() {
    let (version, product, blog) = *CONSENT_HISTORY.last().expect("a history");
    assert_eq!(Config::embedded().consent_version, version, "raise consent_version in doc/notify.toml");
    assert_eq!(PRIVACY_PRODUCT, product, "the line changed: add a row to CONSENT_HISTORY and raise consent_version");
    assert_eq!(PRIVACY_BLOG, blog, "the line changed: add a row to CONSENT_HISTORY and raise consent_version");
    let versions: Vec<&str> = CONSENT_HISTORY.iter().map(|r| r.0).collect();
    let mut unique = versions.clone();
    unique.dedup();
    assert_eq!(versions, unique, "a version appears twice");
}

#[test]
fn the_script_holds_no_text() {
    let js = include_str!("../../templates/notify.js");
    for text in [BUTTON, EMAIL_LABEL, SUBMIT, SENT, INVALID, FAILED, PRIVACY_PRODUCT, PRIVACY_BLOG] {
        assert!(!js.contains(text), "notify.js has the text {text:?}");
    }
}

// ---- the markup -------------------------------------------------------------------------------

#[test]
fn the_script_finds_what_it_reads() {
    let js = include_str!("../../templates/notify.js");
    let form = form_html(Placement::Popover, &config("https://x.example.workers.dev", ""), &map());
    for attribute in ["data-endpoint", "data-msg-sent", "data-msg-invalid", "data-msg-failed"] {
        assert!(js.contains(attribute) && form.contains(attribute), "{attribute}");
    }
    for field in ["email", "product", "consent", "website"] {
        assert!(js.contains(&format!("elements.{field}")), "the script does not read {field}");
        assert!(form.contains(&format!("name=\"{field}\"")), "the form has no {field}");
    }
    assert!(js.contains("form.fl-notify-form") && js.contains("notify-pop"));
}

#[test]
fn the_form_is_labelled_and_announces_its_messages() {
    let html = form_html(Placement::Popover, &config("https://x.example.workers.dev", ""), &map());
    assert!(html.contains(&format!("<label for=\"notify-pop-form-email\">{EMAIL_LABEL}</label>")));
    assert!(html.contains("id=\"notify-pop-form-email\" type=\"email\""));
    assert!(html.contains("autocomplete=\"email\"") && html.contains("required") && html.contains("maxlength=\"254\""));
    assert!(html.contains("aria-describedby=\"notify-pop-form-status\""));
    assert!(html.contains("id=\"notify-pop-form-status\" role=\"status\" aria-live=\"polite\""));
    assert!(html.contains(&format!(">{SUBMIT}</button>")));
}

#[test]
fn the_longest_address_is_the_same_in_the_form_the_script_of_the_page_and_the_worker() {
    let number_after = |text: &str, before: &str| -> usize {
        let at = text.find(before).unwrap_or_else(|| panic!("`{before}` is not there")) + before.len();
        let digits: String = text[at..].chars().take_while(char::is_ascii_digit).collect();
        digits.parse().unwrap_or_else(|_| panic!("no number after `{before}`"))
    };
    let form = form_html(Placement::Page, &config("https://x.example.workers.dev", ""), &map());
    let script = include_str!("../../templates/notify.js");
    let worker = include_str!("../../workers/notify/validate.js");
    assert_eq!(EMAIL_MAX, 254);
    assert_eq!(number_after(&form, "maxlength=\""), EMAIL_MAX, "the field of the form");
    assert_eq!(number_after(script, "address.length > "), EMAIL_MAX, "the check of the script of the page");
    assert_eq!(number_after(worker, "MAX_EMAIL_LENGTH = "), EMAIL_MAX, "the check of the worker");
}

#[test]
fn the_honeypot_is_hidden_from_everyone_but_robots() {
    let html = form_html(Placement::Popover, &config("", ""), &map());
    assert!(html.contains("class=\"fl-notify-hp\" aria-hidden=\"true\""));
    assert!(html.contains("name=\"website\" tabindex=\"-1\" autocomplete=\"off\""));
}

#[test]
fn the_form_posts_to_the_worker_and_carries_the_consent_version() {
    let html = form_html(Placement::Popover, &config("https://azul-notify.example.workers.dev", ""), &map());
    assert!(html.contains(" action=\"https://azul-notify.example.workers.dev/subscribe\""));
    assert!(html.contains("data-endpoint=\"https://azul-notify.example.workers.dev/subscribe\""));
    assert!(html.contains("method=\"post\""));
    assert!(html.contains("name=\"consent\" value=\"1\""));
}

#[test]
fn without_a_worker_the_form_has_no_action() {
    let html = form_html(Placement::Popover, &config("", ""), &map());
    assert!(!html.contains(" action="));
    assert!(html.contains("data-endpoint=\"\""));
}

#[test]
fn the_popover_is_hidden_until_the_script_opens_it() {
    let html = popover_html(&config("https://x.example.workers.dev", ""), &map());
    assert!(html.contains("id=\"notify-pop\" popover=\"manual\" role=\"dialog\""));
    assert!(html.contains(&format!("aria-label=\"{BUTTON}\"")) && html.contains(" hidden>"));
    assert_eq!(html.matches("<form").count(), 1);
}

#[test]
fn only_a_page_with_a_banner_gets_the_popover() {
    assert_eq!(banner_popover(""), "");
    assert_eq!(banner_popover("  \n"), "");
    assert!(banner_popover("<div class=\"fl-beta\"></div>").contains("id=\"notify-pop\""));
}

#[test]
fn no_product_is_in_beta_so_no_navigation_carries_the_popover() {
    // The banner and its popover are for a product with `beta = true` (site_nav_test.rs holds them with a map of its own).
    // The site presents every product as available, so no page of it has the banner or the form.
    let map = super::super::apps::site_map();
    for product in &map.products {
        assert!(!product.beta, "{} is in beta", product.id);
        let page = product.pages().next().expect("a page").id.clone();
        let html = crate::docgen::azlin_nav(&page);
        assert!(!html.contains("notify"), "{}: a page without a banner carries no form", product.id);
    }
}

#[test]
fn the_label_of_the_banner_button_is_the_name_of_the_dialog() {
    assert_eq!(super::super::site_nav::NOTIFY_LABEL, BUTTON);
}

#[test]
fn the_privacy_line_names_the_use_and_links_only_when_the_page_exists() {
    let plain = form_html(Placement::Popover, &config("", ""), &map());
    assert!(plain.contains(PRIVACY_PRODUCT) && !plain.contains(PRIVACY_LINK));
    let linked = form_html(Placement::Popover, &config("", "/privacy"), &map());
    assert!(linked.contains(&format!("{PRIVACY_PRODUCT} <a href=\"/privacy\">{PRIVACY_LINK}</a>")));
    let blog = form_html(Placement::Inline("blog"), &config("", ""), &map());
    assert!(blog.contains(PRIVACY_BLOG) && !blog.contains(PRIVACY_PRODUCT));
    let product = form_html(Placement::Inline("workspace"), &config("", ""), &map());
    assert!(product.contains(PRIVACY_PRODUCT));
}

#[test]
fn the_inline_form_fixes_its_product_and_cannot_be_broken_out_of() {
    let html = form_html(Placement::Inline("blog"), &config("", ""), &map());
    assert!(html.contains("<input type=\"hidden\" name=\"product\" value=\"blog\">"));
    let hostile = form_html(Placement::Inline("\"><script>alert(1)</script>"), &config("", ""), &map());
    assert!(!hostile.contains("<script"));
}

#[test]
fn the_form_page_lists_the_products_that_are_not_hidden() {
    let site = map();
    let html = form_html(Placement::Page, &config("", ""), &site);
    assert!(html.contains("<select id=\"notify-page-form-product\" name=\"product\" required>"));
    for product in &site.products {
        let option = format!("<option value=\"{}\">", product.id);
        assert_eq!(
            html.contains(&option),
            product.is_public(),
            "{}",
            product.id
        );
    }
    assert!(html.contains(&format!("<label for=\"notify-page-form-product\">{PRODUCT_LABEL}</label>")));
}

#[test]
fn the_form_page_shows_a_message_for_each_answer_of_the_worker() {
    let html = page_html(&config("https://x.example.workers.dev", ""), &map());
    assert!(html.contains(&format!("id=\"sent\" role=\"status\">{SENT}</div>")));
    assert!(html.contains(&format!("id=\"failed\" role=\"status\">{FAILED}</div>")));
    assert!(html.contains("<meta name=\"robots\" content=\"noindex\">"));
    assert!(html.contains("<h1>Get product news</h1>"));
    assert!(html.contains("<title>Get product news - Azlin</title>"));
    assert!(html.contains(&format!("<div class=\"fl-notify-lead\">{PAGE_LINE}</div>")));
    assert!(!html.contains("when this product ships"), "the page offers news of a product that is there");
    assert!(!html.contains("aria-hidden=\"false\""));
}

// ---- the Worker and the site agree ----------------------------------------------------------------

#[test]
fn every_product_of_the_site_map_is_a_slug_the_worker_accepts() {
    // the pattern of SLUG in doc/workers/notify/validate.js
    for product in &map().products {
        let id = &product.id;
        let ok = (1..=40).contains(&id.len())
            && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        assert!(ok, "the Worker refuses the product id {id:?}");
    }
    let validate = include_str!("../../workers/notify/validate.js");
    assert!(validate.contains("/^[a-z0-9][a-z0-9-]{0,39}$/"), "the slug pattern of the Worker changed: update this test");
}

#[test]
fn the_worker_accepts_the_consent_versions_and_the_fields_of_the_form() {
    let validate = include_str!("../../workers/notify/validate.js");
    assert!(validate.contains("/^[A-Za-z0-9._-]{1,32}$/"), "the pattern of the consent version changed");
    for (version, _, _) in CONSENT_HISTORY {
        assert!(version.len() <= 32 && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')));
    }
}

#[test]
fn the_page_the_worker_redirects_to_is_the_form_page() {
    let worker = include_str!("../../workers/notify/worker.js");
    assert!(worker.contains("/notify.html#${fragment}"));
    assert!(worker.contains("\"sent\"") && worker.contains("\"failed\""));
}

#[test]
fn the_product_list_in_the_worker_config_is_the_site_map() {
    let config = include_str!("../../workers/notify/wrangler.toml");
    let line = config.lines().find(|l| l.starts_with("PRODUCTS")).expect("PRODUCTS in wrangler.toml");
    let listed: std::collections::BTreeSet<&str> = line.split('"').nth(1).expect("a quoted list").split(',').collect();
    let site = map();
    let expected: std::collections::BTreeSet<&str> = site.products.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(listed, expected, "update PRODUCTS in doc/workers/notify/wrangler.toml to the product ids of doc/site_map.toml");
}

// ---- the popover is compact ----------------------------------------------------------------------

/// The pixel value of `property` in a rule.
fn px(rule: &str, property: &str) -> f64 {
    let at = rule
        .find(&format!("{property}: "))
        .unwrap_or_else(|| panic!("no `{property}` in {rule}"))
        + property.len()
        + 2;
    rule[at..].split("px").next().unwrap().trim().parse().unwrap_or_else(|_| panic!("`{property}` is no pixel value in {rule}"))
}


#[test]
fn the_form_of_a_product_is_named_after_the_product_and_the_form_of_the_blog_keeps_the_button() {
    let site = map();
    let product = site.products.first().expect("a product");
    let html = inline_section(&product.id, &config("", ""), &site);
    assert!(html.contains(&format!("<h2 id=\"notify-inline-title\">{NEWS_ABOUT} {}</h2>", product.name)), "{html}");
    let blog = inline_section("blog", &config("", ""), &site);
    assert!(blog.contains(&format!("<h2 id=\"notify-inline-title\">{BUTTON}</h2>")), "{blog}");
}
