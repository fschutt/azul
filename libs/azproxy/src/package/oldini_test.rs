use super::*;

#[test]
fn a_settings_file_is_read_as_php_reads_it() {
    let set = |line: usize, key: &str, value: &str, part: Part| Line::Setting { line, key: key.into(), value: value.into(), part };
    let text = "\u{feff}; a remark\r\n[PHP]\r\nmagic_quotes_gpc = On ; as before\r\n memory_limit=\"128M\"\r\nauto_prepend_file = none\n# old\nname = 'a;b' ; c\nmagic_quotes_gpc\nx[] = 1\nopen = \"one\n[HOST=a.test]\nprecision = 14\n[PHP]\nprecision = 12\n";
    assert_eq!(
        read(text),
        [
            set(3, "magic_quotes_gpc", "On", Part::Whole),
            set(4, "memory_limit", "128M", Part::Whole),
            set(5, "auto_prepend_file", "", Part::Whole),
            set(7, "name", "a;b", Part::Whole),
            Line::Unread { line: 8, start: None },
            Line::Unread { line: 9, start: None },
            Line::Unread { line: 10, start: None },
            set(12, "precision", "14", Part::Section),
            set(14, "precision", "12", Part::Whole),
        ]
    );
}

/// A host with several versions of PHP had a file for each, and an old Mac ended its lines in its own way.
#[test]
fn each_name_and_each_end_of_a_line_is_known() {
    for (name, is_one) in [(".user.ini", true), ("php.ini", true), ("php5.ini", true), ("php53.ini", true), ("php5.6.ini", true), ("app.ini", false), ("php-old.ini", false), ("php.ini.bak", false)] {
        assert_eq!(is_name(name), is_one, "{name}");
    }
    let guard = Line::Setting { line: 2, key: "auto_prepend_file".into(), value: "/app/a.php".into(), part: Part::Whole };
    assert_eq!(read("; the host\rauto_prepend_file=/app/a.php\rauto_append_file \"b.php\"\rAUTO_PREPEND_FILE = \"b"), [guard, Line::Unread { line: 3, start: Some(When::After) }, Line::Unread { line: 4, start: Some(When::Before) }]);
}

/// A line about the file that runs first is never one of the review alone.
#[test]
fn each_line_about_a_start_file_waits_for_its_answer() {
    let (mut rules, mut waiting, mut review) = (Rules::default(), Waiting::new(), Review::default());
    let text = "auto_prepend_file = /home/shop/a.php\n[PATH=/home/shop/admin]\nauto_prepend_file = \"/home/shop/a b.php\"\nauto_append_file = none\nauto_prepend_file = \"x\n";
    for (path, place) in [(".user.ini", Place::Served), ("admin/.user.ini", Place::Below), ("../php.ini", Place::Above)] {
        take(&mut rules, &mut waiting, &mut review, path, place, text);
    }
    assert!(waiting.is_empty() && review.items.is_empty() && rules.ini.is_empty(), "{waiting:?} {:?}", review.items);
    let found: Vec<(&str, usize, Reach)> = rules.starts.iter().map(|line| (line.path.as_str(), line.line, line.reach)).collect();
    let (site, part) = (Reach::Site, Reach::Part);
    assert_eq!(
        found,
        [
            (".user.ini", 1, site), (".user.ini", 3, part), (".user.ini", 4, part), (".user.ini", 5, site),
            ("admin/.user.ini", 1, part), ("admin/.user.ini", 3, part), ("admin/.user.ini", 4, part), ("admin/.user.ini", 5, part),
            ("../php.ini", 1, site), ("../php.ini", 3, part), ("../php.ini", 4, part), ("../php.ini", 5, site),
        ]
    );
    let values: Vec<&Value> = rules.starts[..4].iter().map(|line| &line.value).collect();
    assert_eq!(values, [&Value::File("/home/shop/a.php".into()), &Value::File("/home/shop/a b.php".into()), &Value::Nothing, &Value::Unread]);
}

#[test]
fn a_file_is_placed_by_the_served_folder() {
    for (path, served, place) in [
        ("php.ini", "", Place::Served),
        ("shop/php.ini", "", Place::Below),
        ("web/.user.ini", "web/", Place::Served),
        ("web/a/.user.ini", "web/", Place::Below),
        ("php.ini", "app/web/", Place::Above),
        ("app/php.ini", "app/web/", Place::Above),
        ("docker/php.ini", "app/web/", Place::Elsewhere),
        ("website/php.ini", "web/", Place::Elsewhere),
    ] {
        assert_eq!(Place::of(path, served), place, "{path} seen from {served:?}");
    }
}

/// What a file says is in the build or in the review, and `.htaccess` wins.
#[test]
fn no_line_goes_without_a_word() {
    let mut rules = Rules::default();
    rules.ini.push(("memory_limit".into(), "64M".into()));
    let (mut waiting, mut review) = (Waiting::new(), Review::default());
    let top = "memory_limit = 128M\npost_max_size = 20M\nPrecision = 14\nextension = mysql.so\nmysqli.default_pw = geheim\nerror_reporting = E_ALL & ~E_NOTICE\nregister_globals = On\nasp_tags = On\nmagic_quotes_gpc = On\nwhat is this\n";
    take(&mut rules, &mut waiting, &mut review, "php.ini", Place::Served, top);
    take(&mut rules, &mut waiting, &mut review, "php5.ini", Place::Served, "post_max_size = 20M\nprecision = 12\n");
    take(&mut rules, &mut waiting, &mut review, "shop/.user.ini", Place::Below, "post_max_size = 1M\nmagic_quotes_gpc = Off\n");
    settle(&mut rules, waiting, &mut review);
    assert_eq!(rules.ini, [("memory_limit".to_string(), "64M".to_string()), ("post_max_size".to_string(), "20M".to_string()), ("Precision".to_string(), "14".to_string())]);
    assert_eq!(rules.quotes.iter().map(|line| (line.path.as_str(), line.line, line.what())).collect::<Vec<_>>(), [("php.ini", 9, "magic_quotes_gpc on"), ("shop/.user.ini", 2, "magic_quotes_gpc off, and the build escapes here too")]);
    let named: Vec<(&str, &str, usize, &str)> = review.items.iter().map(|item| (item.kind, item.path.as_str(), item.line, item.what.as_str())).collect();
    assert_eq!(
        named,
        [
            ("old-settings", "php.ini", 4, "extension"),
            ("old-settings", "php.ini", 5, "mysqli.default_pw"),
            ("old-settings", "php.ini", 6, "error_reporting"),
            ("register-globals", "php.ini", 7, "register_globals"),
            ("script-tag", "php.ini", 8, "asp_tags"),
            ("old-settings", "php.ini", 10, "this line is not read"),
            ("old-settings", "shop/.user.ini", 1, "post_max_size"),
            ("old-settings", "php.ini", 1, "memory_limit, and another file says otherwise"),
            ("old-settings", "php5.ini", 2, "precision, and another file says otherwise"),
        ],
        "a name, and never a value"
    );
}
