use super::*;

fn line(path: &str, value: Value, reach: Reach) -> Line {
    Line { path: path.to_string(), line: 3, when: When::Before, value, reach }
}

fn file(name: &str) -> Value {
    Value::File(name.to_string())
}

/// What a site in `app/` with the served folder `app/web/` makes of the lines.
fn of(lines: &[Line]) -> Result<Option<String>, Refusal> {
    let files = ["app/web/index.php", "app/web/login.php", "app/web/auth.php", "app/web/admin/auth.php", "app/web/members/auth.php", "app/lib/start.php", "app/web/a b.php", "start.php"];
    settle(lines, When::Before, &Site { has: &|path| files.contains(&path), app: "app/", served: "app/web/" })
}

#[test]
fn only_the_place_of_a_file_in_the_build_is_taken() {
    let one = |name: &str| of(&[line(".htaccess", file(name), Reach::Site)]);
    assert_eq!(one("/app/lib/start.php"), Ok(Some("/app/lib/start.php".to_string())));
    assert_eq!(one("/app/web/auth.php"), Ok(Some("/app/web/auth.php".to_string())));
    for (name, guess) in [
        // The guard of the old machine lay outside the site, and the site has a page of the same name.
        ("/home/shop/private/login.php", Some("web/login.php")),
        ("/home/shop/htdocs/admin/auth.php", Some("web/admin/auth.php")),
        ("/var/www/lib/start.php", Some("lib/start.php")),
        ("C:\\inetpub\\web\\auth.php", Some("web/auth.php")),
        ("../auth.php", Some("web/auth.php")),
        ("auth.php", Some("web/auth.php")),
        ("/app/auth.php", Some("web/auth.php")),
        ("/app/web/../web/auth.php", Some("web/auth.php")),
        ("/app//web/auth.php", Some("web/auth.php")),
        ("/app/web/a b.php", None),
        ("/app/web/gone.php", None),
        ("${HOME}/guard.php", None),
        ("/", None),
    ] {
        let refused = one(name).expect_err(name);
        assert_eq!(refused.code, "pkg-start-file");
        assert!(refused.text.starts_with(&format!(".htaccess:3: auto_prepend_file is {name}, ")), "{}", refused.text);
        match guess {
            Some(inside) => assert_eq!(refused.fix, format!("if app/{inside} is that file, write /app/{inside} {COPY}; if not, put the right one into the repository first")),
            None => assert!(refused.fix.starts_with("put the file into the repository"), "{name}: {}", refused.fix),
        }
    }
}

#[test]
fn two_files_or_one_for_a_part_of_the_site_are_named_and_refused() {
    let whole = || line(".htaccess", file("/app/web/auth.php"), Reach::Site);
    let part = |path: &str, value: Value| line(path, value, Reach::Part);
    for (lines, named) in [
        (vec![part("admin/.htaccess", file("/app/web/admin/auth.php"))], vec!["admin/.htaccess:3 says /app/web/admin/auth.php, for a part of the site"]),
        (vec![part("admin/.htaccess", file("/x/admin/auth.php")), part("members/.user.ini", file("/x/members/auth.php"))], vec!["admin/.htaccess:3 says /x/admin/auth.php", "members/.user.ini:3 says /x/members/auth.php"]),
        (vec![whole(), part("blog/.htaccess", file("/app/web/auth.php"))], vec![".htaccess:3 says /app/web/auth.php; ", "blog/.htaccess:3 says"]),
        (vec![whole(), part("open/.htaccess", Value::Nothing)], vec![".htaccess:3 says /app/web/auth.php; ", "open/.htaccess:3 says none, for a part"]),
        (vec![whole(), line(".user.ini", file("/app/lib/start.php"), Reach::Site)], vec![".htaccess:3 says /app/web/auth.php; ", ".user.ini:3 says /app/lib/start.php"]),
        (vec![whole(), line(".user.ini", Value::Nothing, Reach::Site)], vec![".user.ini:3 says none"]),
        (vec![whole(), line("php.ini", Value::Unread, Reach::Site)], vec!["php.ini:3 says something that cannot be read"]),
    ] {
        let refused = of(&lines).expect_err("one for all its scripts is not what the old server did");
        assert!(refused.code == "pkg-start-file" && refused.text.starts_with("auto_prepend_file is not one file for the whole site"), "{refused:?}");
        assert!(named.iter().all(|words| refused.text.contains(words)), "{named:?}: {}", refused.text);
    }
}

#[test]
fn the_same_file_twice_is_one_and_none_is_none() {
    let whole = |path: &str| line(path, file("/app/web/auth.php"), Reach::Site);
    assert_eq!(of(&[whole(".htaccess"), whole(".user.ini")]), Ok(Some("/app/web/auth.php".to_string())));
    assert_eq!(of(&[]), Ok(None));
    assert_eq!(of(&[line(".htaccess", Value::Nothing, Reach::Site), line("a/.htaccess", Value::Nothing, Reach::Part)]), Ok(None));
    // The file after the scripts is asked for by itself.
    assert_eq!(of(&[Line { when: When::After, ..whole(".htaccess") }]), Ok(None));
    let unread = of(&[line("php.ini", Value::Unread, Reach::Site)]).unwrap_err();
    assert_eq!(unread.text, "php.ini:3 says something of auto_prepend_file that cannot be read");
    let odd = of(&[line(".htaccess", file("/x/\u{1b}[2Jy.php"), Reach::Site)]).unwrap_err();
    assert!(!odd.text.contains('\u{1b}'), "{odd:?}");
}
