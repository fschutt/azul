use super::*;

#[test]
fn the_file_of_the_repo_parses_and_its_links_are_empty_until_the_owner_pastes_them() {
    let links = parse(CONTENT).unwrap();
    assert_eq!(links, Links::default(), "the links are pasted by the owner, from the Stripe Dashboard");
}

#[test]
fn a_link_is_a_stripe_payment_link_or_empty() {
    let ok = "[links]\nstorage = \"https://buy.stripe.com/test_abc123\"\nci_credits = \"\"\n";
    assert_eq!(parse(ok).unwrap().storage, "https://buy.stripe.com/test_abc123");
    for bad in [
        "https://example.com/pay",
        "http://buy.stripe.com/abc",
        "https://buy.stripe.com/",
        "https://buy.stripe.com/abc\" onclick=\"x",
    ] {
        let text = format!("[links]\nstorage = {bad:?}\n");
        assert!(parse(&text).is_err(), "{bad}");
    }
    assert!(parse("[links]\nshop = \"\"\n").is_err(), "an unknown name");
}

#[test]
fn an_empty_link_leads_to_the_page_that_says_how_to_pay_and_a_set_link_to_the_checkout() {
    let html = buy_html(&Links::default());
    assert!(html.contains(&format!("href=\"{STORAGE_PAY_HREF}\">Buy storage</a>")), "{html}");
    assert!(html.contains(&format!("href=\"{CI_PRICES_HREF}\">Buy CI credits</a>")), "{html}");
    assert!(!html.contains("aria-disabled") && !html.contains("coming soon"), "{html}");
    assert!(!html.contains("buy.stripe.com"), "{html}");

    let links = Links { storage: "https://buy.stripe.com/test_s".into(), ci_credits: "https://buy.stripe.com/test_c".into() };
    let html = buy_html(&links);
    assert!(!html.contains(STORAGE_PAY_HREF), "{html}");
    assert!(html.contains("href=\"https://buy.stripe.com/test_s\" rel=\"noopener\">Buy storage</a>"), "{html}");
    assert!(html.contains("href=\"https://buy.stripe.com/test_c\" rel=\"noopener\">Buy CI credits</a>"), "{html}");
}

#[test]
fn every_payment_method_is_shown_and_every_mark_file_is_in_the_repo() {
    let html = buy_html(&Links::default());
    for name in ["Visa", "Mastercard", "American Express", "PayPal", "Apple Pay", "Google Pay", "USDC", "SEPA"] {
        assert!(html.contains(name), "{name}: {html}");
    }
    assert!(html.contains("href=\"/ci#prices\""), "{html}");
    for (file, _) in FRAMED {
        assert!(MARKS.iter().any(|(f, _, _)| f == file), "{file} is a mark");
        assert!(html.contains(&format!("<li class=\"sdk-pay-framed\"><img src=\"/pay/{file}\"")), "{file}: {html}");
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("storage_pages").join(MARK_DIR);
    let logos = std::fs::read_to_string(dir.join("LOGOS.md")).unwrap();
    for &(file, _, _) in MARKS {
        let bytes = std::fs::read(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(bytes.len() < 20_000, "{file} is small: {} bytes", bytes.len());
        assert!(logos.contains(&format!("| {file} |")), "LOGOS.md names the source of {file}");
        if file.ends_with(".svg") {
            let text = String::from_utf8(bytes).unwrap().to_lowercase();
            assert!(!text.contains("<script") && !text.contains("onload"), "{file} holds no script");
        }
    }
}
