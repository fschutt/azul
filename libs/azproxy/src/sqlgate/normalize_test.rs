use super::*;

fn norm(text: &str) -> Normalized {
    normalize(text, Dialect::default(), Limits::default()).unwrap_or_else(|why| panic!("{text}: {why}"))
}

fn refused(text: &str) -> Refusal {
    normalize(text, Dialect::default(), Limits::default()).expect_err(text)
}

fn bytes(text: &str) -> Slot {
    Slot::One(Value::Bytes(text.as_bytes().to_vec()))
}

#[test]
fn values_become_placeholders_and_are_returned_in_order() {
    let n = norm("SELECT id FROM users WHERE email = 'a@b.c' AND age > 30 AND score < 1.5");
    assert_eq!(n.template, "SELECT id FROM users WHERE email = ? AND age > ? AND score < ?");
    assert_eq!(n.slots, vec![bytes("a@b.c"), Slot::One(Value::Int(30)), Slot::One(Value::Number("1.5".to_string()))]);
}

#[test]
fn a_prepared_statement_keeps_its_placeholders_without_values() {
    let n = norm("SELECT * FROM users WHERE email = ?");
    assert_eq!(n.template, "SELECT * FROM users WHERE email = ?");
    assert_eq!(n.slots, vec![Slot::Param]);
}

#[test]
fn the_emulated_and_the_real_prepare_of_one_call_have_one_template() {
    assert_eq!(norm("SELECT id FROM users WHERE email = 'x'").template, norm("SELECT id FROM users WHERE email = ?").template);
}

#[test]
fn spaces_fold_to_one_and_are_kept_only_where_the_text_had_them() {
    assert_eq!(norm("SELECT\n\t  id   FROM users").template, "SELECT id FROM users");
    assert_eq!(norm("SELECT COUNT(user_id) FROM t").template, "SELECT COUNT(user_id) FROM t");
    assert_ne!(norm("SELECT COUNT(user_id) FROM t").template, norm("SELECT COUNT (user_id) FROM t").template, "MySQL reads a space before ( differently");
    assert_eq!(norm("  SELECT 1;  ").template, "SELECT ?");
}

#[test]
fn comments_are_spaces() {
    assert_eq!(norm("SELECT /* note */ id -- tail\nFROM t # end").template, "SELECT id FROM t");
    assert_eq!(norm("SELECT a--1\nFROM t").template, "SELECT a--? FROM t", "-- without a space after it is two minus signs");
}

#[test]
fn executable_comments_variables_and_second_statements_are_refused() {
    assert_eq!(refused("SELECT /*! SLEEP(5) */ 1"), Refusal::ExecutableComment);
    assert_eq!(refused("SELECT /*+ BKA(t) */ 1"), Refusal::ExecutableComment);
    assert_eq!(refused("SELECT @x := 1"), Refusal::Variable);
    assert_eq!(refused("SELECT @@version"), Refusal::Variable);
    assert_eq!(refused("SELECT 1; DROP TABLE users"), Refusal::MultiStatement);
}

#[test]
fn a_trailing_semicolon_with_a_comment_after_it_is_one_statement() {
    assert_eq!(norm("SELECT 1; -- only a comment\n").template, "SELECT ?");
}

#[test]
fn quotes_inside_strings_do_not_end_them() {
    let n = norm(r"SELECT * FROM t WHERE a = 'it''s' AND b = 'x\'y' AND c = 'OR 1=1 -- '");
    assert_eq!(n.template, "SELECT * FROM t WHERE a = ? AND b = ? AND c = ?");
    assert_eq!(n.slots, vec![bytes("it's"), bytes("x'y"), bytes("OR 1=1 -- ")]);
}

#[test]
fn an_injection_through_a_backslash_is_a_value_or_a_denial_never_more_sql() {
    // With backslash escapes on (MySQL default) this is one string; with them off it ends early and the rest is SQL text,
    // which gives another template (not approved), so the gate denies.
    let on = norm(r"SELECT * FROM users WHERE name = 'a\' OR 1=1 -- '");
    assert_eq!(on.template, "SELECT * FROM users WHERE name = ?");
    let off = normalize(r"SELECT * FROM users WHERE name = 'a\' OR 1=1 -- '", Dialect { backslash_escapes: false, ansi_quotes: false }, Limits::default());
    match off {
        Ok(n) => assert_ne!(n.template, on.template),
        Err(_) => {}
    }
}

#[test]
fn double_quotes_are_strings_unless_the_dialect_says_ansi_quotes() {
    assert_eq!(norm("SELECT \"a\"").template, "SELECT ?");
    let ansi = normalize("SELECT \"a\" FROM t", Dialect { backslash_escapes: true, ansi_quotes: true }, Limits::default()).unwrap();
    assert_eq!(ansi.template, "SELECT \"a\" FROM t");
    assert!(ansi.slots.is_empty());
}

#[test]
fn backtick_names_are_kept_and_numbers_after_names_are_not_values() {
    let n = norm("SELECT `order`, t1.x FROM `my table` t1");
    assert_eq!(n.template, "SELECT `order`, t1.x FROM `my table` t1");
    assert!(n.slots.is_empty());
}

#[test]
fn hex_literals_are_bytes_and_bit_literals_and_introducers_are_refused() {
    assert_eq!(norm("SELECT X'0aFF', 0x41").slots, vec![Slot::One(Value::Bytes(vec![0x0a, 0xff])), Slot::One(Value::Bytes(vec![0x41]))]);
    assert_eq!(refused("SELECT b'0101'").code(), "AZ_DENIED_TOKENIZE");
    assert_eq!(refused("SELECT 0b01").code(), "AZ_DENIED_TOKENIZE");
    assert_eq!(refused("SELECT _utf8mb4'x'").code(), "AZ_DENIED_TOKENIZE");
}

