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
    let basis = words().into_iter().find(|w| w.key == "price-basis").unwrap().text;
    assert!(basis.contains(&format!("{UTILISATION_PERCENT}%")), "the sentence names the use the formula takes: {basis}");
}

#[test]
fn the_speed_up_is_the_measured_range() {
    assert!((918.0 / 583.0 - SPEEDUP_LOW).abs() < 0.01);
    assert!((55.2 / 18.4 - SPEEDUP_HIGH).abs() < 0.01);
}

#[test]
fn the_forges_are_the_listed_rows_with_a_price_for_every_size() {
    let names: Vec<&str> = FORGES.iter().map(|f| f.name).collect();
    assert_eq!(
        names,
        ["GitHub Actions", "GitLab SaaS", "Bitbucket Pipelines", "CircleCI", "Buildkite", "Ubicloud Standard", "Ubicloud Premium", "RunsOn"]
    );
    assert_eq!(FORGES.iter().filter(|f| f.runs_on).count(), 1);
    for forge in FORGES {
        for (i, size) in SIZES.iter().enumerate() {
            let per_vcpu = forge.usd_per_minute[i] / f64::from(*size);
            assert!((0.0002..=0.01).contains(&per_vcpu), "{}: {per_vcpu} USD per vCPU-minute at {size}", forge.name);
        }
        assert!(forge.usd_per_minute.windows(2).all(|w| w[0] <= w[1]), "{}: a larger runner costs at least as much", forge.name);
    }
}

fn forge(name: &str) -> &'static Forge {
    FORGES.iter().find(|f| f.name == name).unwrap()
}

#[test]
fn a_build_takes_the_smallest_runner_that_fits_and_grows_above_the_largest() {
    let github = forge("GitHub Actions");
    assert_eq!(usd_per_minute(github, 1.0), 0.006);
    assert_eq!(usd_per_minute(github, 4.0), 0.012);
    assert_eq!(usd_per_minute(github, 6.0), 0.022);
    assert_eq!(usd_per_minute(github, 16.0), 0.042);
    assert!((usd_per_minute(github, 32.0) - 0.084).abs() < 1e-12);
    // the same minutes everywhere: no row changes the minutes of a build
    assert!((month_usd(github, 400.0, 12.0, 4.0) - 400.0 * 12.0 * 0.012).abs() < 1e-9);
    assert!((month_usd(forge("Ubicloud Premium"), 100.0, 10.0, 8.0) - 100.0 * 10.0 * 0.008).abs() < 1e-9);
}

#[test]
fn runs_on_matches_its_own_example_of_130_58_usd_a_month() {
    // https://runs-on.com/pricing/ (2026-12-19): 10,000 jobs of 5 minutes on 4 vCPU (m8a.xlarge), each billed 30 s more,
    // Starter licence 350 / 12 = 29.17, AWS runners 94.39, control plane 7.02: 130.58 USD a month. The page computes the runners
    // with the unrounded spot price (94.39 / 55,000 minutes = 0.001716); the listed 0.0017 gives 93.50, so the total here is
    // 129.69, within 1 % of the page.
    let total = month_usd(forge("RunsOn"), 10_000.0, 5.0, 4.0);
    assert!((total - 129.69).abs() < 0.01, "{total}");
    assert!((total - 130.58).abs() / 130.58 < 0.01, "{total} against the page's 130.58");
    // the licence follows the launches a month
    let runs_on = forge("RunsOn");
    let runners = |builds: f64| builds * 5.5 * 0.0017;
    assert!((month_usd(runs_on, 60_000.0, 5.0, 4.0) - runners(60_000.0) - 1_050.0 / 12.0 - 7.02).abs() < 1e-6);
    assert!((month_usd(runs_on, 300_000.0, 5.0, 4.0) - runners(300_000.0) - 2_100.0 / 12.0 - 7.02).abs() < 1e-6);
    // a job is billed at least one minute
    assert!((month_usd(runs_on, 100.0, 0.25, 2.0) - 100.0 * 1.0 * 0.0009 - 350.0 / 12.0 - 7.02).abs() < 1e-9);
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
    for id in ["ci-est-builds", "ci-est-minutes", "ci-est-vcpus", "ci-est-gb", "ci-est-speed", "ci-est-ours", "ci-est-storage", "ci-est-f4", "ci-est-f7"] {
        assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
    }
    assert!(html.contains("net, reverse charge for EU businesses"));
    assert!(!html.contains("http://") && !html.contains("https://") && !html.contains("fetch("), "the estimator makes no request");
}

#[test]
fn the_words_are_short_and_say_what_it_does() {
    for super::Word { key, text } in words() {
        assert!(text.split_whitespace().count() <= 25, "{key}: {text}");
        let lower = format!(" {} ", text.to_lowercase());
        for word in [" not ", " never ", " no ", "n't "] {
            assert!(!lower.contains(word), "{key}: {text}");
        }
    }
}

#[test]
fn the_prices_are_a_card_of_two_columns_and_the_other_forges_are_folded_away() {
    let card = price_card_html();
    assert_eq!(card.matches("<div class=\"sdk-price-tier\">").count(), SIZES.len(), "{card}");
    assert!(card.contains("16 <span>vCPU</span>") && card.contains("data-num=\"0.004\" data-d=\"4\""), "a runner of 16 vCPUs a minute: {card}");
    assert!(card.contains("<div class=\"sdk-price-grid\">"), "the grid of the plans of /sdk: {card}");
    let html = section_html();
    let details = html.find("<details class=\"ci-est-more\">").expect("the other forges are folded away");
    assert!(html.find("id=\"ci-est-ours\"").unwrap() < details && details < html.find("id=\"ci-est-f0\"").unwrap(), "{html}");
    assert!(!html[details..].contains("<details open"), "{html}");
    // nothing is sold on the page while the link of the credits is empty
    assert!(!html.contains("Buy CI credits") && !html.contains("sdk-pay-marks"), "{html}");
}
