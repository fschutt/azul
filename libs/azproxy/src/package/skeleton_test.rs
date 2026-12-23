use super::*;
use crate::package::phpscan::lex_full;

fn read(text: &str) -> (Vec<Token>, Outline) {
    let lexed = lex_full(text.as_bytes(), true);
    let shape = outline(&lexed.tokens);
    (lexed.tokens, shape)
}

#[test]
fn classes_methods_functions_and_closures() {
    let (tokens, shape) = read(
        "<?php\nabstract class A extends \\X\\B implements I, J {\n  var $x = 1;\n  static public function &make($a, &$b = array(1, 2), ...$c) { $f = function ($q) use ($a) { return $q; }; }\n  abstract protected function none($a);\n}\ninterface I { function m(); }\nfunction top(array $list = [], $last) { if ($list) { return A::class; } }\n$o = new class(1) extends A { private function p() {} };\n",
    );
    assert_eq!(shape.classes.iter().map(|class| (class.name.as_str(), class.kind)).collect::<Vec<_>>(), [("A", Kind::Class), ("I", Kind::Interface), ("", Kind::Class)]);
    assert_eq!((shape.classes[0].extends.clone(), shape.classes[0].implements.clone()), (vec!["B".to_string()], vec!["I".to_string(), "J".to_string()]));
    let make = &shape.functions[0];
    assert_eq!((make.name.as_deref(), make.class, make.is_static, make.required()), (Some("make"), Some(0), true, 1));
    assert_eq!(make.params.iter().map(|param| (param.name.as_str(), param.by_ref, param.optional, param.variadic)).collect::<Vec<_>>(), [("a", false, false, false), ("b", true, true, false), ("c", false, false, true)]);
    assert_eq!((shape.functions[1].name.as_deref(), shape.functions[1].class), (None, None));
    assert_eq!((shape.functions[2].name.as_deref(), shape.functions[2].body), (Some("none"), None));
    let top = shape.functions.iter().find(|function| function.name.as_deref() == Some("top")).unwrap();
    assert_eq!((top.class, top.required()), (None, 2), "a parameter after an optional one has to be given");
    let last = shape.functions.last().unwrap();
    assert_eq!((last.name.as_deref(), last.class, last.is_private), (Some("p"), Some(2), true));
    let call = (0..tokens.len()).find(|&at| word(&tokens, at, "array")).unwrap() + 1;
    assert_eq!(shape.arguments(&tokens, call).len(), 2);
}

#[test]
fn broken_code_has_no_pairs_and_no_panic() {
    for text in ["<?php function (", "<?php class A {", "<?php } ) ] (", "<?php class", "<?php function f(", "<?php class A extends", "<?php f(a, { ) }", "<?php function f($a = ) {}", "<?php new class", "<?php ( { ) }"] {
        let (tokens, shape) = read(text);
        assert_eq!(shape.pair.len(), tokens.len());
        for (at, pair) in shape.pair.iter().enumerate() {
            assert!(pair.map_or(true, |other| shape.pair[other] == Some(at)), "{text}");
        }
        for at in 0..tokens.len() {
            let _ = (shape.function_at(at), shape.class_at(at), shape.arguments(&tokens, at));
        }
    }
}

#[test]
fn types_promotion_and_return_types() {
    let (_, shape) = read("<?php class A { function __construct(private readonly \\N\\X|null $a, ?int &$b, #[S(1)] string $c = 'x', $d) {} function b(): int { return 1; } function c() {} }");
    let make = &shape.functions[0];
    assert_eq!(make.params.iter().map(|param| (param.kind.as_str(), param.promoted, param.by_ref)).collect::<Vec<_>>(), [("\\n\\x|null", true, false), ("?int", false, true), ("string", false, false), ("", false, false)]);
    assert_eq!(shape.functions.iter().map(|function| function.returns).collect::<Vec<_>>(), [false, true, false]);
}
