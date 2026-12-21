use super::*;

fn items(files: &[&str]) -> Vec<(String, String, usize, String)> {
    let mut facts = Facts::default();
    for text in files {
        facts.add(text.as_bytes());
    }
    let mut review = Review::default();
    for (at, text) in files.iter().enumerate() {
        review.file(&format!("{at}.php"), text.as_bytes(), &facts, false);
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
    ] {
        assert_eq!(kinds(text), [kind], "{text}");
    }
    for text in ["if (count($a = array()) == 0) {}", "$i = 3; if ($i == 0) {}", "if ($a === 0) {}", "$l = array(); count($l); in_array(1, $l);", "$sum = 0; $sum += 1;", "$a = 'x'; echo $a . 'y';", "preg_replace('/e/', 'a', $x);", "$o->name['x'];", "$o->count($x);", "function f(&$a) {} f(&$x);", "class Text { function match() {} }", "implode(',', array(1));"] {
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
    review.settings(&mut rules);
    assert_eq!(rules.ini, [("memory_limit".to_string(), "128M".to_string())]);
    assert_eq!(review.counts.get("register-globals"), Some(&1));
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