#[test]
fn in_lists_of_any_length_fold_to_one_template() {
    let three = norm("SELECT * FROM maps WHERE order_id IN (1, 2, 3)");
    let one = norm("SELECT * FROM maps WHERE order_id IN (7)");
    assert_eq!(three.template, "SELECT * FROM maps WHERE order_id IN (?+)");
    assert_eq!(three.template, one.template);
    assert_eq!(three.slots, vec![Slot::List(vec![Value::Int(1), Value::Int(2), Value::Int(3)])]);
    // A list of client placeholders or with an expression stays as it is.
    assert_eq!(norm("SELECT * FROM t WHERE a IN (?, ?)").template, "SELECT * FROM t WHERE a IN (?, ?)");
    assert_eq!(norm("SELECT * FROM t WHERE a IN (1, b)").template, "SELECT * FROM t WHERE a IN (?, b)");
}

#[test]
fn a_list_over_its_cap_is_refused() {
    let list: Vec<String> = (0..300).map(|n| n.to_string()).collect();
    let text = format!("SELECT * FROM t WHERE a IN ({})", list.join(","));
    assert_eq!(refused(&text), Refusal::ListTooLong { len: 300, max: 256 });
}

#[test]
fn positions_and_type_sizes_stay_in_the_text() {
    let n = norm("SELECT a, b FROM t WHERE c = 5 ORDER BY 2 DESC, 1 LIMIT 10");
    assert_eq!(n.template, "SELECT a, b FROM t WHERE c = ? ORDER BY 2 DESC, 1 LIMIT ?");
    assert_eq!(n.slots, vec![Slot::One(Value::Int(5)), Slot::One(Value::Int(10))]);
    let cast = norm("SELECT CAST(x AS CHAR(10)), CAST(y AS DECIMAL(10,2)) FROM t WHERE z = 3");
    assert_eq!(cast.template, "SELECT CAST(x AS CHAR(10)), CAST(y AS DECIMAL(10,2)) FROM t WHERE z = ?");
    assert_eq!(norm("SELECT a FROM t GROUP BY 1 HAVING COUNT(*) > 2").template, "SELECT a FROM t GROUP BY 1 HAVING COUNT(*) > ?");
}

#[test]
fn negative_numbers_keep_their_sign_in_the_text() {
    assert_eq!(norm("SELECT * FROM t WHERE a = -1").template, "SELECT * FROM t WHERE a = -?");
}

#[test]
fn numbers_above_64_bits_and_exponents_are_kept_as_written() {
    assert_eq!(norm("SELECT 99999999999999999999, 1e5").slots, vec![Slot::One(Value::Number("99999999999999999999".to_string())), Slot::One(Value::Number("1e5".to_string()))]);
}

#[test]
fn unclosed_strings_names_and_comments_are_refused() {
    assert_eq!(refused("SELECT 'abc"), Refusal::Unterminated("string"));
    assert_eq!(refused("SELECT `abc"), Refusal::Unterminated("quoted name"));
    assert_eq!(refused("SELECT /* abc"), Refusal::Unterminated("comment"));
    assert_eq!(refused("   "), Refusal::Empty);
}

#[test]
fn a_one_byte_change_gives_another_template() {
    let base = norm("SELECT id FROM users WHERE email = ?").template;
    for same in ["SELECT id FROM users WHERE email = ? ", "SELECT id  FROM users\nWHERE email = ?"] {
        assert_eq!(norm(same).template, base, "{same}: spaces fold");
    }
    for other in ["select id FROM users WHERE email = ?", "SELECT id FROM users WHERE email= ?", "SELECT id FROM users WHERE email = ? OR 1"] {
        assert_ne!(norm(other).template, base, "{other}");
    }
}

#[test]
fn every_cap_holds_and_is_capped_at_its_hard_limit() {
    let long = "x".repeat(DEFAULT_LIMITS.max_text + 1);
    assert_eq!(refused(&long), Refusal::TooLong { len: DEFAULT_LIMITS.max_text + 1, max: DEFAULT_LIMITS.max_text });
    let many = "a ".repeat(5000);
    assert_eq!(refused(&many), Refusal::TooManyTokens { max: 4096 });
    let wide = Limits { max_text: usize::MAX, max_tokens: 0, max_list: usize::MAX }.capped();
    assert_eq!(wide, Limits { max_text: HARD_LIMITS.max_text, max_tokens: 1, max_list: HARD_LIMITS.max_list });
}

#[test]
fn hostile_bytes_never_panic() {
    let samples: [&[u8]; 8] = [b"'", b"\\", b"`", b"/*", b"/*!", b"X'1", b"0x", b"\xff\xfe'\\"];
    for sample in samples {
        let text = String::from_utf8_lossy(sample);
        let _ = normalize(&text, Dialect::default(), Limits::default());
        let _ = normalize(&text, Dialect { backslash_escapes: false, ansi_quotes: true }, Limits::default());
    }
    // A pseudo-random walk over the bytes that matter to the lexer.
    let alphabet = b"'\"`\\/*!+-#;?()@,.0123456789xXbBnN_ aZ\n";
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    for _ in 0..2000 {
        let mut text = Vec::new();
        for _ in 0..24 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            text.push(alphabet[(state % alphabet.len() as u64) as usize]);
        }
        let _ = normalize(&String::from_utf8_lossy(&text), Dialect::default(), Limits::default());
    }
}
