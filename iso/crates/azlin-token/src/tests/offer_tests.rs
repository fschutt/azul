//! What the token server offers, read from the payment methods registry: the payer country's own
//! order, the routes its providers carry for a German business, the plan's currency and whether
//! it recurs, the fee ceiling, the tier's methods, and the surfaces the app and the adapter can
//! show.

use azul_pay_methods::Amount;

use crate::providers::{
    keys_from_env, ladder_method, offers, ordered, MethodOffer, Mode, OfferCtx, ProviderOffer,
    Providers, Secrets, SurfaceKind,
};

const BASE: &str = "http://127.0.0.1:8081";

fn eur(cents: i64) -> Amount {
    Amount::new("EUR", cents)
}

fn stripe_keys(fields_page: bool) -> Secrets {
    Secrets {
        id: "stripe".into(),
        mode: Mode::Test,
        secret_key: "sk_test_secret".into(),
        webhook_secrets: vec!["whsec_offer".into()],
        public: Some("pk_test_public".into()),
        api_base: None,
        fields_page: fields_page.then(|| format!("{BASE}/fields/stripe/v1")),
        test_clocks: false,
        login: None,
        trans_key: None,
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
        methods: vec![],
    }
}

fn gocardless_keys() -> Secrets {
    Secrets {
        id: "gocardless".into(),
        mode: Mode::Test,
        secret_key: "sandbox_token".into(),
        webhook_secrets: vec!["gc-offer".into()],
        public: None,
        api_base: None,
        fields_page: None,
        test_clocks: false,
        login: None,
        trans_key: None,
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
        methods: vec![],
    }
}

fn build(keys: Vec<Secrets>, dev: bool) -> Providers {
    Providers::build(keys, dev, BASE).expect("the providers")
}

fn both() -> Providers {
    build(vec![stripe_keys(true), gocardless_keys()], false)
}

/// A yearly 1TB checkout (59.99 EUR) from Germany, every surface.
fn yearly<'a>() -> OfferCtx<'a> {
    OfferCtx {
        country: "DE",
        currencies: vec!["EUR".into()],
        base: "EUR",
        recurring: false,
        months: 12,
        prices: vec![eur(5_999)],
        ladder_methods: &[],
        surfaces: &[],
    }
}

fn pln(minor: i64) -> Amount {
    Amount::new("PLN", minor)
}

/// A Polish payer's checkout from a ladder with a zloty price: the payer's currency first.
fn in_zloty<'a>(months: i64, recurring: bool, zloty: i64, euro: i64) -> OfferCtx<'a> {
    OfferCtx {
        country: "PL",
        currencies: vec!["PLN".into(), "EUR".into()],
        months,
        recurring,
        prices: vec![pln(zloty), eur(euro)],
        ..yearly()
    }
}

fn of<'a>(offers: &'a [ProviderOffer], provider: &str) -> Option<&'a ProviderOffer> {
    offers.iter().find(|o| o.provider == provider)
}

fn method<'a>(offers: &'a [ProviderOffer], provider: &str, id: &str) -> Option<&'a MethodOffer> {
    of(offers, provider).and_then(|o| o.methods.iter().find(|m| m.method == id))
}

