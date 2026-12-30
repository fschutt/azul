//! The payments of every function, built from the settings that the site gives it.

use serde_json::Value;

use super::*;
use crate::functions::Function;
use crate::settings::NAMES;
use crate::sign::Keys;

/// The settings of `function` in the file of the site, with a value for each secret and for what an operator fills in.
fn settings_of(function: Function) -> Settings {
    let site: Value = serde_json::from_str(include_str!("../site/azproxy.json")).unwrap();
    let list = site["server_functions"].as_array().unwrap();
    let name = function.name();
    let one = list.iter().find(|one| one["name"] == name.as_str());
    let env = &one.unwrap_or_else(|| panic!("{name} is not in the site"))["env"];
    let key = azlin_proto::b64(&[7; 32]);
    let seal = format!("g1:{key}");
    let keys = if function == Function::Settle {
        r#"{"PROVIDER_STRIPE_SECRET_KEY": "rk_test_1", "PROVIDER_STRIPE_WEBHOOK_SECRET": "whsec_1",
            "PROVIDER_GOCARDLESS_SECRET_KEY": "sandbox_1", "PROVIDER_GOCARDLESS_WEBHOOK_SECRET": "w"}"#
    } else {
        r#"{"PROVIDER_STRIPE_SECRET_KEY": "rk_test_2", "PROVIDER_GOCARDLESS_SECRET_KEY": "sandbox_2"}"#
    };
    let values: Vec<(&'static str, &str)> = NAMES
        .iter()
        .filter_map(|name| {
            let written = env[*name].as_str()?;
            let value = match *name {
                "SEAL_KEYS" => &seal,
                "ISSUER_KEYS" => "{}",
                "ISSUER_KEY_NAMES" => "1TB/2026, 5TB/2026",
                "MAP_ROOT" => "the name of a root key",
                "PROVIDER_KEYS" => keys,
                "PROVIDER_SETTINGS" => r#"{"PROVIDER_STRIPE_PUBLIC": "pk_test_1"}"#,
                "PAYMENTS_KEY" => written,
                _ if written.starts_with("${secret:") => &key,
                _ => written,
            };
            Some((*name, value))
        })
        .collect();
    Settings::these(&values)
}

/// The functions that the site has. KOMOJU and dLocal are not among its companies.
fn of_the_site() -> Vec<Function> {
    use crate::functions::Company;
    let mut all = Function::all();
    all.retain(|one| !matches!(one, Function::Heard(Company::Komoju | Company::DLocal)));
    all
}

#[test]
fn every_function_starts_with_the_settings_of_the_site() {
    for function in of_the_site() {
        let settings = settings_of(function);
        let has = |name| settings.get(name).is_some();
        if has("CTL_URL") {
            if let Err(why) = service(&settings, function.part()) {
                panic!("{function:?}: {why:?}");
            }
        }
        if has("INBOX_URL") {
            assert!(inbox(&settings).is_ok(), "{function:?}");
        }
        if has("REGIONS") {
            assert_eq!(plans(&settings).unwrap().regions.len(), 1, "{function:?}");
        }
        for (name, whom) in [
            ("SETTLE_KEY", For::Settle),
            ("OWED_KEY", For::Owed),
            ("INVITE_KEY", For::Invite),
        ] {
            if has(name) {
                assert!(
                    shared_key(&settings, name, whom).is_ok(),
                    "{function:?} {name}"
                );
            }
        }
    }
}

/// The text `${secret:PAY_PAYMENTS_KEY}` is no key, for the case that nobody has put the secret there.
#[test]
fn a_secret_that_is_not_filled_in_signs_nothing() {
    assert!(Keys::of(&settings_of(Function::Sign)).is_err());
}

/// The one that only shows offers does not start with a key that takes money.
#[test]
fn a_function_with_a_key_that_it_does_not_need_does_not_start() {
    let has = settings_of(Function::Begin);
    assert!(service(&has, Function::Begin.part()).is_ok());
    assert!(service(&has, Function::Offers.part()).is_err());
    // The one that sells does not start with the secret that reads webhooks.
    let has = settings_of(Function::Settle);
    assert!(service(&has, Function::Begin.part()).is_err());
}

#[test]
fn a_key_in_the_settings_that_everybody_may_see_is_refused() {
    let twice = r#"{"PROVIDER_STRIPE_SECRET_KEY": "rk_test_1"}"#;
    let settings = Settings::these(&[
        ("PROVIDERS", "stripe:test"),
        ("PROVIDER_SETTINGS", twice),
        ("PROVIDER_KEYS", twice),
        ("BASE_URL", "https://pay.example"),
    ]);
    let Err(Failed(why)) = providers(&settings, Part::Orders) else {
        panic!("it stands in both");
    };
    assert!(why.contains("PROVIDER_STRIPE_SECRET_KEY"), "{why}");
    assert!(!why.contains("rk_test_1"), "{why}");
}

#[test]
fn a_list_of_regions_that_does_not_read_is_no_empty_list() {
    let of = |text| plans(&Settings::these(&[("REGIONS", text)]));
    assert_eq!(of("1, 2").unwrap().regions.len(), 2);
    for text in ["", "eu", "1,,2", "1;2", "70000"] {
        assert!(of(text).is_err(), "{text:?}");
    }
}
