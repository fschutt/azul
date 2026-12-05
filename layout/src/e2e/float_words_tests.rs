//! NaN and infinity written as words: an op's float field takes "NaN", "inf"
//! and "-inf", any other text is refused by the field's name, an answer writes
//! a non-finite float as its word, and `assert_response`'s `finite` tells a
//! real number from one of those words.

use serde_json::json;

use super::float_words::{parse_float_word, to_json_value};
use super::full::eval_response_path;
use super::{parse_debug_event, DebugEvent};

#[test]
fn the_float_words_parse_in_any_case() {
    assert!(parse_float_word("NaN").is_some_and(f64::is_nan));
    assert!(parse_float_word("nan").is_some_and(f64::is_nan));
    assert_eq!(parse_float_word("inf"), Some(f64::INFINITY));
    assert_eq!(parse_float_word("+Inf"), Some(f64::INFINITY));
    assert_eq!(parse_float_word("Infinity"), Some(f64::INFINITY));
    assert_eq!(parse_float_word("-inf"), Some(f64::NEG_INFINITY));
    assert_eq!(parse_float_word("-INFINITY"), Some(f64::NEG_INFINITY));
    assert_eq!(parse_float_word("1.5"), Some(1.5));
    assert_eq!(parse_float_word("1e30"), Some(1e30));
    assert_eq!(parse_float_word("bogus"), None);
}

#[test]
fn a_float_field_takes_nan_as_a_word() {
    match parse_debug_event(json!({ "op": "mouse_down", "x": "NaN", "y": 2 })) {
        Ok(DebugEvent::MouseDown { x, y, .. }) => {
            assert!(x.is_nan(), "x = {x}");
            assert_eq!(y, 2.0);
        }
        other => panic!("mouse_down did not parse: {other:?}"),
    }
}

#[test]
fn a_float_field_still_takes_a_plain_number() {
    match parse_debug_event(json!({ "op": "mouse_down", "x": 10.5, "y": 3 })) {
        Ok(DebugEvent::MouseDown { x, y, .. }) => {
            assert_eq!(x, 10.5);
            assert_eq!(y, 3.0);
        }
        other => panic!("mouse_down did not parse: {other:?}"),
    }
}

#[test]
fn an_optional_float_field_takes_the_words_null_and_absence() {
    match parse_debug_event(json!({ "op": "mouse_move", "x": "-inf", "y": "Infinity" })) {
        Ok(DebugEvent::MouseMove { x, y, .. }) => {
            assert_eq!(x, Some(f32::NEG_INFINITY));
            assert_eq!(y, Some(f32::INFINITY));
        }
        other => panic!("mouse_move did not parse: {other:?}"),
    }
    match parse_debug_event(json!({ "op": "mouse_move", "x": null, "selector": "#a" })) {
        Ok(DebugEvent::MouseMove { x, y, .. }) => {
            assert_eq!(x, None);
            assert_eq!(y, None);
        }
        other => panic!("mouse_move did not parse: {other:?}"),
    }
}

#[test]
fn any_other_text_in_a_float_field_is_refused_by_the_field_name() {
    let err = parse_debug_event(json!({ "op": "mouse_down", "x": "bogus", "y": 1 }))
        .expect_err("\"bogus\" is not a float");
    assert!(err.contains("'x'") && err.contains("bogus"), "{err}");

    let err = parse_debug_event(json!({ "op": "mouse_move", "x": 1, "y": "wide" }))
        .expect_err("\"wide\" is not a float");
    assert!(err.contains("'y'") && err.contains("wide"), "{err}");
}

#[test]
fn an_answer_writes_a_non_finite_float_as_its_word() {
    #[derive(serde::Serialize)]
    struct Answer {
        nan: f32,
        up: f64,
        down: f32,
        plain: f32,
        maybe: Option<f64>,
        list: Vec<f32>,
    }
    let value = to_json_value(&Answer {
        nan: f32::NAN,
        up: f64::INFINITY,
        down: f32::NEG_INFINITY,
        plain: 1.5,
        maybe: None,
        list: vec![2.0, f32::NAN],
    })
    .expect("serialisable");
    assert_eq!(
        value,
        json!({
            "nan": "NaN",
            "up": "inf",
            "down": "-inf",
            "plain": 1.5,
            "maybe": null,
            "list": [2.0, "NaN"],
        })
    );
}

#[test]
fn type_finite_passes_a_number_and_fails_a_non_finite_word_or_null() {
    let answer = json!({ "a": 1.5, "b": "NaN", "c": null, "d": "-inf" });
    let check = |path: &str| eval_response_path(&answer, &json!({ "path": path, "type": "finite" }));

    let ok = check("a");
    assert!(ok.passed, "{}", ok.message);

    let nan = check("b");
    assert!(!nan.passed);
    assert!(nan.message.contains("not finite"), "{}", nan.message);

    let null = check("c");
    assert!(!null.passed, "{}", null.message);

    let down = check("d");
    assert!(!down.passed);
    assert!(down.message.contains("not finite"), "{}", down.message);
}

#[test]
fn type_number_says_not_finite_for_a_nan_word() {
    let answer = json!({ "a": "NaN" });
    let result = eval_response_path(&answer, &json!({ "path": "a", "type": "number" }));
    assert!(!result.passed);
    assert!(result.message.contains("not finite"), "{}", result.message);
}
