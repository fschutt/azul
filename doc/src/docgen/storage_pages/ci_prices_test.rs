use super::*;

#[test]
fn the_price_is_the_server_cost_at_the_stated_use_rounded_up() {
    let exact = SERVER_EUR_MONTH / (f64::from(SERVER_VCPUS) * f64::from(MONTH_MINUTES) * f64::from(UTILISATION_PERCENT) / 100.0);
    assert!(EUR_PER_VCPU_MINUTE >= exact, "{EUR_PER_VCPU_MINUTE} covers {exact}");
    assert!(EUR_PER_VCPU_MINUTE - exact < 0.000_005, "{EUR_PER_VCPU_MINUTE} is {exact} rounded to the shown digits");
    assert!((51.32_f64 / 1.19 - SERVER_EUR_MONTH).abs() < 0.005, "43.13 is 51.32 without 19 % VAT");
    assert_eq!(
        formula(),
        "<span data-num=\"43.13\" data-d=\"2\" data-kind=\"eur\">€ 43.13</span> ÷ (8 vCPU × \
         <span data-num=\"43200\" data-d=\"0\">43,200</span> min × 50 %) = \
         <span data-num=\"0.00025\" data-d=\"5\" data-kind=\"eur\">€ 0.00025</span>"
    );
    let basis = WORDS.iter().find(|(k, _)| *k == "price-basis").unwrap().1;
    assert!(basis.contains(&format!("{UTILISATION_PERCENT}%")), "the sentence names the use the formula takes: {basis}");
}

#[test]
fn the_speed_up_is_the_measured_range() {
    assert!((918.0 / 583.0 - SPEEDUP_LOW).abs() < 0.01);
    assert!((55.2 / 18.4 - SPEEDUP_HIGH).abs() < 0.01);
}

#[test]
fn the_forges_are_priced_per_vcpu_minute_and_dearer_than_ours() {
    let names: Vec<&str> = FORGES.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["GitHub Actions", "GitLab SaaS", "Bitbucket Pipelines", "CircleCI", "Buildkite"]);
    for (name, usd) in FORGES {
        assert!(*usd >= 0.002 && *usd <= 0.01, "{name}: {usd} USD per vCPU-minute");
        assert!(usd / USD_PER_EUR > EUR_PER_VCPU_MINUTE, "{name}");
    }
}

#[test]
fn the_drive_plans_are_the_prices_of_sdk_without_vat() {
    let plans = plans_net();
    assert_eq!(plans.len(), SDK_PLANS.len());
    assert_eq!(plans[0], (100.0, 1.25));
    assert_eq!(plans[3], (1000.0, 5.03));
    assert!(plans.windows(2).all(|w| w[0].0 < w[1].0), "smallest first");
}

#[test]
fn the_section_goes_under_the_top_band_and_links_the_sheet() {
    let page = "<html><head><title>x</title></head><body><section class=\"hero\" aria-labelledby=\"hero-heading\">\n\
                <h1>CI</h1></section>\n<section class=\"pf-section\">next</section>\n</body></html>";
    let link = "<link rel=\"stylesheet\" href=\"/storage-pages.css\">";
    let html = insert(page, link).unwrap();
    assert!(html.find(link).unwrap() < html.find("</head>").unwrap());
    let hero_end = html.find("</section>").unwrap();
    let prices = html.find("id=\"prices\"").unwrap();
    assert!(hero_end < prices && prices < html.find(">next<").unwrap(), "{html}");
    assert_eq!(insert(&html, link).unwrap().matches(link).count(), 1, "the sheet is linked once");
    for id in ["ci-est-builds", "ci-est-minutes", "ci-est-vcpus", "ci-est-gb", "ci-est-speed", "ci-est-ours", "ci-est-storage", "ci-est-f4"] {
        assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
    }
    assert!(html.contains("net, reverse charge for EU businesses"));
    assert!(!html.contains("http://") && !html.contains("https://") && !html.contains("fetch("), "the estimator makes no request");
}

#[test]
fn the_words_are_short_and_say_what_it_does() {
    for (key, text) in WORDS {
        assert!(text.split_whitespace().count() <= 25, "{key}: {text}");
        let lower = format!(" {} ", text.to_lowercase());
        for word in [" not ", " never ", " no ", "n't "] {
            assert!(!lower.contains(word), "{key}: {text}");
        }
    }
}
