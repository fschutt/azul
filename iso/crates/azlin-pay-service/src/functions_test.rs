//! What each function of the site holds, read from the file that the site is packed with.

use azlin_sdt::sitefile;
use serde_json::json;

use super::*;
use crate::settings::NAMES;

const FILE: &str = include_str!("../site/azproxy.json");

fn site() -> Value {
    serde_json::from_str(FILE).unwrap()
}

/// The entry of `name` in `site`.
fn entry<'a>(site: &'a mut Value, name: &str) -> &'a mut Value {
    let list = site["server_functions"].as_array_mut().unwrap();
    list.iter_mut().find(|one| one["name"] == name).unwrap()
}

fn env_of(site: &Value, function: Function) -> BTreeSet<String> {
    let list = site["server_functions"].as_array().unwrap();
    let one = list
        .iter()
        .find(|one| one["name"] == function.name().as_str());
    let env = one.map(|one| one["env"].as_object().unwrap().keys().cloned());
    env.into_iter().flatten().collect()
}

/// A stranger sends what he wants to the address of a webhook. If he finds a hole in the function that takes it, he has the way
/// to a database with other deliveries, and no key: he cannot sign an entitlement, seal a row, or charge a card.
#[test]
fn the_function_that_reads_a_webhook_holds_no_signing_key() {
    let site = site();
    let mut hooks = 0;
    for one in site["server_functions"].as_array().unwrap() {
        if one.get("hook").is_none() {
            continue;
        }
        hooks += 1;
        let has: BTreeSet<&str> = texts(&one["env"])
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let few = BTreeSet::from(["INBOX_TOKEN", "INBOX_URL", "WITHOUT_HYBRID"]);
        assert_eq!(has, few, "{}", one["name"]);
        assert_eq!(
            one["reach"],
            json!([one["env"]["INBOX_URL"]]),
            "{}",
            one["name"]
        );
    }
    assert!(hooks >= 2, "{hooks}");
    // The key that signs is in one function, and that one has no way out.
    for function in Function::all() {
        let has = env_of(&site, function).contains("PAYMENTS_KEY");
        assert_eq!(has, function == Function::Sign, "{function:?}");
        assert_eq!(function.settings().contains("PAYMENTS_KEY"), has);
    }
    let mut site = site;
    assert_eq!(entry(&mut site, "pay.sign").get("reach"), None);
}

#[test]
fn the_site_gives_every_function_what_it_needs_and_no_more() {
    assert_eq!(rules(&site()), Vec::<String>::new());
    let read = sitefile::parse(FILE, "1.0.0");
    assert!(
        read.is_ok(),
        "azproxy does not take the file: {:?}",
        read.err()
    );
}

/// The program names its settings, and azproxy refuses a package in which one of them is in no function.
#[test]
fn every_setting_is_used_by_a_function() {
    let used: BTreeSet<&str> = Function::all()
        .iter()
        .flat_map(|one| one.settings())
        .collect();
    assert_eq!(used, NAMES.iter().copied().collect());
    for name in SECRET {
        assert!(used.contains(name), "{name}");
    }
}

#[test]
fn a_site_that_gives_away_a_key_is_named() {
    type Change = fn(&mut Value);
    let wrong: [(&str, Change, &str); 14] = [
        (
            "pay.heard.stripe",
            |one| one["env"]["PAYMENTS_KEY"] = json!("${secret:PAY_PAYMENTS_KEY}"),
            "it has PAYMENTS_KEY",
        ),
        (
            "pay.heard.stripe",
            |one| one["env"]["BOOKS_URL"] = json!("https://ctl.pay.example"),
            "it has BOOKS_URL",
        ),
        // Orders in a database of their own, which the daily backup does not read.
        (
            "pay.order",
            |one| {
                one["env"]["BOOKS_URL"] = json!("https://books.pay.example");
                one["reach"] = json!(["https://ctl.pay.example", "https://books.pay.example"]);
            },
            "write the same address",
        ),
        (
            "pay.heard.stripe",
            |one| one["reach"] = json!(["https://inbox.pay.example", "https://api.stripe.com"]),
            "may not reach https://api.stripe.com",
        ),
        (
            "pay.heard.stripe",
            |one| one["hook"] = json!(["Stripe-Version"]),
            "stripe-signature",
        ),
        (
            "pay.heard.stripe",
            |one| one["env"]["INBOX_URL"] = json!("https://ctl.pay.example"),
            "a database of the books",
        ),
        (
            "pay.sign",
            |one| one["reach"] = json!(["https://ctl.pay.example"]),
            "may not reach",
        ),
        (
            "pay.sign",
            |one| one["env"]["SETTLE_KEY"] = json!("${secret:PAY_SETTLE_KEY}"),
            "it has SETTLE_KEY",
        ),
        (
            "pay.sign",
            |one| one["env"]["PAYMENTS_KEY"] = json!("AAAA"),
            "is a secret",
        ),
        (
            "pay.sign",
            |one| one["env"]["INVITE_KEY"] = json!("${secret:PAY_OWED_KEY}"),
            "needs one of its own",
        ),
        (
            "pay.settle",
            |one| one["env"]["PROVIDER_KEYS"] = json!("${secret:PAY_ORDER_KEYS}"),
            "of the functions that sell",
        ),
        (
            "pay.offers",
            |one| one["env"]["ISSUER_KEYS"] = json!("${secret:PAY_ISSUER_KEYS}"),
            "it has ISSUER_KEYS",
        ),
        (
            "pay.order",
            |one| one["reach"] = json!([]),
            "reach lacks https://ctl.pay.example",
        ),
        (
            "pay.begin",
            |one| one["code"] = json!("files/server/pay.wasm::end"),
            "no function of this program",
        ),
    ];
    for (name, change, word) in wrong {
        let mut site = site();
        change(entry(&mut site, name));
        let found = rules(&site);
        assert!(
            found.iter().any(|line| line.contains(word)),
            "{name}, {word}: {found:?}"
        );
    }
    assert_eq!(rules(&json!({})), ["there is no list server_functions"]);
}

#[test]
fn a_function_has_one_name() {
    let mut names = BTreeSet::new();
    for function in Function::all() {
        assert_eq!(Function::of_code(&function.code()), Some(function));
        assert!(names.insert(function.name()), "{function:?}");
    }
    assert_eq!(
        Function::Heard(Company::GoCardless).name(),
        "pay.heard.gocardless"
    );
    assert_eq!(Function::of_code("heard_nobody"), None);
}
