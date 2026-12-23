use super::*;

fn missing() -> Fault {
    Fault::Database { code: 1146, state: "42S02".to_string() }
}

/// The lines after one question with one fault.
fn said(way: Way, question: &str, fault: Fault) -> Vec<String> {
    let troubles = Troubles::default();
    troubles.note(way, question.as_bytes(), fault);
    troubles.news(Instant::now())
}

#[test]
fn a_line_names_the_question_the_error_and_the_way() {
    let lines = said(Way::Everybody, "SELECT option_value FROM `wp_options` WHERE option_name = 'siteurl' LIMIT 1", missing());
    assert_eq!(lines, ["a question of the app failed for a page for everybody: the database says error 1146 (42S02): SELECT option_value FROM `wp_options` WHERE option_name = ? LIMIT ?"]);
    let lines = said(Way::Person, "SELECT 1", Fault::from(&RelayError::Timeout("10.0.0.7 is silent".to_string())));
    assert_eq!(lines, ["a question of the app failed for the page of a person who may be signed in: no answer of the database (AZ_BACKEND_TIMEOUT): SELECT ?"]);
}

#[test]
fn no_value_of_a_question_is_in_a_line() {
    let secret = "anna@example.org";
    for question in [
        format!("INSERT INTO wp_users (user_email, n) VALUES ('{secret}', -17.5e3)"),
        format!("SELECT * FROM a WHERE b = \"{secret}\" -- {secret}"),
        format!("SELECT * FROM a /* {secret} */ WHERE b = 'it''s {secret}' AND c = 'x\\' {secret}'"),
        format!("SELECT * FROM a WHERE b = 'never closed {secret}"),
        "SELECT * FROM a WHERE b = 0x616e6e61 OR b = x'616e6e61' OR b = 616".to_string(),
    ] {
        let lines = said(Way::App, &question, missing()).join("\n");
        assert!(["anna", "example", "616", "17"].iter().all(|value| !lines.contains(value)), "{question} gave {lines}");
        assert!(lines.contains("SELECT") || lines.contains("INSERT INTO wp_users"), "{lines}");
    }
}

#[test]
fn a_value_that_broke_the_question_is_not_read_as_words() {
    let broken = Fault::Database { code: 1064, state: "42000".to_string() };
    let lines = said(Way::App, "SELECT * FROM a WHERE name = 'Miles O'Brien from Cork' AND b = 2", broken);
    assert_eq!(lines, ["a question of the app failed at its own connection: the database says error 1064 (42000): SELECT * FROM a WHERE name = ? ..."]);
}

#[test]
fn the_same_trouble_is_said_once_in_ten_minutes_with_its_number() {
    let (troubles, start) = (Troubles::default(), Instant::now());
    let fails = |times: usize| (0..times).for_each(|n| troubles.note(Way::Everybody, format!("SELECT a FROM b WHERE c = {n}").as_bytes(), Fault::Away));
    fails(1);
    assert_eq!(troubles.news(start).len(), 1);
    fails(40);
    assert_eq!(troubles.news(start + Duration::from_secs(300)), Vec::<String>::new());
    assert_eq!(troubles.news(start + SAY_AGAIN), ["a question of the app failed for a page for everybody, 40 times: the database counts as gone, and no answer is kept: SELECT a FROM b WHERE c = ?"]);
    assert_eq!(troubles.news(start + SAY_AGAIN * 3), Vec::<String>::new(), "it is over");
    assert!(troubles.held.lock().unwrap().kinds.is_empty(), "and forgotten");
}

#[test]
fn many_kinds_are_counted_and_not_held() {
    let (troubles, start) = (Troubles::default(), Instant::now());
    (0..MOST_KINDS + 7).for_each(|n| troubles.note(Way::App, format!("SELECT a FROM t{}x", "y".repeat(n)).as_bytes(), missing()));
    let lines = troubles.news(start);
    assert_eq!((lines.len(), lines.last().map(String::as_str)), (MOST_KINDS + 1, Some("other questions of the app that failed: 7")));
    let long = said(Way::App, &format!("SELECT {} FROM a", "column_name, ".repeat(2_000)), missing()).join("");
    assert!(long.ends_with(" ...") && long.len() < 600, "{} letters", long.len());
}

#[test]
fn an_installer_that_looks_for_its_tables_is_no_trouble() {
    assert_eq!(said(Way::App, "DESCRIBE wp_posts;", missing()), Vec::<String>::new());
    assert_eq!(said(Way::App, "SHOW FULL COLUMNS FROM `wp_posts`", missing()), Vec::<String>::new());
    assert_eq!(said(Way::App, "DESCRIBE wp_posts;", Fault::Cut).len(), 1);
    assert_eq!(said(Way::App, "SELECT 1 FROM wp_posts", missing()).len(), 1);
}

#[test]
fn an_error_of_the_database_is_read_without_its_sentence() {
    let packet = super::super::front::error_packet(1062, "23000", "Duplicate entry 'anna@example.org' for key 'mail'");
    assert_eq!(Fault::in_packet(&packet), Some(Fault::Database { code: 1062, state: "23000".to_string() }));
    assert_eq!(Fault::in_packet(&[0xFF, 0x28, 0x04]), Some(Fault::Database { code: 1064, state: String::new() }));
    for other in [&[][..], &[0xFF], &[0xFF, 1], &[0, 0, 0, 2, 0, 0, 0], &[0xFE, 0, 0, 2, 0]] {
        assert_eq!(Fault::in_packet(other), None);
    }
}
