use std::{fs, path::PathBuf};

use super::*;

/// The files as the build has them: each text, or `None` for a file that is copied as it is.
fn built(files: &[&str], lenient: bool) -> Vec<Option<String>> {
    let mut facts = Facts::default();
    for text in files {
        facts.add(text.as_bytes());
    }
    let made_static = facts.made_static();
    let plan = Plan { facts: &facts, made_static: &made_static, lenient };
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
    for body in ["extract($x); return $y;", "return compact('a', 'b');", "return Set::extract($x);", "return self::compact($x);"] {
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
    assert_eq!(one("function __autoload($c) {} __autoload('x');"), "spl_autoload_register(static function ($azName) { azl_autoload($azName); }); function azl_autoload($c) {} azl_autoload('x');");
    assert_eq!(one("global $a, $HTTP_SESSION_VARS; $HTTP_SESSION_VARS['x'] = \"{$HTTP_SESSION_VARS['y']}\";"), "global $a, $HTTP_SESSION_VARS; $_SESSION['x'] = \"{$_SESSION['y']}\";");
    assert_eq!(one("(real) $a + ( Real\t)$b;"), "(float) $a + ( float\t)$b;");
    assert_eq!(one("$o->__autoload(1); class A { function __autoload() {} }"), "unchanged");
}

#[test]
fn bytes_that_are_no_utf_8_stay_what_they_are() {
    let mut facts = Facts::default();
    // ISO 8859-1: `ö` is one byte.
    let source = b"<?php class A { function A($x = '\xf6') {} } echo implode($a['gr\xf6\xdfe'], '\xe4'), $r[gr\xf6\xdfe], '\xfc';".to_vec();
    facts.add(&source);
    let plan = Plan { facts: &facts, made_static: &facts.made_static(), lenient: false };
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

#[test]
fn what_the_files_of_a_site_say() {
    let mut facts = Facts::default();
    facts.add(b"<?php if (!function_exists('split')) { function split($a) {} } function ereg() {} \\mysql_query('x'); $o->each(); A\\each(); array_map('mysql_escape_string', $x); $g = 'spliti'; $g(1); array_map([$this, 'split'], $x); usort($x, array($o, 'eregi')); $h = 'each'; $f = array('split' => 1); $HTTP_GET_VARS; mysqli_query($l, 'x');");
    assert_eq!(facts.own_shims.iter().map(String::as_str).collect::<Vec<_>>(), ["ereg"], "split looks first");
    assert_eq!(facts.shims.iter().map(String::as_str).collect::<Vec<_>>(), ["mysql_escape_string", "mysql_query", "spliti"]);
    assert!(facts.long_arrays.contains("HTTP_GET_VARS") && facts.mysqli);
    let mut asked = Facts::default();
    asked.add(b"<?php if (function_exists('get_magic_quotes_gpc') && get_magic_quotes_gpc()) {} if (!function_exists('mysql_connect')) die(); mysql_connect();");
    assert_eq!(asked.shims.iter().map(String::as_str).collect::<Vec<_>>(), ["mysql_connect"], "code that asks first runs without the function");
}

#[test]
fn the_list_of_shims_is_the_one_of_the_library() {
    let lexed = lex_full(crate::package::compat::LIBRARY.as_bytes(), false);
    let shape = outline(&lexed.tokens);
    let gentle = lexed.tokens.iter().position(|token| token.tok == Tok::Ident("lenient".into())).unwrap();
    let here = |lenient: bool| shape.functions.iter().filter(move |function| (function.word > gentle) == lenient).filter_map(|function| function.name.clone()).collect::<Vec<_>>();
    let mut known: Vec<String> = here(false).into_iter().filter(|name| !name.starts_with("azl_")).collect();
    known.extend(["get_magic_quotes_gpc", "get_magic_quotes_runtime", "set_magic_quotes_runtime", "magic_quotes_runtime"].map(str::to_string));
    known.sort();
    assert_eq!(known, SHIMS);
    assert!(LENIENT.iter().all(|(_, name)| here(true).contains(&(*name).to_string())));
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
    let same = ["create_function", "each_list", "ereg", "ereg_replace", "lenient_calls", "long_arrays", "magic_quotes", "money_format", "own_shim", "shim_by_name", "split", "untouched"];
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
        facts.add(text.as_bytes());
        review.file("x.php", text.as_bytes(), &facts, false);
        let _ = built(&[text], true);
    }
}

#[test]
fn deep_and_long_files_take_no_more_than_their_length() {
    let started = std::time::Instant::now();
    let deep = |open: &str, close: &str, count: usize| format!("<?php $x = {}1{};", open.repeat(count), close.repeat(count));
    let long = |part: &str, count: usize| format!("<?php {}", part.repeat(count));
    for text in [
        deep("(", ")", 100_000),
        deep("f(", ")", 100_000),
        deep("$a{", "}", 20_000),
        long("[", 200_000),
        long(") ] }", 100_000),
        long("{ ( ", 100_000),
        long("function f() ", 50_000),
        long("class A { function A() {} } ", 20_000),
        long("$a[b] = count($a) + 1; ", 50_000),
        long("$a + ", 200_000),
        long("f(&$a, ", 50_000),
        long("$a ? 1 : ", 20_000),
        format!("<?php // {}", "x".repeat(10 * 1024 * 1024)),
        format!("<?php $x = \"{}\";", "{$a} ".repeat(200_000)),
    ] {
        let mut facts = Facts::default();
        facts.add(text.as_bytes());
        let mut review = crate::package::review::Review::default();
        review.file("x.php", text.as_bytes(), &facts, false);
        let out = &built(&[&text], true)[0];
        assert!(out.as_ref().map_or(0, String::len) < 16 * 1024 * 1024, "{}", &text[..40.min(text.len())]);
        eprintln!("{:?} {}", started.elapsed(), &text[..30.min(text.len())]);
        assert!(started.elapsed().as_secs() < 120, "too slow at {}", &text[..40.min(text.len())]);
    }
}
