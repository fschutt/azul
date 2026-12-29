use std::collections::BTreeMap;

use azlin_sdt::sitemeta_web::{Code, FunctionLimits};
use serde_json::json;

use super::*;

pub(crate) fn field(name: &str, kind: &str) -> Field {
    let (kind, optional) = FieldKind::parse(kind).unwrap();
    Field { name: name.to_string(), kind, optional }
}

pub(crate) fn function(name: &str, input: &[(&str, &str)], output: &[(&str, &str)]) -> ServerFunction {
    ServerFunction {
        name: name.to_string(),
        code: Code::Function("f".to_string()),
        who: vec![Who::User],
        input: input.iter().map(|(name, kind)| field(name, kind)).collect(),
        bind: Vec::new(),
        output: output.iter().map(|(name, kind)| field(name, kind)).collect(),
        reach: Vec::new(),
        hook: None,
        proposed: None,
        env: Vec::new(),
        limits: FunctionLimits::default(),
    }
}

pub(crate) fn person(sub: &str) -> VisitorClaims {
    VisitorClaims {
        token: b"t".to_vec(),
        signed_in: true,
        // As the sign-in makes them: no claim is called `sub`.
        claims: BTreeMap::from([("user.id".to_string(), Claim::Bytes(sub.as_bytes().to_vec())), ("user.level".to_string(), Claim::Int(7)), ("user.group".to_string(), Claim::Bytes(b"staff, buyers".to_vec()))]),
        can_write: false,
        address: None,
    }
}

fn read(function: &ServerFunction, value: &Value) -> Result<Value, String> {
    input(function, value.to_string().as_bytes(), &person("u7")).map_err(|wrong| wrong.text())
}

#[test]
fn each_type_takes_its_values_and_nothing_else() {
    let one = |kind: &str, value: Value| read(&function("f", &[("x", kind)], &[]), &json!({ "x": value })).map(|mut out| out["x"].take());
    let good = [
        ("int", json!(7), json!(7)),
        ("int", json!(-9_223_372_036_854_775_808i64), json!(-9_223_372_036_854_775_808i64)),
        // The fields of a form are text.
        ("int", json!("12"), json!(12)),
        ("int", json!("-1"), json!(-1)),
        ("float", json!(1.5), json!(1.5)),
        ("float", json!("2.25"), json!(2.25)),
        ("bool", json!(true), json!(true)),
        ("str(3)", json!("abc"), json!("abc")),
        ("str(3)", json!("ü1"), json!("ü1")),
        ("enum(card,paypal)", json!("card"), json!("card")),
        ("url(https://a.test/x/*)", json!("https://a.test/x/1?y=2"), json!("https://a.test/x/1?y=2")),
        ("url(https://a.test/x)", json!("https://a.test/x"), json!("https://a.test/x")),
    ];
    for (kind, value, want) in good {
        assert_eq!(one(kind, value.clone()), Ok(want), "{kind} {value}");
    }
    let bad = [
        ("int", json!(1.5)),
        ("int", json!(18_446_744_073_709_551_615u64)),
        ("int", json!("07")),
        ("int", json!("7 OR 1=1")),
        ("int", json!("1e3")),
        ("int", json!([7])),
        ("int", json!(true)),
        ("float", json!("NaN")),
        ("float", json!("inf")),
        ("bool", json!("true")),
        ("bool", json!(1)),
        ("str(3)", json!("abcd")),
        ("str(3)", json!("üü")),
        ("str(9)", json!("a\0b")),
        ("str(9)", json!(5)),
        ("str(9)", json!({ "$ne": 1 })),
        ("enum(card,paypal)", json!("cash")),
        ("url(https://a.test/x/*)", json!("https://a.test/y")),
        ("url(https://a.test/x/*)", json!("https://a.test.evil/x/")),
        ("url(https://a.test/*)", json!("https://a.test@evil.test/")),
        ("url(https://a.test/*)", json!("https://a.test/\r\nSet-Cookie: x")),
        ("url(https://a.test/*)", json!("javascript:alert(1)")),
    ];
    for (kind, value) in bad {
        let why = one(kind, value.clone()).unwrap_err();
        assert!(why.starts_with("x is "), "{kind} {value}: {why}");
        // What came is not said back: it may stand in a log.
        assert!(!why.contains("evil") && !why.contains("OR 1"), "{why}");
    }
}

