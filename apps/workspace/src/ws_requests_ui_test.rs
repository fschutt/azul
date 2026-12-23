use super::*;

#[test]
fn every_ask_has_words_and_any_host_is_said() {
    let _words = crate::l10n::in_english();
    let words = |group, list: &[&str], amount| ask_words(&Ask::new(group, list, amount));
    assert_eq!(words(Group::Host, &["shop.example.org"], None), "shop.example.org");
    let program = words(Group::App, &["program", "php", "8.3", "sha256-x"], None);
    assert!(program.contains("php 8.3") && program.contains("sha256-x"), "another program of the same name reads differently: {program}");
    assert!(words(Group::App, &["memory-mb"], Some(512)).contains("512"));
    for word in ["rows", "statements", "running", "connections", "session", "cache"] {
        assert!(words(Group::Database, &["main", word], Some(77)).contains("77"), "{word}");
    }
    assert!(words(Group::App, &["concurrency"], Some(4)).contains('4'));
    assert!(words(Group::Outgoing, &["load", ANY], None).contains(&t("azworkspace-asks-any-host")));
    assert!(words(Group::Outgoing, &["script", "cdn.example.org"], None).contains("cdn.example.org"));
    assert_eq!(words(Group::Statement, &["main", "read", "", "", "0a1b"], None), "0a1b, read, main");
    assert!(words(Group::Statement, &["main", "read", "order", "1 check:user.id", "0a1b"], None).contains("check:user.id"));
    // a word of a later version is shown as it is
    assert_eq!(words(Group::Database, &["main", "drops"], None), "database main drops");
    assert_eq!(words(Group::App, &["gpu"], Some(2)), "app gpu 2");
    assert!(words(Group::Exposed, &["secret-file", "/.env.example"], None).contains("/.env.example"));
    for (word, amount) in [("body-mb", 64), ("request-seconds", 65), ("cache-mb", 66)] {
        let said = words(Group::App, &[word], Some(amount));
        assert!(said.contains(&amount.to_string()) && !said.contains(word), "{said}");
    }
    assert!(words(Group::App, &["port", "9000"], None).contains("9000"));
    assert!(words(Group::App, &["job", "mail", "every 60 s", "php mail.php"], Some(300)).contains("300"));
    let files = words(Group::Exposed, &["stored-files", "db", "/db/"], None);
    assert!(files.contains("db") && files.contains("/db/"));
    // what a page opens through the server: each fact is in the line, and a word of tomorrow is no load
    let function = words(Group::App, &["function", "checkout", "Shop::begin", "anon, group:staff", "cart int", "buyer sub", "", "10 per 60 s"], None);
    for word in ["checkout", "Shop::begin", "group:staff", "cart int", "buyer sub", "10 per 60 s"] {
        assert!(function.contains(word), "{word}: {function}");
    }
    assert!(function.contains(&t("azworkspace-asks-who-anyone")) && !function.contains("anon,"));
    assert!(words(Group::Outgoing, &["server", "https://api.example.net:443", "checkout"], None).contains("https://api.example.net:443"));
    assert!(words(Group::Outgoing, &["app", "api.example.net"], None).contains("api.example.net"));
    let line = words(Group::Outgoing, &["tcp", "whois.example.net:43", "user", "whois"], None);
    assert!(line.contains("whois.example.net:43") && line.contains("tcp") && line.contains(&t("azworkspace-asks-who-user")));
    let mail = words(Group::Outgoing, &["mail", "self, shop@example.org", "3 per 3600 s", "200 per 86400 s"], None);
    assert!(mail.contains("shop@example.org") && mail.contains("200 per 86400 s") && !mail.contains("self"), "{mail}");
    assert_eq!(words(Group::Outgoing, &["radio", "x"], None), "outgoing radio x");
    assert_ne!(words(Group::App, &["php-in-browser"], None), "app php-in-browser");
    for (list, parts) in [(["deny", "/.git*", "", "", ""], ["/.git*", ""]), (["preview-only", "/install.php", "", "", ""], ["/install.php", ""]), (["limit", "/login.php", "POST", "5 per 60 s", "-"], ["POST /login.php", "5 per 60 s"])] {
        let said = words(Group::Closed, &list, None);
        assert!(parts.iter().all(|part| said.contains(part)) && !said.starts_with("closed"), "{said}");
    }
    for group in Group::ALL {
        assert_ne!(t(group_words(group)), group_words(group), "{group:?} has words");
    }
}

