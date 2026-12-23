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
            Line::Unread { line: 8 },
            Line::Unread { line: 9 },
            Line::Unread { line: 10 },
            set(12, "precision", "14", Part::Section),
            set(14, "precision", "12", Part::Whole),
        ]
    );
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
    let top = "memory_limit = 128M\npost_max_size = 20M\nPrecision = 14\nextension = mysql.so\nmysqli.default_pw = geheim\nerror_reporting = E_ALL & ~E_NOTICE\nregister_globals = On\nsafe_mode = On\nmagic_quotes_gpc = On\nwhat is this\n";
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
            ("old-settings", "php.ini", 10, "this line is not read"),
            ("old-settings", "shop/.user.ini", 1, "post_max_size"),
            ("old-settings", "php.ini", 1, "memory_limit, and another file says otherwise"),
            ("old-settings", "php5.ini", 2, "precision, and another file says otherwise"),
        ],
        "a name, and never a value"
    );
}
