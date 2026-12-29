use std::{fs, path::PathBuf};

use super::{
    super::{
        facts::Old,
        quotes::{Line, Setting, Turned},
    },
    *,
};

/// The files as the build has them: each text, or `None` for a file that is copied as it is.
fn built(files: &[&str], lenient: bool) -> Vec<Option<String>> {
    built_for(files, lenient, &Escaping::Unneeded)
}

fn built_for(files: &[&str], lenient: bool, escaping: &Escaping) -> Vec<Option<String>> {
    let mut facts = Facts::default();
    for text in files {
        facts.add(text.as_bytes(), true);
    }
    let made_static = facts.made_static();
    let plan = Plan { facts: &facts, made_static: &made_static, lenient, escaping };
    files.iter().map(|text| rewrite(text.as_bytes(), &plan, &mut Counts::new()).map(|bytes| String::from_utf8(bytes).unwrap())).collect()
}

fn one(text: &str) -> String {
    built(&[&format!("<?php {text}")], false)[0].as_deref().unwrap_or("<?php unchanged")["<?php ".len()..].to_string()
}

#[test]
fn offsets_in_braces_become_brackets_and_blocks_stay() {
    assert_eq!(one("echo $s{0}, $a['k']{$i + 1}{2}, $o->n{0}, A::$x{1};"), "echo $s[0], $a['k'][$i + 1][2], $o->n[0], A::$x[1];");
    assert_eq!(one("echo \"{$s{0}} {$a[\"x\"]{f($b{1})}}\";"), "echo \"{$s[0]} {$a[\"x\"][f($b[1])]}\";");
    for text in ["if ($a) { b(); }", "switch ($a[1]) { default: }", "class A extends B { }", "$o->{$name} = 1;", "function f() use ($x) { return 1; }", "class P { public string $n { get => 1; } }", "$x = \"a{b}\";", "do { } while ($a);"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
}

#[test]
fn a_key_without_quotes_gets_them_unless_it_is_a_constant() {
    assert_eq!(one("$r[name] = $o->row[id][x];"), "$r['name'] = $o->row['id']['x'];");
    assert_eq!(one("echo \"{$r[name]}\";"), "echo \"{$r['name']}\";");
    assert_eq!(one("echo $r[ID];"), "echo $r[(defined('ID') ? constant('ID') : 'ID')];");
    for text in ["define('Key', 1); $r[Key];", "defined('Key') || f(); $r[Key];",  "const Key = 1; $r[Key];", "$r[PHP_OS];", "$r[true];", "$r[__CLASS__];", "$r[f(x)];", "$r[A::B];", "echo \"$r[name]\";", "return [name];"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
    assert_eq!(one("define($n, 1); $r[key];"), "define($n, 1); $r[(defined('key') ? constant('key') : 'key')];", "with a constant of any name, it is asked when the line runs");
}

#[test]
fn references_at_the_call_go_and_the_others_stay() {
    assert_eq!(one("f(&$a, 1, &$b[1]); $o->m(&$a); new A(&$x); $f(&$y);"), "f($a, 1, $b[1]); $o->m($a); new A($x); $f($y);");
    assert_eq!(one("$a = & new A; $b = array(&new B);"), "$a =  new A; $b = array(new B);");
    for text in ["$a = array(&$b);", "$a = &$b;", "function f(&$a, &$b) {}", "class A { function &m(&$a) {} }", "$f = function (&$a) use (&$b) {};", "foreach ($a as $k => &$v) {}", "f($a & $b);", "if ($a & $b) {}", "$x = [&$y];", "f($a, $b && $c);"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
}

#[test]
fn the_arguments_of_implode_change_places_when_the_second_is_the_glue() {
    assert_eq!(one("implode($l, ',');"), "implode(',', $l);");
    assert_eq!(one("implode(implode($l{0}, '-'), PHP_EOL);"), "implode(PHP_EOL, implode('-', $l[0]));");
    for text in ["implode(',', $l);", "implode($a, $b);", "implode('a', 'b');", "$o->implode($l, ',');", "function implode($a) {} implode($l, ',');"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
}

#[test]
fn an_old_constructor_gets_its_name_and_the_old_one_calls_it() {
    let out = built(&["<?php class A { private function A(&$x, $y = array(1)) { $this->x = $x; } }", "<?php class B extends A { function b() { parent::A(1); A::A(2); $this->A(3); } }"], false);
    assert_eq!(out[0].as_deref().unwrap(), "<?php class A { private function __construct(&$x, $y = array(1)) { $this->x = $x; } private function A(&$x, $y = array(1)) { self::__construct($x, $y); } }");
    assert_eq!(out[1].as_deref().unwrap(), "<?php class B extends A { function __construct() { parent::__construct(1); A::__construct(2); $this->A(3); } public function b() { self::__construct(); } }");
    for text in ["namespace N; class A { function A() {} }", "class A { function __construct() {} function A() {} }", "class A { static function A() {} }", "interface A { function A(); }", "function A() {} class B { function a() {} }"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
    // A class with a method of that name: two signatures would have to fit, so no old name.
    let out = built(&["<?php class A { function A($x) {} }", "<?php class C extends A { function A() {} }"], false);
    assert!(!out[0].as_deref().unwrap().contains("self::__construct"));
}

#[test]
fn a_method_that_uses_no_object_becomes_static_when_it_is_called_so() {
    let class = "<?php class T { function a($x) { return $x; } function b() { return $this->c; } function d() { return \"{$this->c}\"; } function e() { return self::a(1); } }";
    let out = built(&[class, "<?php T::a(1); T::b(); T::d(); T::e();"], false);
    assert_eq!(out[0].as_deref().unwrap(), class.replace("function a", "static function a").replace("function e", "static function e"));
    let out = built(&[class, "<?php class U extends T { function a($x) {} } T::a(1);"], false);
    assert_eq!(out[0], None, "a class below has the method without static");
    for body in ["extract($x); return $y;", "return compact('a', 'b');", "return Set::extract($x);", "return Other::compact($x);"] {
        let class = format!("<?php class S {{ function f($x) {{ {body} }} }}");
        assert_eq!(built(&[&class, "<?php S::f(1);"], false)[0].as_deref().unwrap(), class.replace("function f", "static function f"));
    }
    for body in ["return compact('a', 'this');", "return compact($x);", "return isset($this);", "eval($x);"] {
        assert_eq!(built(&[&format!("<?php class S {{ function f($x) {{ {body} }} }}"), "<?php S::f(1);"], false)[0], None, "{body}");
    }
    let own = "<?php class V { function a() { return self::b(); } function b() { return 1; } }";
    assert_eq!(built(&[own, "<?php $v = new V; $v->a();"], false)[0], None, "a call from a method with its object");
    let out = built(&["<?php interface I { function a(); }", "<?php class T implements I { function a() {} }", "<?php T::a();"], false);
    assert!(out.iter().all(Option::is_none), "the interface asks for a method of the object");
}

#[test]
fn a_method_takes_what_the_class_above_takes() {
    let out = built(&["<?php class A { function m($a, $b = 1) {} private function p($a) {} }", "<?php class B extends A { function m() {} function p() {} }", "<?php class C extends B { function m(X $a, $b, $c) {} }", "<?php class D extends A { function m(...$all) {} }"], false);
    assert_eq!(out[1].as_deref().unwrap(), "<?php class B extends A { function m($azMore0 = null, $azMore1 = null) {} function p() {} }");
    assert_eq!(out[2].as_deref().unwrap(), "<?php class C extends B { function m(X $a = null, $b = null, $c = null) {} }", "B::m asks for nothing");
    assert_eq!((&out[0], &out[3]), (&None, &None));
    // Classes with a namespace, and a parent that is there twice, once as the method needs it.
    let out = built(&["<?php namespace N; class A { function m($a) {} }", "<?php namespace N; class B extends A { function m() {} }", "<?php class P { function m() {} }", "<?php class P { function m($a) {} }", "<?php class Q extends P { function m() {} }"], false);
    assert!(out.iter().all(Option::is_none), "{out:?}");
}

#[test]
fn of_two_parameters_with_one_name_the_last_one_keeps_it() {
    assert_eq!(one("function f(&$a, $b, &$a = 1, $a) { return $a; }"), "function f(&$azSame0, $b, &$azSame2 = 1, $a) { return $a; }");
}

#[test]
fn a_chain_of_ternaries_is_bracketed_as_php_7_read_it() {
    assert_eq!(one("$x = $a ? 1 : $b ? 2 : 3;"), "$x = ($a ? 1 : $b) ? 2 : 3;");
    assert_eq!(one("return f($a == 1 ? 1 : $b ? 2 : $c ? 3 : 4, 5);"), "return f((($a == 1 ? 1 : $b) ? 2 : $c) ? 3 : 4, 5);");
    assert_eq!(one("echo $a ?: $b ? 1 : 2;"), "echo ($a ?: $b) ? 1 : 2;");
    for text in ["$a ? 1 : ($b ? 2 : 3);", "$a ? $b ? 1 : 2 : 3;", "$a ?: $b ?: $c;", "f($a ? 1 : 2, $b ? 3 : 4);", "function f(?int $a, ?A $b): ?int { return $a ? 1 : 2; }", "switch ($a) { case 1: $b ? 1 : 2; default: $c ? 1 : 2; }", "$a = [1 => $b ? 1 : 2, 2 => $c ? 1 : 2];", "$a ?? $b ? 1 : 2;", "if ($a ? 1 : 2) { } $b ? 1 : 2;"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
}

#[test]
fn autoload_the_session_array_and_casts() {
    assert_eq!(one("function __autoload($c) {} __autoload('x');"), "spl_autoload_register('azl_autoload'); function azl_autoload($c) {} azl_autoload('x');");
    assert_eq!(one("global $a, $HTTP_SESSION_VARS; $HTTP_SESSION_VARS['x'] = \"{$HTTP_SESSION_VARS['y']}\";"), "global $a, $HTTP_SESSION_VARS; $_SESSION['x'] = \"{$_SESSION['y']}\";");
    assert_eq!(one("(real) $a + ( Real\t)$b;"), "(float) $a + ( float\t)$b;");
    assert_eq!(one("$o->__autoload(1); class A { function __autoload() {} }"), "unchanged");
}

#[test]
fn bytes_that_are_no_utf_8_stay_what_they_are() {
    let mut facts = Facts::default();
    // ISO 8859-1: `ö` is one byte.
    let source = b"<?php class A { function A($x = '\xf6') {} } echo implode($a['gr\xf6\xdfe'], '\xe4'), $r[gr\xf6\xdfe], '\xfc';".to_vec();
    facts.add(&source, true);
    let plan = Plan { facts: &facts, made_static: &facts.made_static(), lenient: false, escaping: &Escaping::Unneeded };
    let out = rewrite(&source, &plan, &mut Counts::new()).unwrap();
    let wanted = b"<?php class A { function __construct($x = '\xf6') {} public function A($x = '\xf6') { self::__construct($x); } } echo implode('\xe4', $a['gr\xf6\xdfe']), $r['gr\xf6\xdfe'], '\xfc';";
    assert_eq!(out.escape_ascii().to_string(), wanted.escape_ascii().to_string());
}

#[test]
fn a_comment_that_php_8_takes_for_an_attribute_gets_a_space() {
    assert_eq!(one("#[2005-01-01] it's old\n$a = 1; #[todo] later\n$b = 2;"), "# [2005-01-01] it's old\n$a = 1; # [todo] later\n$b = 2;");
    for text in ["#[Attr]\nclass A { #[Pure] public function f(#[Sensitive] $a, #[X] ?int $b) {} }", "function g(\n  $u,\n  #[\\SensitiveParameter]\n  $p,\n  #[X]\n  string $q\n) {}", "#[A(\n  'x',\n  [1, 2]\n)]\n// why\n#[B]\nfunction f() {}", "$f = #[Pure] static fn ($x) => 1;", "# [Attr]\n$a = 1;"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
}

#[test]
fn the_data_after_the_end_of_the_code_is_no_code() {
    assert_eq!(one("echo $s{0}; __halt_compiler(); $s{0} (real) $r[name]"), "echo $s[0]; __halt_compiler(); $s{0} (real) $r[name]");
}

#[test]
fn a_site_with_code_of_php_8_keeps_a_method_with_the_name_of_its_class() {
    let class = "<?php class Filter { function filter($x) { return $x; } }";
    assert!(built(&[class], false)[0].is_some());
    for modern in ["<?php echo $a?->b;", "<?php echo match ($a) { 1 => 2 };", "<?php enum Suit: string { case A = 'a'; }"] {
        assert_eq!(built(&[class, modern], false)[0], None, "{modern}");
    }
    assert!(built(&[class, "<?php $o->match($a); function f() { } if ($a ? $b->c : 1) {}"], false)[0].is_some());
}

#[test]
fn lenient_calls_are_for_what_is_not_surely_a_list() {
    let out = built(&["<?php count($a); count(array()); $l = array(); \\count($l); strlen($a); strlen('x'); in_array(1, $l); in_array(1, $l, true); $o->count($a); implode($a, ','); sizeof($_POST); join($x);"], true);
    assert_eq!(
        out[0].as_deref().unwrap(),
        "<?php \\azl\\lenient\\count($a); count(array()); $l = array(); \\count($l); \\azl\\lenient\\strlen($a); strlen('x'); \\azl\\lenient\\in_array(1, $l); in_array(1, $l, true); $o->count($a); \\azl\\lenient\\implode(',', $a); sizeof($_POST); \\azl\\lenient\\implode($x);"
    );
}

fn corpus() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("compat/corpus");
    let mut files: Vec<(String, String)> = fs::read_dir(dir).unwrap().map(|item| item.unwrap().path()).filter(|path| path.extension().is_some_and(|ending| ending == "php")).map(|path| (path.file_stem().unwrap().to_string_lossy().into_owned(), fs::read_to_string(&path).unwrap())).collect();
    files.sort();
    files
}

#[test]
fn the_corpus_is_rewritten_once_and_no_line_moves() {
    let files = corpus();
    assert!(files.len() >= 26);
    // These run on the library alone, or have nothing old in them.
    let same = ["each_list", "ereg", "ereg_longest", "mysql_closed", "ereg_replace", "lenient_calls", "long_arrays", "magic_quotes", "money_format", "own_shim", "shim_by_name", "split", "untouched"];
    for (name, text) in &files {
        let out = &built(&[text], false)[0];
        assert_eq!(out.is_none(), same.contains(&name.as_str()), "{name}: {out:?}");
        let Some(out) = out else { continue };
        assert_eq!(out.lines().count(), text.lines().count(), "{name}");
        assert_eq!(built(&[out], false)[0], None, "{name}: a second run changes nothing:\n{out}");
    }
}

#[test]
fn broken_and_large_files_end_without_a_panic() {
    let mut texts: Vec<String> = corpus().into_iter().map(|(_, text)| text).collect();
    // Each corpus file, cut at many places: the middle of a string, of a bracket, of a name.
    for text in texts.clone() {
        let mut cut = 7;
        while cut < text.len() {
            if text.is_char_boundary(cut) {
                texts.push(text[..cut].to_string());
                texts.push(format!("<?php {}", &text[cut..]));
            }
            cut += 41;
        }
    }
    texts.extend(["<?php \u{0} \u{fffd} $", "<?php \"{$a[\"", "<?php <<<", "<?php $a{", "<?php f(&", "<?php ? : ? :", "<?php class A { function A(", "", "<?"].map(str::to_string));
    for text in &texts {
        let mut review = crate::package::review::Review::default();
        let mut facts = Facts::default();
        facts.add(text.as_bytes(), true);
        review.file("x.php", text.as_bytes(), &facts, &facts.made_static(), false);
        let _ = built(&[text], true);
    }
}

#[test]
fn deep_and_long_files_take_no_more_than_their_length() {
    type Made = Box<dyn Fn(usize) -> String>;
    let deep = |open: &'static str, close: &'static str| -> Made { Box::new(move |count| format!("<?php $x = {}1{};", open.repeat(count), close.repeat(count))) };
    let long = |part: &'static str| -> Made { Box::new(move |count| format!("<?php {}", part.repeat(count))) };
    let work = |text: &str| {
        let worked = azul_storage::testing::Worked::new();
        let mut facts = Facts::default();
        facts.add(text.as_bytes(), true);
        let mut review = crate::package::review::Review::default();
        review.file("x.php", text.as_bytes(), &facts, &facts.made_static(), false);
        let out = &built(&[text], true)[0];
        assert!(out.as_ref().map_or(0, String::len) < 16 * 1024 * 1024, "{}", &text[..40.min(text.len())]);
        worked.elapsed()
    };
    for (made, count) in [
        (deep("(", ")"), 100_000),
        (deep("f(", ")"), 100_000),
        (deep("$a{", "}"), 20_000),
        (long("["), 200_000),
        (long(") ] }"), 100_000),
        (long("{ ( "), 100_000),
        (long("function f() "), 50_000),
        (long("class A { function A() {} } "), 20_000),
        (long("$a[b] = count($a) + 1; "), 50_000),
        (long("$a + "), 200_000),
        (long("f(&$a, "), 50_000),
        (long("$a ? 1 : "), 20_000),
        (long("#[/*\n"), 50_000),
        (long("#[a(\n"), 50_000),
        (long("\"{$a{$a"), 60_000),
        (long("class A { function f() { "), 6_000),
        (long("class A { function A($x) { A::A(); self::b(); } function b() {} } "), 5_000),
        (Box::new(|count| format!("<?php // {}", "x".repeat(count))), 10 * 1024 * 1024),
        (Box::new(|count| format!("<?php $x = \"{}\";", "{$a} ".repeat(count))), 200_000),
    ] {
        let (part, text) = (made(count / 4), made(count));
        let (little, much) = (work(&part), work(&text));
        eprintln!("{little:?} {much:?} {}", &text[..30.min(text.len())]);
        // Four times the length is four times the work. With its square it would be sixteen times.
        assert!(much < little * 10 + std::time::Duration::from_millis(500), "{little:?} for a quarter and {much:?} for all of {}", &text[..40.min(text.len())]);
    }
}

/// Finding 1 of the review: a name that a class somewhere has too.
#[test]
fn parent_and_a_name_mean_the_constructor_only_when_that_class_is_above() {
    let page = "<?php class Base { function display() { return 'base'; } } class Page extends Base { function display() { return 'page' . parent::display(); } }";
    let out = built(&[page, "<?php class Display { var $x; function Display() { $this->x = 1; } }"], false);
    assert_eq!(out[0], None);
    assert!(out[1].as_deref().unwrap().contains("__construct"));
    // Over the head of B, whose own constructor is another one.
    let out = built(&["<?php class A { function A() {} } class B extends A { function B() { parent::A(); } } class C extends B { function C() { parent::A(); A::A(); parent::B(); } }"], false);
    let out = out[0].as_deref().unwrap();
    assert!(out.contains("function __construct() { parent::__construct(); }") && out.contains("function __construct() { A::__construct(); A::__construct(); parent::__construct(); }"), "{out}");
    // A class between has a method of that name.
    let out = built(&["<?php class A { function A() {} }", "<?php class B extends A { function B() {} function a() {} }", "<?php class C extends B { function m() { parent::A(); } }"], false);
    assert_eq!(out[2], None);
}

/// Findings 2 and 3: what keeps its object.
#[test]
fn a_method_that_needs_its_object_or_is_overridden_anywhere_stays() {
    for text in [
        "class A { public $n = 'ok'; function a1() { return self::b(); } function b() { return $this->n; } } A::a1();",
        "class A { public $n; function a1() { return A::inner(); } function inner() { return $this->n; } } A::a1();",
        "class A { public $n; function a1() { return call_user_func('self::z'); } function z() { return $this->n; } } A::a1();",
        "class V { public $t; function render($f) { include $f; } } V::render('t.php');",
        "class V { function m($f) { return self::$f(); } } V::m('x');",
        "class V { use T; function m() { return self::from_trait(); } } V::m();",
        // Called from a class below, with its object.
        "class V { function r() { return 1; } } class P extends V { function s() { return V::r(); } }",
        // Overridden by a class without a name.
        "class T { function m() { return 1; } } T::m(); $o = new class extends T { function m() { return 2; } };",
        // Its own call could not follow.
        "class T { function m() { return self::k(); } function k() { return 1; } } class U extends T { function k() { return 2; } } T::m();",
    ] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
    let out = built(&["<?php class T { function m() { return 1; } } T::m();", "<?php namespace N; class S extends \\T { function m() { return 2; } }"], false);
    assert_eq!(out[0], None);
    let class = "class T { function m() { return 1; } }";
    for call in ["array_map(array('T', 'm'), $x);", "call_user_func('T::m');", "usort($x, ['T', 'm']);", "class U { static function s() { T::m(); } }", "class U { function s() { T::m(); } }"] {
        assert_eq!(one(&format!("{class} {call}")), format!("{} {call}", class.replace("function m", "static function m")), "{call}");
    }
}

/// Finding 4: a method with the name of its class in code that is not old.
#[test]
fn a_method_is_no_constructor_when_the_code_says_so() {
    let query = "class Query { public function query($sql) { return \"q:$sql\"; } }";
    assert_eq!(one(&format!("{query} echo (new Query)->query('a');")), "unchanged");
    assert_eq!(one(&format!("{query} $q = new Query; $q->query('a');")), "unchanged", "it is called like a method, and `new` gives nothing");
    assert_eq!(one("class Filter { public function filter($x): string { return $x; } }"), "unchanged", "a constructor has no return type");
    for modern in ["function f(string|int $a) {}", "class B { function __construct(private $a) {} }", "final class C { public readonly int $a; }", "#[Attr]\nclass D {}", "try {} catch (E) {}", "function g(): static {}", "echo str_contains($a, 'b');", "function h(mixed $a) {}"] {
        assert_eq!(built(&["<?php class Filter { function filter($x) {} }", &format!("<?php {modern}")], false)[0], None, "{modern}");
    }
    for old in ["#[ReturnTypeWillChange]\nfunction f() {}", "if (!function_exists('str_contains')) { function str_contains() {} } str_contains($a, 'b');", "function g(?int $a): int {}"] {
        assert!(built(&["<?php class Filter { function filter($x) {} }", &format!("<?php {old}")], false)[0].is_some(), "{old}");
    }
    // Written as in PHP 4: it is the constructor, whatever else calls it.
    let mut facts = Facts::default();
    facts.add(b"<?php class Query { function Query($a) {} } class Page { public function Page($a) {} } $q = new Query(1); $q->Query(2); $p->page(1);", true);
    assert_eq!((facts.old_constructor("query"), facts.old_constructor("page"), facts.old_constructor("other")), (Old::Doubtful, Old::Left, Old::No));
}

/// Findings 7 and 20: the old name of a constructor.
#[test]
fn the_old_name_stays_unless_the_family_has_it() {
    let out = built(&["<?php class Cache { function Cache($d) {} } class FileCache extends Cache { function FileCache() { $this->Cache('/tmp'); } }", "<?php class Page { function cache() {} }"], false);
    assert!(out[0].as_deref().unwrap().contains("public function Cache($d) { self::__construct($d); }"), "a class of another family does not matter");
    let out = one("class Db { function Db($q = null) { $this->q = func_get_args(); } } class E { function E(&$a) { func_get_args(); } }");
    assert!(out.contains("public function Db($q = null) { self::__construct(...func_get_args()); }") && out.contains("public function E(&$a) { self::__construct($a); }"), "{out}");
}

/// Finding 8: a function is known from the first line of its file on.
#[test]
fn the_loader_of_classes_is_there_before_the_first_line() {
    assert_eq!(built(&["<?php\n$x = new Foo();\nfunction __autoload($c) {}\n"], false)[0].as_deref().unwrap(), "<?php spl_autoload_register('azl_autoload');\n$x = new Foo();\nfunction azl_autoload($c) {}\n");
    assert_eq!(one("if (!function_exists('__autoload')) { function __autoload($c) {} }"), "if (!function_exists('azl_autoload')) { function azl_autoload($c) {} spl_autoload_register('azl_autoload'); }");
    assert_eq!(one("spl_autoload_register('__autoload'); $x = '__autoload';"), "spl_autoload_register('azl_autoload'); $x = '__autoload';");
}

/// PHP 5 escaped what `parse_str` reads as well: a site that counts on it calls the function of the library, wherever the name is a call.
#[test]
fn a_site_that_counts_on_magic_quotes_reads_query_strings_with_them() {
    let escaping = Escaping::Needed(Line { path: ".htaccess".into(), line: 1, setting: Setting::Gpc, turned: Turned::On });
    let one = |text: &str| built_for(&[&format!("<?php {text}")], false, &escaping)[0].as_deref().unwrap_or("<?php unchanged")["<?php ".len()..].to_string();
    assert_eq!(one("parse_str($text); Parse_Str($t, $v); mb_parse_str($t, $v);"), "azl_parse_str($text, $azParsed); extract($azParsed); azl_parse_str($t, $v); azl_mb_parse_str($t, $v);");
    assert_eq!(one("if (mb_parse_str($t, $v)) { \\parse_str(f($s{0}), $w); }"), "if (azl_mb_parse_str($t, $v)) { \\azl_parse_str(f($s[0]), $w); }");
    assert_eq!(one("$f = create_function('$r', 'parse_str($r, $a); return $a;');"), "$f = create_function('$r', 'azl_parse_str($r, $a); return $a;');");
    for text in ["$o->parse_str($t, $v);", "Url::parse_str($t, $v);", "My\\parse_str($t, $v);", "function_exists('parse_str');", "azl_parse_str($t, $v);"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
}

/// Findings 11 to 14: places that the first form did not reach, or changed too much.
#[test]
fn offsets_references_and_old_arrays_in_every_place() {
    assert_eq!(one("echo f(){0}, \"abc\"{1}, $o->{'s'}{2}, $o->m(){0}{1}, ${'n'}{0};"), "echo f()[0], \"abc\"[1], $o->{'s'}[2], $o->m()[0][1], ${'n'}[0];");
    assert_eq!(one("echo \"${r[name]} ${r['x']} ${r}\";"), "echo \"${r['name']} ${r['x']} ${r}\";");
    assert_eq!(one("sort(&self::$l); f(&A::$x);"), "sort(self::$l); f(A::$x);");
    assert_eq!(one("call_user_func('add', &$n, 2); call_user_func('add', $n);"), "call_user_func_array('add', array(&$n, 2)); call_user_func('add', $n);");
    assert_eq!(one("parse_str($text); parse_str($t, $v); $x = parse_str($t);"), "parse_str($text, $azParsed); extract($azParsed); parse_str($t, $v); $x = parse_str($t);");
    assert_eq!(one("$f = create_function('$r', 'return $r{0} . $r[name] . \\'x\\';');"), "$f = create_function('$r', 'return $r[0] . $r[\\'name\\'] . \\'x\\';');");
    assert_eq!(one("echo \"Hello $HTTP_SESSION_VARS[user] {$HTTP_SESSION_VARS['a']} \\$HTTP_SESSION_VARS\";"), "echo \"Hello $_SESSION[user] {$_SESSION['a']} \\$HTTP_SESSION_VARS\";");
    assert_eq!(one("$GLOBALS['HTTP_SESSION_VARS']['x'] = 1;"), "$GLOBALS['_SESSION']['x'] = 1;");
    for text in ["function f() { $HTTP_SESSION_VARS = array(); echo \"$HTTP_SESSION_VARS[a]\"; }", "unset($HTTP_SESSION_VARS);", "function f($HTTP_SESSION_VARS) {}"] {
        assert_eq!(one(text), "unchanged", "{text}");
    }
    assert_eq!(one("function f() { global $HTTP_SESSION_VARS; return $HTTP_SESSION_VARS['a']; }"), "function f() { global $HTTP_SESSION_VARS; return $_SESSION['a']; }");
    let out = built(&["<?php class A { function m(&$x) {} } class B extends A { function m() {} }"], false);
    assert!(out[0].as_deref().unwrap().contains("function m(&$azMore0 = null)"));
    assert_eq!(one("#[old helpers, see bug 12]\nfunction f() {}"), "# [old helpers, see bug 12]\nfunction f() {}");
    assert_eq!(one("if (version_compare(PHP_VERSION, '5.2.3', '<')) { function mysql_set_charset($c) {} }"), "if (version_compare(PHP_VERSION, '5.2.3', '<')) { if (!function_exists('mysql_set_charset')) { function mysql_set_charset($c) {} } }");
}

/// Finding 18: two changes that have a place in common.
#[test]
fn a_change_is_made_whole_or_not_at_all() {
    assert_eq!(one("implode($a ? $z : $b ? $y : $z, ',');"), "implode(',', ($a ? $z : $b) ? $y : $z);");
    let mut edits = Edits { source: b"abcdef", list: Vec::new(), groups: Vec::new() };
    edits.push("one", 0, 1, "X");
    edits.part(4, 5, "Y");
    edits.push("two", 0, 2, "Z");
    edits.push("three", 2, 2, "-");
    let (text, counts, left_out) = edits.apply();
    assert_eq!((text.as_slice(), left_out), (&b"Xb-cdYf"[..], true));
    assert_eq!(counts.keys().copied().collect::<Vec<_>>(), ["one", "three"]);
}

/// Finding 25: a constant of a class is no constant of the site.
#[test]
fn a_constant_of_a_class_is_no_key() {
    assert_eq!(one("class Col { const ID = 1; } echo $row[ID], $row[id];"), "class Col { const ID = 1; } echo $row[(defined('ID') ? constant('ID') : 'ID')], $row['id'];");
}