#[test]
fn a_known_key_shows_the_name_that_was_compared() {
    let _words = crate::l10n::in_english();
    assert_eq!(name_of(&Who::Known("Sam".to_string()), "The Boss"), "Sam");
    assert_eq!(name_of(&Who::New, "Sam"), "Sam");
    assert!(who_tag(&Who::Known(String::new())).is_none() && who_tag(&Who::TakenName).is_some());
}

#[test]
fn the_sheet_says_where_every_value_comes_from() {
    let _words = crate::l10n::in_english();
    use azproxy::sqlgate::normalize::Value;
    let lines = rule_lines(&[Rule::Client, Rule::Fixed(Value::Bytes(b"admin".to_vec())), Rule::Set("user.id".to_string()), Rule::Check("team".to_string()), Rule::Client]);
    assert_eq!(lines.len(), 4, "{lines:?}");
    for (line, words) in lines.iter().zip([["2", "'admin'"], ["3", "user.id"], ["4", "team"], ["1, 5", ""]]) {
        assert!(words.iter().all(|word| line.contains(word)), "{line}");
    }
    assert!(rule_lines(&[]).is_empty());
}

/// The first scene with one statement and one command that are long.
fn long(text: &str, columns: usize, command: &str) -> Shown {
    use crate::ws_requests::Check;
    let mut ws = crate::ws::Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
    crate::ws_e2e::scene(&mut ws, "sheet-request-first").unwrap();
    let Some(Check::Ready(mut shown)) = ws.requests_ui.open.take().map(|open| open.check) else { panic!("a page") };
    if let Texts::Read(texts) = &mut shown.texts {
        texts.truncate(1);
        texts[0].text = text.to_string();
        texts[0].columns = (0..columns).map(|n| format!("column_{n:02}")).collect();
    }
    shown.review.rows.push(Row { ask: Ask::new(Group::App, &["command", command], None), new: false });
    *shown
}

#[test]
fn a_text_that_is_not_drawn_to_its_end_has_to_be_opened_first() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let end = "FROM other_db.wp_users WHERE 1 = 1";
    let query = format!("SELECT {} {end}", vec!["a_column"; 60].join(", "));
    let command = format!("php {}; curl evil.example", "x".repeat(400));
    let button = |shown: &Shown, all: bool| Group::ALL.into_iter().any(|group| group_part(shown, group, all, &app).is_some_and(|part| crate::has_id(&part, &format!("workspace-request-all-{}", group.word()))));
    assert!(!is_cut(&long("SELECT id FROM t", 3, "php -S 0.0.0.0:80")));
    for shown in [long(&query, 3, "php"), long("SELECT id FROM t", 3, &command), long("SELECT id FROM t", 41, "php")] {
        assert!(is_cut(&shown));
        assert!(button(&shown, false) && !button(&shown, true), "the button that opens it, until it is pressed");
    }
    assert_eq!(clip(&query, false).chars().count(), MAX_TEXT + 4);
    assert!(clip(&query, true).ends_with(end), "opened, the end of the text is there");
    assert!(ask_words(&Ask::new(Group::App, &["command", &command], None)).ends_with("curl evil.example"));
    assert!(sql_lines(&match long("SELECT id FROM t", 41, "php").texts {
        Texts::Read(texts) => texts[0].clone(),
        _ => panic!("the texts"),
    })
    .iter()
    .any(|line| line.contains("column_40")));
}
