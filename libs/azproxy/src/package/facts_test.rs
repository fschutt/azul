use super::*;

#[test]
fn what_the_files_of_a_site_say() {
    let mut facts = Facts::default();
    facts.add(b"<?php if (!function_exists('split')) { function split($a) {} } function ereg() {} \\mysql_query('x'); $o->each(); A\\each(); array_map('mysql_escape_string', $x); $g = 'spliti'; $g(1); array_map([$this, 'split'], $x); usort($x, array($o, 'eregi')); $h = 'each'; $f = array('split' => 1); $HTTP_GET_VARS; mysqli_query($l, 'x');", true);
    assert_eq!(facts.own_shims.iter().map(String::as_str).collect::<Vec<_>>(), ["ereg"], "split is in a block");
    assert_eq!(facts.shims.iter().map(String::as_str).collect::<Vec<_>>(), ["mysql_escape_string", "mysql_query", "spliti"]);
    assert!(facts.long_arrays.contains("HTTP_GET_VARS") && facts.mysqli);
    let mut asked = Facts::default();
    asked.add(b"<?php if (function_exists('get_magic_quotes_gpc') && get_magic_quotes_gpc()) {} if (!function_exists('mysql_connect')) die(); mysql_connect();", true);
    assert_eq!(asked.shims.iter().map(String::as_str).collect::<Vec<_>>(), ["mysql_connect"], "code that asks first runs without the function");
}

#[test]
fn the_list_of_shims_is_the_one_of_the_library() {
    let lexed = lex_full(crate::package::compat::LIBRARY.as_bytes(), false);
    let shape = outline(&lexed.tokens);
    let gentle = lexed.tokens.iter().position(|token| token.tok == Tok::Ident("lenient".into())).unwrap();
    let here = |lenient: bool| shape.functions.iter().filter(move |function| (function.word > gentle) == lenient).filter_map(|function| function.name.clone()).collect::<Vec<_>>();
    let mut known: Vec<String> = here(false).into_iter().filter(|name| !name.starts_with("azl_")).collect();
    known.sort();
    assert_eq!(known, SHIMS);
    for name in ["count", "strlen", "in_array", "array_key_exists", "implode"] {
        assert!(here(true).contains(&name.to_string()));
    }
}
