use super::{super::htaccess::Rules, *};

fn line(path: &str, line: usize, setting: Setting, turned: Turned) -> Line {
    Line { path: path.to_string(), line, setting, turned }
}

fn items(review: &Review) -> Vec<(&'static str, String, usize)> {
    review.items.iter().map(|item| (item.kind, item.path.clone(), item.line)).collect()
}

/// B1 of the review of the router: `off` somewhere took the escaping from the whole site, by the order of the files.
#[test]
fn one_line_that_says_on_counts_for_the_whole_site_and_each_off_is_named() {
    let files = |on: (&str, &str), off: (&str, &str, &str)| {
        let mut rules = Rules::default();
        let mut both = [(on.0, on.1, "php_flag magic_quotes_gpc on\n"), off];
        both.sort_unstable();
        for (path, dir, text) in both {
            rules.read(path, dir, text);
        }
        let escaping = Escaping::of(&rules.quotes);
        let mut review = Review::default();
        review.quotes(&rules.quotes, &escaping);
        assert!(rules.ini.is_empty() && rules.refused.is_empty(), "{rules:?}");
        (escaping, items(&review))
    };
    for (on, off, at) in [
        ((".htaccess", "/"), ("forum/.htaccess", "/forum/", "# Drupal\nphp_value magic_quotes_gpc 0\n"), 2),
        (("shop/.htaccess", "/shop/"), (".htaccess", "/", "php_flag magic_quotes_gpc off\n"), 1),
        ((".htaccess", "/"), ("api/.htaccess", "/api/", "<Files \"api.php\">\nphp_flag magic_quotes_gpc Off\n</Files>\n"), 2),
    ] {
        let (escaping, found) = files(on, off);
        assert_eq!(escaping, Escaping::Needed(line(on.0, 1, Setting::Gpc, Turned::On)), "{off:?}");
        assert_eq!(escaping.why().unwrap(), format!("{}:1 magic_quotes_gpc on", on.0));
        assert_eq!(found, [("magic-quotes", on.0.to_string(), 1), ("magic-quotes", off.0.to_string(), at)], "the line that counts, then the one that says otherwise");
    }
}

#[test]
fn a_value_that_nobody_knows_is_on_and_a_site_that_says_off_is_left_alone() {
    let read = |key: &str, value: &str| Line::read("a", 1, key, value).map(|line| (line.setting, line.turned));
    for value in ["on", "On", "1", "yes", "TRUE", "2", "\\", "on;"] {
        assert_eq!(read("Magic_Quotes_GPC", value), Some((Setting::Gpc, Turned::On)), "{value}");
    }
    for value in ["off", "0", "No", "false", "none", ""] {
        assert_eq!(read("magic_quotes_gpc", value), Some((Setting::Gpc, Turned::Off)), "{value}");
    }
    assert_eq!((read("filter.default", "magic_quotes"), read("filter.default", "add_slashes"), read("memory_limit", "1M")), (Some((Setting::Filter, Turned::On)), None, None), "PHP 8 has add_slashes itself");
    let off = [line("a", 1, Setting::Gpc, Turned::Off), line("a", 2, Setting::Sybase, Turned::On), line("b", 3, Setting::Runtime, Turned::On), line("b", 4, Setting::Runtime, Turned::Off)];
    let escaping = Escaping::of(&off);
    assert_eq!((escaping.is_needed(), escaping.why()), (false, None));
    let mut review = Review::default();
    review.quotes(&off, &escaping);
    assert_eq!(items(&review), [("magic-quotes-other", "a".to_string(), 2), ("magic-quotes-other", "b".to_string(), 3)]);
}

#[test]
fn a_parser_that_is_not_called_by_its_name_is_found() {
    let found = |code: &str| unescaped(format!("<?php\n{code}").as_bytes());
    for (code, what) in [
        ("call_user_func('Parse_Str', $q, $a);", "parse_str in a text"),
        ("$f = \"mb_parse_str\"; $f($q, $a);", "parse_str in a text"),
        ("eval(\"parse_str(\\$q, \\$a); $more\");", "parse_str in a text"),
        ("use function parse_str as read; read($q, $a);", "parse_str under another name"),
    ] {
        assert_eq!(found(code), [(2, what)], "{code}");
    }
    for code in ["parse_str($q, $a);", "if (function_exists('mb_parse_str')) { mb_parse_str($q, $a); }", "$o->parse($q); // parse_str", "echo 'parse';"] {
        assert!(found(code).is_empty(), "{code}");
    }
}
