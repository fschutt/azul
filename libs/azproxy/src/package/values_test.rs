use super::*;
use crate::package::{skeleton::outline, phpscan::lex_full};

/// The value of the argument of `see(...)`.
fn seen(text: &str) -> Value {
    let lexed = lex_full(format!("<?php {text}").as_bytes(), true);
    let shape = outline(&lexed.tokens);
    let at = lexed.tokens.iter().rposition(|token| token.tok == Tok::Ident("see".into())).unwrap();
    let span = shape.arguments(&lexed.tokens, at + 1)[0];
    Values::new(&lexed.tokens, &shape).of(span)
}

#[test]
fn what_an_expression_surely_is() {
    for (text, value) in [
        ("see(array(1));", Value::List),
        ("see([1, 2]);", Value::List),
        ("see(explode(',', $a));", Value::List),
        ("see($_POST);", Value::List),
        ("see((array) $a);", Value::List),
        ("$a = array(); see($a);", Value::List),
        ("$a = array(); $a['x'] = 1; see($a);", Value::List),
        ("$a = array(); foreach ($b as $a) { see($a); }", Value::Unknown),
        ("$a = array(); function f($a) { see($a); }", Value::Unknown),
        ("global $a; see($a);", Value::Unknown),
        ("$a = f($a); see($a);", Value::Unknown),
        ("for ($i = 0; $i < 3; $i++) { see($i); }", Value::Number),
        ("see(count($a));", Value::Number),
        ("see(count($a) . 'x');", Value::Text),
        ("see((int) $a);", Value::Number),
        ("see($a * 2);", Value::Number),
        ("see($a + $b);", Value::Unknown),
        ("see('');", Value::Empty),
        ("see('12');", Value::Digits),
        ("see(null);", Value::Null),
        ("see($a ? 1 : 2);", Value::Unknown),
        ("see(trim($a));", Value::Text),
        ("see((array(1)));", Value::List),
    ] {
        assert_eq!(seen(text), value, "{text}");
    }
}