fn ids(offers: &[ProviderOffer], provider: &str) -> Vec<String> {
    of(offers, provider)
        .map(|o| o.methods.iter().map(|m| m.method.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn a_dutch_payer_sees_ideal_first_and_sepa_through_both_providers() {
    let o = offers(
        &both(),
        &OfferCtx {
            country: "NL",
            ..yearly()
        },
    );
    assert_eq!(
        ids(&o, "stripe").first().map(String::as_str),
        Some("ideal"),
        "{o:?}"
    );
    let ideal = method(&o, "stripe", "ideal").expect("iDEAL");
    assert_eq!(ideal.rank, 0);
    assert_eq!(
        ideal.surfaces,
        vec![SurfaceKind::Browser],
        "a bank login stays in the browser"
    );
    assert!(method(&o, "stripe", "sepa_debit").is_some());
    assert_eq!(ids(&o, "gocardless"), ["sepa_debit"]);
}

#[test]
fn the_cheaper_route_of_a_method_is_preferred() {
    let o = offers(&both(), &yearly());
    // 59.99: Stripe 0.35 against GoCardless 1 % + 0.20 = 0.80
    assert!(
        method(&o, "stripe", "sepa_debit")
            .expect("stripe")
            .preferred
    );
    assert!(
        !method(&o, "gocardless", "sepa_debit")
            .expect("gocardless")
            .preferred
    );
    let monthly = OfferCtx {
        months: 1,
        recurring: true,
        prices: vec![eur(149)],
        ..yearly()
    };
    let o = offers(&both(), &monthly);
    // 1.49: GoCardless 0.21 against Stripe 0.35
    assert!(
        method(&o, "gocardless", "sepa_debit")
            .expect("gocardless")
            .preferred
    );
    assert!(
        !method(&o, "stripe", "sepa_debit")
            .expect("stripe")
            .preferred
    );
}

#[test]
fn a_polish_payer_pays_a_one_off_blik_in_zloty_through_conversion() {
    let o = offers(
        &both(),
        &OfferCtx {
            country: "PL",
            ..yearly()
        },
    );
    assert_eq!(
        ids(&o, "stripe").first().map(String::as_str),
        Some("blik"),
        "{o:?}"
    );
    let blik = method(&o, "stripe", "blik").expect("BLIK");
    assert_eq!(
        blik.charge,
        Some(eur(5_999)),
        "the session charges the ladder's price"
    );
    assert_eq!(
        blik.presented_in.as_deref(),
        Some("PLN"),
        "the provider converts for the payer"
    );
    assert_eq!(blik.flow, "code");
    assert_eq!(blik.expires_minutes, 2);
    assert_eq!(blik.surfaces, vec![SurfaceKind::Page, SurfaceKind::Browser]);
    assert_eq!(blik.provider_type, "blik");
    let card = method(&o, "stripe", "card").expect("card");
    assert_eq!(
        card.presented_in, None,
        "a card is charged in euros as it is"
    );
}

#[test]
fn a_monthly_plan_offers_only_methods_that_recur_in_its_currency() {
    let monthly = |country| OfferCtx {
        country,
        months: 1,
        recurring: true,
        prices: vec![eur(899)],
        ..yearly()
    };
    let o = offers(&both(), &monthly("PL"));
    assert!(
        method(&o, "stripe", "blik").is_none(),
        "recurring BLIK needs a price in zloty: {o:?}"
    );
    assert!(method(&o, "stripe", "card").is_some());
    let o = offers(&both(), &monthly("DE"));
    assert!(
        method(&o, "stripe", "wero").is_none(),
        "Wero has no recurring payments yet"
    );
    assert!(method(&o, "stripe", "paypal").is_some());
    assert!(method(&o, "gocardless", "sepa_debit").is_some());
    for m in o.iter().flat_map(|p| &p.methods) {
        assert!(m.recurring, "{m:?}");
    }
}

#[test]
fn a_method_above_the_fee_ceiling_waits_for_a_bigger_price() {
    // MobilePay 1.5 % + 0.36: 38 % of 0.99, 5 % of 7.49
    let small = OfferCtx {
        country: "DK",
        months: 1,
        prices: vec![eur(99)],
        ..yearly()
    };
    assert!(method(&offers(&both(), &small), "stripe", "mobilepay").is_none());
    let year = OfferCtx {
        country: "DK",
        months: 12,
        prices: vec![eur(749)],
        ..yearly()
    };
    let o = offers(&both(), &year);
    let mobilepay = method(&o, "stripe", "mobilepay").expect("MobilePay at 7.49");
    assert_eq!(mobilepay.fee_level, "low");
}

#[test]
fn logins_open_in_the_browser_only() {
    let o = offers(&both(), &yearly());
    for id in ["paypal", "klarna"] {
        let m = method(&o, "stripe", id).unwrap_or_else(|| panic!("{id}: {o:?}"));
        assert_eq!(m.surfaces, vec![SurfaceKind::Browser], "{id}");
    }
}

#[test]
fn the_app_s_surfaces_narrow_the_offer() {
    let browser = [SurfaceKind::Browser];
    let o = offers(
        &both(),
        &OfferCtx {
            country: "CH",
            surfaces: &browser,
            ..yearly()
        },
    );
    assert_eq!(
        method(&o, "stripe", "twint").expect("TWINT").surfaces,
        vec![SurfaceKind::Browser]
    );
    let fields = [SurfaceKind::Fields];
    let o = offers(
        &both(),
        &OfferCtx {
            country: "CH",
            surfaces: &fields,
            ..yearly()
        },
    );
    assert!(
        method(&o, "stripe", "twint").is_none(),
        "TWINT has no fields: {o:?}"
    );
    assert!(method(&o, "stripe", "card").is_some());
}

#[test]
fn a_route_closed_to_german_businesses_is_not_offered() {
    let o = offers(
        &both(),
        &OfferCtx {
            country: "JP",
            ..yearly()
        },
    );
    let stripe = ids(&o, "stripe");
    assert!(stripe.iter().any(|m| m == "card"), "{stripe:?}");
    for closed in ["konbini", "paypay"] {
        assert!(
            !stripe.iter().any(|m| m == closed),
            "Stripe takes {closed} for Japanese accounts only"
        );
    }
}

#[test]
fn an_unknown_country_starts_with_cards() {
    let o = offers(
        &both(),
        &OfferCtx {
            country: "XX",
            ..yearly()
        },
    );
    let card = method(&o, "stripe", "card").expect("card");
    assert_eq!(card.rank, 0);
}

#[test]
fn stripe_without_a_fields_page_offers_no_fields() {
    let without = build(vec![stripe_keys(false)], false);
    let o = offers(&without, &yearly());
    assert_eq!(of(&o, "stripe").and_then(|p| p.fields_page.clone()), None);
    for m in of(&o, "stripe")
        .map(|p| p.methods.as_slice())
        .unwrap_or_default()
    {
        assert!(!m.surfaces.contains(&SurfaceKind::Fields), "{m:?}");
    }
    let o = offers(&both(), &yearly());
    assert!(method(&o, "stripe", "card")
        .expect("card")
        .surfaces
        .contains(&SurfaceKind::Fields));
}

#[test]
fn a_fake_provider_serves_the_real_provider_s_routes_on_its_loopback_origin() {
    let fake = Secrets {
        id: "fake-stripe".into(),
        api_base: Some("http://127.0.0.1:8784/stripe".into()),
        ..stripe_keys(false)
    };
    let o = offers(
        &build(vec![fake], true),
        &OfferCtx {
            country: "NL",
            ..yearly()
        },
    );
    let p = of(&o, "fake-stripe").expect("the fake's offer");
    assert_eq!(p.origins, vec!["127.0.0.1".to_string()]);
    assert_eq!(p.methods.first().map(|m| m.method.as_str()), Some("ideal"));
    let real = offers(&both(), &yearly());
    let origins = of(&real, "stripe")
        .map(|p| p.origins.clone())
        .unwrap_or_default();
    assert!(
        origins.iter().any(|h| h == "checkout.stripe.com"),
        "the registry's origins: {origins:?}"
    );
}

#[test]
fn the_operator_s_activation_list_limits_a_provider() {
    let only_cards = Secrets {
        methods: vec!["card".into()],
        ..stripe_keys(true)
    };
    let o = offers(
        &build(vec![only_cards, gocardless_keys()], false),
        &yearly(),
    );
    assert_eq!(ids(&o, "stripe"), ["card"]);
    let typo = Secrets {
        methods: vec!["cheque".into()],
        ..stripe_keys(true)
    };
    let err = Providers::build(vec![typo], false, BASE).expect_err("a method the registry lacks");
    assert!(err.contains("cheque"), "{err}");
}

#[test]
fn a_tier_s_methods_limit_the_offer() {
    let sepa_only = ["sepa".to_string()];
    let o = offers(
        &both(),
        &OfferCtx {
            ladder_methods: &sepa_only,
            ..yearly()
        },
    );
    assert_eq!(ids(&o, "stripe"), ["sepa_debit"], "{o:?}");
    assert_eq!(ids(&o, "gocardless"), ["sepa_debit"]);
}

#[test]
fn a_bank_transfer_is_offered_for_yearly_plans_only() {
    let month = OfferCtx {
        months: 1,
        prices: vec![eur(899)],
        ..yearly()
    };
    assert!(method(&offers(&both(), &month), "stripe", "bank_transfer").is_none());
    assert!(method(&offers(&both(), &yearly()), "stripe", "bank_transfer").is_some());
}

#[test]
fn the_price_ladder_sells_debits_transfers_and_the_rest() {
    let p = both();
    assert_eq!(ladder_method(&p.registry, "sepa_debit"), Some("sepa"));
    assert_eq!(ladder_method(&p.registry, "bacs_debit"), Some("sepa"));
    assert_eq!(
        ladder_method(&p.registry, "bank_transfer"),
        Some("bank_transfer")
    );
    assert_eq!(ladder_method(&p.registry, "blik"), Some("card"));
    assert_eq!(ladder_method(&p.registry, "card"), Some("card"));
    assert_eq!(ladder_method(&p.registry, "cheque"), None);
}

#[test]
fn the_activated_methods_come_from_the_environment() {
    let env = std::collections::BTreeMap::from([
        ("PROVIDERS", "stripe:test"),
        ("PROVIDER_STRIPE_SECRET_KEY", "sk_test_x"),
        ("PROVIDER_STRIPE_WEBHOOK_SECRET", "whsec_x"),
        ("PROVIDER_STRIPE_PUBLIC", "pk_test_x"),
        ("PROVIDER_STRIPE_METHODS", "card, ideal ,blik"),
    ]);
    let get = |k: &str| env.get(k).map(|v| v.to_string());
    let keys = keys_from_env(&get).expect("parsed");
    assert_eq!(keys[0].methods, ["card", "ideal", "blik"]);
}

#[test]
fn the_offer_names_each_method_s_flow_and_how_it_is_shown() {
    let o = offers(&both(), &yearly());
    let json = of(&o, "stripe").expect("stripe").to_json();
    let first = &json["methods"][0];
    assert_eq!(first["method"], "paypal", "the German order: {json}");
    for key in [
        "flow",
        "handoff",
        "rank",
        "provider_type",
        "fee_level",
        "preferred",
        "settles",
        "recurring",
    ] {
        assert!(!first[key].is_null(), "{key} missing: {first}");
    }
}

#[test]
fn a_method_its_country_does_not_list_is_not_offered_there() {
    // both serve Germany and are routed through Stripe, but German payers are not offered them
    let o = offers(&both(), &yearly());
    for id in ["amazon_pay", "revolut_pay", "link"] {
        assert!(method(&o, "stripe", id).is_none(), "{id}: {o:?}");
    }
    let us = offers(
        &both(),
        &OfferCtx {
            country: "US",
            ..yearly()
        },
    );
    assert!(
        method(&us, "stripe", "amazon_pay").is_some(),
        "the US list has it: {us:?}"
    );
}

#[test]
fn the_methods_come_once_each_in_the_country_s_order_through_their_cheapest_provider() {
    let o = offers(&both(), &yearly());
    let order: Vec<(String, &str)> = ordered(&o)
        .into_iter()
        .map(|(m, p)| (m.method.clone(), p))
        .collect();
    let methods: Vec<&str> = order.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(methods[..3], ["paypal", "sepa_debit", "card"], "{order:?}");
    // 59.99 a year: SEPA through Stripe costs 0.35, through GoCardless 0.80
    assert_eq!(order[1].1, "stripe");
    let monthly = OfferCtx {
        months: 1,
        recurring: true,
        prices: vec![eur(149)],
        ..yearly()
    };
    let o = offers(&both(), &monthly);
    let order = ordered(&o);
    let sepa = order
        .iter()
        .find(|(m, _)| m.method == "sepa_debit")
        .expect("SEPA");
    assert_eq!(
        sepa.1, "gocardless",
        "1.49 a month: GoCardless 0.21 against Stripe 0.35"
    );
    let mut seen = std::collections::BTreeSet::new();
    assert!(
        order.iter().all(|(m, _)| seen.insert(m.method.clone())),
        "each method once"
    );
}

#[test]
fn an_offer_says_what_personal_data_the_method_needs_and_what_the_app_must_ask() {
    let o = offers(&both(), &yearly());
    let gc = method(&o, "gocardless", "sepa_debit").expect("SEPA");
    assert_eq!(
        gc.needs_identity,
        ["name", "email", "address"],
        "GoCardless's mandate page asks them"
    );
    assert!(
        gc.identity_in_app.is_empty(),
        "the app asks nothing: the provider's page does"
    );
    let card = method(&o, "stripe", "card").expect("card");
    assert!(card.needs_identity.is_empty() && card.identity_in_app.is_empty());
    let json = of(&o, "gocardless").expect("gocardless").to_json();
    assert_eq!(
        json["methods"][0]["needs_identity"],
        serde_json::json!(["name", "email", "address"])
    );
    assert_eq!(json["methods"][0]["identity_in_app"], serde_json::json!([]));
}

// ---- the payer's own currency ----

#[test]
fn a_polish_payer_is_charged_in_zloty_where_the_ladder_has_a_zloty_price() {
    let o = offers(&both(), &in_zloty(12, false, 26_199, 5_999));
    let blik = method(&o, "stripe", "blik").expect("BLIK");
    assert_eq!(blik.charge, Some(pln(26_199)));
    assert_eq!(blik.currency, "PLN");
    assert_eq!(
        blik.presented_in, None,
        "paid in its own currency: nothing to convert"
    );
    let card = method(&o, "stripe", "card").expect("card");
    assert_eq!(
        card.charge,
        Some(pln(26_199)),
        "a card is charged in the payer's currency too"
    );
    // the fee is the provider's euro fee on the euro price: 1.5 % + 0.25 of 59.99 is low
    assert_eq!(card.fee_level, "low");
}

#[test]
fn a_monthly_blik_plan_recurs_in_zloty_once_the_ladder_has_a_zloty_price() {
    let o = offers(&both(), &in_zloty(1, true, 2_599, 599));
    let blik = method(&o, "stripe", "blik").expect("recurring BLIK in zloty");
    assert!(blik.recurring);
    assert_eq!(blik.charge, Some(pln(2_599)));
}

#[test]
fn a_method_paid_only_in_its_own_currency_waits_for_a_price_in_it() {
    let euro_only = OfferCtx {
        country: "SE",
        ..yearly()
    };
    let o = offers(&both(), &euro_only);
    assert!(
        method(&o, "stripe", "swish").is_none(),
        "Swish is paid in kronor, never converted: {o:?}"
    );
    assert!(method(&o, "gocardless", "autogiro").is_none());
    let kronor = OfferCtx {
        country: "SE",
        currencies: vec!["SEK".into(), "EUR".into()],
        prices: vec![Amount::new("SEK", 66_900), eur(5_999)],
        ..yearly()
    };
    let o = offers(&both(), &kronor);
    let swish = method(&o, "stripe", "swish").expect("Swish with a krona price");
    assert_eq!(swish.charge, Some(Amount::new("SEK", 66_900)));
    let autogiro = method(&o, "gocardless", "autogiro").expect("Autogiro with a krona price");
    assert_eq!(autogiro.currency, "SEK");
}

#[test]
fn a_british_payer_s_bacs_debit_is_charged_in_pounds() {
    let pounds = OfferCtx {
        country: "GB",
        currencies: vec!["GBP".into(), "EUR".into()],
        prices: vec![Amount::new("GBP", 4_999), eur(5_999)],
        ..yearly()
    };
    let o = offers(&both(), &pounds);
    let bacs = method(&o, "gocardless", "bacs_debit").expect("Bacs");
    assert_eq!(bacs.charge, Some(Amount::new("GBP", 4_999)));
    assert_eq!(bacs.provider_type, "bacs");
}

#[test]
fn a_renewal_is_offered_only_what_charges_its_locked_currency() {
    // a customer who bought in zloty renews in zloty, whatever the country says today
    let locked = OfferCtx {
        currencies: vec!["PLN".into()],
        prices: vec![pln(26_199)],
        ..yearly()
    };
    let o = offers(&both(), &locked);
    assert!(
        method(&o, "gocardless", "sepa_debit").is_none(),
        "a SEPA debit is in euros: {o:?}"
    );
    assert!(method(&o, "stripe", "sepa_debit").is_none());
    assert_eq!(
        method(&o, "stripe", "card").and_then(|m| m.charge.clone()),
        Some(pln(26_199))
    );
}

#[test]
fn without_a_tier_an_offer_still_names_the_currency_it_would_charge() {
    let open = OfferCtx {
        prices: Vec::new(),
        ..in_zloty(12, false, 0, 0)
    };
    let o = offers(&both(), &open);
    let blik = method(&o, "stripe", "blik").expect("BLIK");
    assert_eq!(blik.currency, "PLN");
    assert_eq!(blik.charge, None);
    let json = of(&o, "stripe").expect("stripe").to_json();
    assert_eq!(json["methods"][0]["currency"], "PLN", "{json}");
}

#[test]
fn no_country_is_ever_routed_to_a_provider_without_an_adapter() {
    // the registry knows Mollie and PayPal as providers, but nothing sells through them: the
    // offers name only configured adapters, and the server refuses to be configured with them
    let registry = azul_pay_methods::Registry::builtin().expect("the registry");
    let p = both();
    for country in registry
        .countries
        .iter()
        .map(|c| c.code.as_str())
        .filter(|c| *c != "*")
    {
        let ctx = OfferCtx {
            country,
            ..yearly()
        };
        for o in offers(&p, &ctx) {
            assert!(
                ["stripe", "gocardless"].contains(&o.provider),
                "{country}: {}",
                o.provider
            );
        }
    }
    // PayPal the method is Stripe's route (fake-stripe stands in for its page)
    assert!(ids(&offers(&p, &yearly()), "stripe").contains(&"paypal".to_string()));
    for id in ["mollie", "paypal", "fake-mollie", "fake-paypal"] {
        let env = |k: &str| match k {
            "PROVIDERS" => Some(format!("{id}:test")),
            k if k.ends_with("_TIMEOUT_SECS") => None,
            _ => Some("x".to_string()),
        };
        let keys = keys_from_env(&env).expect("read");
        assert!(
            Providers::build(keys, true, BASE).is_err(),
            "{id} has no adapter"
        );
    }
}
