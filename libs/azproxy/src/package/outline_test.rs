use super::*;

#[test]
fn functions_have_their_names_parameters_and_bodies() {
    let source = br#"<?php
namespace Shop\Pay;
use Stripe\{StripeClient, Refund as Back};
final class Till extends Base implements \Countable, Other {
    use Logs;
    public static function open(int $a, ?string $b, $c = array(1, 'x)'), self|null $d = null): array { return ['{' => "}$a"]; }
    abstract function none();
    private function count(): int { return 1; }
}
function begin(\Shop\Cart $cart) { $x = new class { function inner() {} }; return new StripeClient; }
"#;
    let outline = Outline::read(source);
    let names: Vec<String> = outline.functions.iter().map(Func::full_name).collect();
    assert_eq!(names, ["Shop\\Pay\\Till::open", "Shop\\Pay\\Till::count", "Shop\\Pay\\begin"]);
    let open = &outline.functions[0];
    assert!(open.is_static && !outline.functions[1].is_static);
    assert_eq!(open.returns, "array");
    let params: Vec<(&str, &str, bool)> = open.params.iter().map(|param| (param.name.as_str(), param.kind.as_str(), param.optional)).collect();
    assert_eq!(params, [("a", "int", false), ("b", "string", true), ("c", "", true), ("d", "self", true)]);
    assert_eq!(std::str::from_utf8(&source[open.body.0..open.body.1]).unwrap(), " return ['{' => \"}$a\"]; ");
    assert_eq!(outline.classes.iter().map(|class| class.name.as_str()).collect::<Vec<_>>(), ["Shop\\Pay\\Till"]);
    let all = outline.uses_without(&|_| false);
    assert!(["base", "countable", "other", "logs"].iter().all(|name| all.classes.contains(*name)), "{all:?}");
    let uses = outline.uses_of(&outline.functions[2]);
    assert!(uses.full.contains("stripe\\stripeclient"), "{uses:?}");
    assert_eq!(outline.acts, None);
}

#[test]
fn an_import_is_no_use_and_a_trait_is_one() {
    let outline = Outline::read(b"<?php use A\\B; use A\\C as D; class X { use T; function f() { return D::go() + \\E\\F::go(); } }");
    let uses = outline.uses_without(&|_| false);
    assert_eq!(uses.classes.iter().map(String::as_str).collect::<Vec<_>>(), ["c", "f", "t"]);
    assert!(uses.full.contains("a\\c") && uses.full.contains("e\\f"));
}

#[test]
fn a_file_that_does_something_is_told_from_one_that_declares() {
    for quiet in ["<?php const A = 1; define('B', 2); require __DIR__ . '/x.php'; function f() { echo 1; } class C { function m() { exit; } }", "<?php\ndeclare(strict_types=1);\nreturn ['a' => 1];\n", "<?php if (!function_exists('f')) { function f() { print 1; } }\n?>\n"] {
        assert_eq!(Outline::read(quiet.as_bytes()).acts, None, "{quiet}");
    }
    for (acts, line) in [("<?php\n\necho 1;", 3), ("<html>", 1), ("<?php function f() {} ?>\n<p>", 1), ("<?php\nsession_start();", 2), ("<?php $app = new App; $app->run();", 1), ("<?php exit;", 1)] {
        assert_eq!(Outline::read(acts.as_bytes()).acts.map(|(line, _)| line), Some(line), "{acts}");
    }
}