#[test]
fn a_field_that_is_missing_is_named_and_one_that_nobody_knows_is_dropped() {
    let function = function("f", &[("cart_id", "int"), ("note", "str(20)?")], &[]);
    assert_eq!(read(&function, &json!({})), Err("cart_id is missing".to_string()));
    assert_eq!(read(&function, &json!({ "cart_id": null })), Err("cart_id is missing".to_string()));
    assert_eq!(read(&function, &json!({ "cart_id": 1, "note": null, "price": 1, "is_admin": true, "CART_ID": 9 })), Ok(json!({ "cart_id": 1 })));
}

#[test]
fn a_bound_field_comes_from_the_token_whatever_was_sent() {
    let mut function = function("f", &[], &[]);
    function.bind = vec![("user_id".to_string(), "sub".to_string()), ("level".to_string(), "user.level".to_string()), ("plan".to_string(), "user.plan".to_string())];
    assert_eq!(read(&function, &json!({ "user_id": 1, "level": 99, "plan": "gold" })), Ok(json!({ "user_id": "u7", "level": 7, "plan": null })));
    assert_eq!(identity(&person("u7"))["sub"], "u7");
    // Claims without a sign-in are none.
    let mut nobody = person("u7");
    nobody.signed_in = false;
    assert_eq!(input(&function, b"{}", &nobody).unwrap(), json!({ "user_id": null, "level": null, "plan": null }));
    assert_eq!(identity(&nobody), json!({}));
}

#[test]
fn an_input_that_is_no_object_is_refused() {
    let function = function("f", &[], &[]);
    let read = |bytes: &[u8]| input(&function, bytes, &person("u7"));
    assert_eq!(read(b"").unwrap(), json!({}));
    assert_eq!(read(b"[]").unwrap(), json!({}));
    for bytes in [&b"[1]"[..], b"7", b"\"x\"", b"{", b"null", b"\xff"] {
        assert!(read(bytes).is_err(), "{bytes:?}");
    }
    // A pile of brackets ends the reading and not the program.
    assert!(read("[".repeat(100_000).as_bytes()).is_err());
}

#[test]
fn only_who_is_named_may_call() {
    let (user, nobody) = (person("u7"), VisitorClaims::anonymous());
    assert!(may_call(&[Who::User], &user) && !may_call(&[Who::User], &nobody));
    assert!(may_call(&[Who::Anyone], &nobody));
    assert!(may_call(&[Who::Group("buyers".to_string())], &user));
    assert!(!may_call(&[Who::Group("buyer".to_string())], &user) && !may_call(&[Who::Group("buyers".to_string())], &nobody));
    assert!(!may_call(&[], &user));
}

#[test]
fn an_answer_has_the_fields_of_the_file_and_no_other() {
    let function = function("f", &[], &[("redirect", "url(https://pay.test/*)"), ("order_id", "int"), ("hint", "str(5)?")]);
    let good = json!({ "redirect": "https://pay.test/s/1", "order_id": 3, "password_hash": "$2y$..." });
    assert_eq!(output(&function, &good).unwrap(), json!({ "redirect": "https://pay.test/s/1", "order_id": 3 }));
    assert_eq!(output(&function, &json!({ "redirect": "https://evil.test/", "order_id": 3 })).unwrap_err().field, "redirect");
    assert_eq!(output(&function, &json!({ "redirect": "https://pay.test/" })).unwrap_err().text(), "order_id is missing");
    assert!(output(&function, &json!([1])).is_err());
}
