use super::*;

fn items(files: &[&str]) -> Vec<(String, String, usize, String)> {
    let mut facts = Facts::default();
    for text in files {
        facts.add(text.as_bytes(), true);
    }
    let mut review = Review::default();
    for (at, text) in files.iter().enumerate() {
        review.file(&format!("{at}.php"), text.as_bytes(), &facts, &facts.made_static(), false);
    }
    review.items.into_iter().map(|item| (item.kind.to_string(), item.path, item.line, item.what)).collect()
}

fn kinds(text: &str) -> Vec<String> {
    items(&[&format!("<?php {text}")]).into_iter().map(|(kind, ..)| kind).collect()
}

#[test]
fn each_kind_has_its_place_and_what_is_surely_right_has_none() {
    for (text, kind) in [
        ("if ($_GET['a'] == 0) {}", "compare-zero"),
        ("if (0 == $x) {}", "compare-zero"),
        ("$n = strlen($a); if ($n == 'none') {}", "compare-zero"),
        ("count($row);", "count"),
        ("$x = null; echo count($x);", "count"),
        ("in_array(1, $list);", "list-argument"),
        ("$sum = ''; $sum += 3;", "arithmetic"),
        ("$name = 'x'; echo $name * 2;", "arithmetic"),
        ("$list = ''; $list[] = 1;", "text-as-list"),
        ("preg_replace('/a/ie', 'f()', $x);", "eval-modifier"),
        ("$$name['x'];", "variable-order"),
        ("$o->$name['x'];", "variable-order"),
        ("mcrypt_encrypt($a);", "removed-function"),
        ("if (is_resource($link)) {}", "resource"),
        ("class String {}", "reserved-name"),
        ("function match($a) {}", "reserved-name"),
        ("define('A', 1, true);", "constant-case"),
        ("new PDO($a);", "pdo-errors"),
        ("?><script language=\"PHP\">echo 1;</script>", "script-tag"),
        ("function f($a) {} f(&$x);", "call-by-reference"),
        ("$f(&$x);", "call-by-reference"),
        ("$p->m(&$x);", "call-by-reference"),
        ("class P { static function m($a) {} } P::m(&$x);", "call-by-reference"),
        ("$b = (unset) $a;", "not-parsed"),
        ("function g($this) {}", "not-parsed"),
        ("while ($a) { if ($b) { continue 2; } }", "not-parsed"),
        ("while ($a) { $f = function () { break; }; }", "not-parsed"),
        ("while ($a) { while ($b) { break $n; } }", "not-parsed"),
        ("do { break; } while ($a); break;", "not-parsed"),
        ("function g() { global $this; }", "not-parsed"),
        ("class A { function m($x) {} } class B extends A { function m(X $x) {} }", "signature"),
        ("class Util { function clean($a) { return $this->b; } } array_map(array('Util', 'clean'), $x);", "static-call"),
        ("class Util { function clean($a) { return $this->b; } } call_user_func('Util::clean', 1);", "static-call"),
        ("class Query { public function query($s) {} } (new Query)->query('a');", "constructor"),
        ("class Query { function Query($s) {} } $q = new Query(1); $q->Query(2);", "constructor"),
        ("class A { function A($x) {} } class B extends A { function a() {} }", "constructor-name"),
        ("function split($a) {}", "own-function"),
        ("mysql_query(\"SELECT * FROM t WHERE n = '$_GET[n]'\");", "visitor-in-sql"),
        ("$q = 'DELETE FROM t WHERE id = ' . $_POST['id'];", "visitor-in-sql"),
        ("echo 'Sum: ' . $a + $b;", "operator-order"),
        ("switch ($t) { case 0: break; case 'a': break; }", "compare-zero"),
    ] {
        assert_eq!(kinds(text), [kind], "{text}");
    }
    for text in ["if (strlen($a) == 0) {}", "$i = 3; if ($i == 0) {}", "if ($a === 0) {}", "$l = array(); count($l); in_array(1, $l);", "$sum = 0; $sum += 1;", "$a = 'x'; echo $a . 'y';", "preg_replace('/e/', 'a', $x);", "$o->name['x'];", "$o->count($x);", "function f(&$a) {} f(&$x);", "class Text { function match() {} }", "class P { static function m(&$a) {} } P::m(&$x); $p->m(&$x);", "call_user_func('f', &$x);", "$q = 'SELECT 1 WHERE id = ' . (int) $_GET['id'] . \" AND n = '\" . mysql_real_escape_string($_GET['n']) . \"'\";", "echo 'Sum: ' . ($a + $b), $a + $b . 'x';", "switch ($t) { case 'a': case 'b': }", "switch (strlen($t)) { case 0: case 'a': }", "class A { function A() {} } new A;", "while ($a) { switch ($b) { case 1: continue 2; } }", "for (;;) if ($a) break;", "foreach ($a as $b): break; endforeach;", "do { break; } while (0);", "while (1) { for (;;) break 2; }", "$o->break();", "implode(',', array(1));"] {
        assert_eq!(kinds(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn an_item_names_the_file_the_line_and_no_text_of_the_source() {
    let found = items(&["<?php\n\nclass A { function m(&$a) {} function n() { return $this->x; } static function s() {} }\n", "<?php\nclass B extends A { function m($a) {}\n function s() {} }\nA::n();\n$a = 'top secret words';\nif ($n == 0 && $a * 1) {}\n"]);
    let places: Vec<(&str, usize)> = found.iter().map(|(kind, path, line, _)| (kind.as_str(), if path == "1.php" { *line } else { 0 })).collect();
    assert_eq!(places, [("signature", 2), ("signature", 3), ("static-call", 4), ("compare-zero", 6), ("arithmetic", 6)]);
    assert!(found.iter().all(|(.., what)| !what.contains("secret")), "{found:?}");
}

#[test]
fn settings_that_are_gone_do_not_reach_php() {
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", "php_flag register_globals on\nphp_flag magic_quotes_gpc off\nphp_value memory_limit 128M\n");
    let mut review = Review::default();
    assert!(!review.settings(&mut rules));
    assert_eq!(rules.ini, [("memory_limit".to_string(), "128M".to_string())]);
    assert_eq!(review.counts.get("register-globals"), Some(&1));
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", "php_flag magic_quotes_gpc on\n");
    assert!(review.settings(&mut rules) && rules.ini.is_empty(), "the build escapes as the old server did");
    assert_eq!(review.counts.get("magic-quotes"), Some(&1));
}

#[test]
fn the_text_lists_each_kind_once_and_counts_what_is_over_the_cap() {
    let mut review = Review::default();
    for line in 0..MAX_ITEMS + 5 {
        review.add("count", "a.php", line, "count($x)");
    }
    review.add("resource", "b.php", 3, "is_resource");
    let text = text(&review);
    assert!(text.contains(&format!("## count ({})", MAX_ITEMS + 5)) && text.contains("- and 5 more\n") && text.contains("- a.php:0 `count($x)`\n"));
    assert!(text.contains("## resource (1)") && text.contains("- and 1 more"));
    assert_eq!(KINDS.iter().map(|(kind, ..)| kind).collect::<std::collections::BTreeSet<_>>().len(), KINDS.len());
}
