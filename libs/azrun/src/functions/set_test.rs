use super::*;

fn text() -> Value {
    json!({
        "site": "shop.test", "version": 3, "tree": "/var/lib/azproxy/versions/3/tree", "guest": "/srv/shop", "runtime": format!("sha256-{}", "a".repeat(64)),
        "env": { "MODE": "live", "PAY": "${secret:PAY_KEY}", "ADDRESS": "http://127.0.0.1:${PORT}" }, "secrets": { "PAY_KEY": "sk-1" }, "live": true,
        "reach_socket": "/run/azproxy/reach.sock",
        "relay": { "socket": "/run/azproxy/db.sock", "user": "app", "password": "pw-of-the-relay", "database": "shop" },
        "functions": [
            { "name": "checkout.begin", "class": "Shop\\Checkout", "method": "begin", "reach": [["api.stripe.com", 443]], "time_ms": 5000, "memory_bytes": 134_217_728u64, "output_bytes": 16384 },
            { "name": "checkout.paid", "function": "Shop\\paid", "hook": true, "time_ms": 5000, "memory_bytes": 67_108_864u64, "output_bytes": 1024 }
        ]
    })
}

/// The announcement of a program that the site brings: two functions, each with one secret, and one of them uses the database.
fn own() -> Value {
    json!({
        "site": "shop.test", "version": 3, "tree": "/var/lib/azproxy/versions/3/tree", "module": "_azl/server/functions.wasm", "called": "server/pay.wasm",
        "secrets": { "PAY_KEY": "sk-1", "HOOK_KEY": "hk-1" }, "live": true,
        "relay": { "socket": "/run/azproxy/db.sock", "user": "app", "password": "pw-of-the-relay", "database": "shop" },
        "functions": [
            { "name": "checkout.begin", "module_function": "begin", "env": { "PAY": "${secret:PAY_KEY}", "SHOP": "${HOST}", "DATABASE_URL": "mysql://?charset=utf8" }, "time_ms": 5000, "memory_bytes": 134_217_728u64, "output_bytes": 16384 },
            { "name": "checkout.paid", "module_function": "paid", "env": { "HOOK": "${secret:HOOK_KEY}" }, "hook": true, "time_ms": 5000, "memory_bytes": 67_108_864u64, "output_bytes": 1024 }
        ]
    })
}

#[test]
fn an_announcement_is_read_and_written_the_same() {
    let set = FunctionSet::from_json(&text().to_string()).unwrap();
    assert_eq!(set.functions[0].code, Code::Method { class: "Shop\\Checkout".to_string(), method: "begin".to_string() });
    assert_eq!(set.functions[0].reach, [("api.stripe.com".to_string(), 443)]);
    assert!(set.functions[1].hook);
    assert_eq!(set.most_memory(), 134_217_728);
    assert_eq!(FunctionSet::from_json(&set.to_json()).unwrap(), set);
}

#[test]
fn the_program_gets_its_variables_its_secrets_and_the_way_to_the_database() {
    let set = FunctionSet::from_json(&text().to_string()).unwrap();
    let init: Value = serde_json::from_slice(&set.init().unwrap()).unwrap();
    assert_eq!(init["env"]["PAY"], "sk-1");
    assert!(init["env"].get("ADDRESS").is_none(), "a sandbox has no port");
    assert_eq!((&init["env"]["AZL_DB_HOST"], &init["env"]["AZL_DB_NAME"]), (&json!("127.0.0.1:3306"), &json!("shop")));
    assert_eq!(init["secrets"]["AZL_DB_PASSWORD"], "pw-of-the-relay");
    assert_eq!(init["functions"]["checkout.paid"], json!({ "function": "Shop\\paid" }));
    assert_eq!(set.secret_values(), ["sk-1", "pw-of-the-relay"]);
}

#[test]
fn a_program_of_the_site_is_read_and_written_the_same() {
    let set = FunctionSet::from_json(&own().to_string()).unwrap();
    assert_eq!(set.runtime, Runtime::OfTheSite { module: "_azl/server/functions.wasm".to_string(), called: "server/pay.wasm".to_string() });
    assert_eq!(set.functions[0].code, Code::Module("begin".to_string()));
    assert_eq!(FunctionSet::from_json(&set.to_json()).unwrap(), set);
}

#[test]
fn the_first_frame_of_a_module_holds_no_secret() {
    let set = FunctionSet::from_json(&own().to_string()).unwrap();
    let init = String::from_utf8(set.init().unwrap()).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&init).unwrap(), json!({ "site": "shop.test", "version": 3, "functions": { "checkout.begin": { "function": "begin" }, "checkout.paid": { "function": "paid" } } }));
}

#[test]
fn a_function_gets_the_variables_that_it_wrote_down_and_no_other() {
    let set = FunctionSet::from_json(&own().to_string()).unwrap();
    let of = |at: usize| set.variables_of(&set.functions[at]).unwrap().into_iter().collect::<std::collections::BTreeMap<_, _>>();
    let first = of(0);
    assert_eq!(first.keys().collect::<Vec<_>>(), ["DATABASE_URL", "PAY", "SHOP"]);
    assert_eq!((first["PAY"].as_str(), first["SHOP"].as_str()), ("sk-1", "shop.test"));
    assert_eq!(first["DATABASE_URL"], "mysql://app:pw-of-the-relay@127.0.0.1:3306/shop?charset=utf8");
    // The webhook has no word of the database and none of the other key.
    assert_eq!(of(1).into_iter().collect::<Vec<_>>(), [("HOOK".to_string(), "hk-1".to_string())]);
    assert_eq!(set.functions.iter().map(Function::uses_database).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn a_program_of_the_site_that_is_not_as_it_has_to_be_is_refused() {
    let wrong: [(&str, Value, &str); 9] = [
        // Below the folder of the proxy nobody can download it. Anywhere else everybody could.
        ("/module", json!("server/pay.wasm"), "nobody can download"),
        ("/module", json!("_azl/server/../../server/pay.wasm"), "nobody can download"),
        ("/module", json!("/_azl/server/pay.wasm"), "nobody can download"),
        ("/called", json!("pay\n.wasm"), "called"),
        ("/runtime", json!(format!("sha256-{}", "a".repeat(64))), "the program that the site brings"),
        ("/env", json!({ "PAY": "${secret:PAY_KEY}" }), "belong to its functions"),
        ("/secrets", json!({ "HOOK_KEY": "hk-1" }), "PAY_KEY"),
        ("/functions/0/module_function", json!("begin; evil"), "module_function"),
        ("/functions/1", json!({ "name": "checkout.paid", "function": "paid", "time_ms": 5000, "memory_bytes": 67_108_864u64, "output_bytes": 1024 }), "never mixed"),
    ];
    for (at, value, says) in wrong {
        let mut text = own();
        match text.pointer_mut(at) {
            Some(place) => *place = value.clone(),
            None => text[&at[1..]] = value.clone(),
        }
        let why = FunctionSet::from_json(&text.to_string()).unwrap_err();
        assert!(why.contains(says), "{at} = {value}: {why}");
    }
    // The functions of PHP share the variables of the version.
    let mut php = text();
    php["functions"][0]["env"] = json!({ "PAY": "x" });
    assert!(FunctionSet::from_json(&php.to_string()).unwrap_err().contains("share"));
}

#[test]
fn the_id_changes_with_a_secret_and_not_with_the_switch() {
    let set = FunctionSet::from_json(&text().to_string()).unwrap();
    let old = FunctionSet { live: false, ..set.clone() };
    assert_eq!(set.id(), old.id());
    let mut other = set.clone();
    other.secrets[0].1 = "sk-2".to_string();
    assert_ne!(set.id(), other.id());
}

#[test]
fn what_is_not_as_it_has_to_be_is_refused() {
    let wrong: [(&str, Value); 18] = [
        ("/guest", json!("/")),
        ("/guest", json!("/azl")),
        ("/guest", json!("/app/../etc")),
        ("/guest", json!("app")),
        ("/site", json!("Shop.test")),
        ("/tree", json!("/var/../etc")),
        ("/tree", json!("tree")),
        ("/runtime", json!("sha256-xyz")),
        ("/program", json!("../php")),
        ("/functions", json!([])),
        ("/functions/0/name", json!("Checkout begin")),
        ("/functions/0/class", json!("Shop; evil")),
        ("/functions/0/method", json!("a\\b")),
        ("/functions/0/reach", json!([["api.stripe.com", 0]])),
        ("/functions/0/reach", json!([["http://x", 443]])),
        ("/functions/0/time_ms", json!(0)),
        ("/functions/0/memory_bytes", json!(1u64 << 50)),
        ("/functions/1/name", json!("checkout.begin")),
    ];
    for (at, value) in wrong {
        let mut text = text();
        match text.pointer_mut(at) {
            Some(place) => *place = value.clone(),
            None => text[&at[1..]] = value.clone(),
        }
        assert!(FunctionSet::from_json(&text.to_string()).is_err(), "{at} = {value}");
    }
}

#[test]
fn a_secret_that_is_not_set_is_said_when_the_functions_are_announced() {
    let mut text = text();
    text["secrets"] = json!({});
    assert!(FunctionSet::from_json(&text.to_string()).unwrap_err().contains("PAY_KEY"));
}
