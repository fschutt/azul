use super::*;

fn words(text: &str) -> Vec<String> {
    tokens(text)
        .into_iter()
        .map(|token| match token {
            Token::Word { text, quoted: false } => text,
            Token::Word { text, quoted: true } => format!("<{text}>"),
            Token::Mark => "?".to_string(),
            Token::Value => "v".to_string(),
            Token::Dot => ".".to_string(),
            Token::Comma => ",".to_string(),
            Token::Open => "(".to_string(),
            Token::Close => ")".to_string(),
            Token::Other => "!".to_string(),
        })
        .collect()
}

#[test]
fn a_name_in_any_quotes_is_a_name_and_a_letter_outside_ascii_ends_no_word() {
    assert_eq!(words("select `a``b`.\"c\" , [d e]"), ["SELECT", "<A`B>", ".", "<C>", ",", "<D E>"]);
    assert_eq!(words("éselect a\u{a0}b"), ["éSELECT", "A\u{a0}B"]);
    assert_eq!(words("f(?, 10)=x"), ["F", "(", "?", ",", "v", ")", "!", "X"]);
}

#[test]
fn a_text_of_an_app_is_read_without_its_comments_and_strings() {
    assert_eq!(words("/* SELECT */ update t -- from x\n# from y\nset a='it''s \\' from z', b=--1"), ["UPDATE", "T", "SET", "A", "!", "v", ",", "B", "!", "!", "!", "v"]);
    assert_eq!(words("/*!40000 ALTER TABLE t */")[..3], ["ALTER", "TABLE", "T"]);
    assert_eq!(words("/*M!100100 DROP TABLE t */")[..3], ["DROP", "TABLE", "T"]);
    assert_eq!(words("/*M a */ x /*Mxy*/ y"), ["X", "Y"]);
    assert_eq!(words("'never closed"), ["v"]);
    assert_eq!(words("/* never closed"), Vec::<String>::new());
}

#[test]
fn a_number_ends_where_the_database_ends_it() {
    assert_eq!(words("1.5FOR UPDATE"), ["v", "FOR", "UPDATE"]);
    assert_eq!(words("1.0INTO x, 2e5INTO y, 3E-2z"), ["v", "INTO", "X", ",", "v", "INTO", "Y", ",", "v", "Z"]);
    assert_eq!(words("1abc t.5x 5 5.5 5."), ["1ABC", "T", ".", "5X", "v", "v", "v"]);
}

#[test]
fn the_verb_is_the_one_of_the_statement_and_not_of_its_named_queries() {
    for (text, expected) in [
        ("SELECT ?", "SELECT"),
        ("((SELECT a FROM t)) UNION (SELECT ?)", "SELECT"),
        ("WITH a AS (SELECT ?) UPDATE t SET x = ?", "UPDATE"),
        ("WITH RECURSIVE a (x, y) AS (SELECT ?), b AS MATERIALIZED (SELECT ?) DELETE FROM t", "DELETE"),
        ("WITH a AS (SELECT ?)", ""),
        ("WITH a AS (SELECT ?) `SELECT`", ""),
        ("`SELECT` a", ""),
        ("", ""),
    ] {
        assert_eq!(verb(&tokens(text)), expected, "{text}");
    }
}

#[test]
fn a_count_of_rows_is_told_from_every_other_value() {
    assert_eq!(counts_of_rows("SELECT a FROM t WHERE b = ? ORDER BY 2 LIMIT ?, ?"), [false, true, true]);
    assert_eq!(counts_of_rows("SELECT a FROM t LIMIT ? OFFSET ?"), [true, true]);
    assert_eq!(counts_of_rows("SELECT (SELECT a FROM t LIMIT ?), ?, `limit` FROM t WHERE `limit` = ?"), [true, false, false]);
    assert_eq!(counts_of_rows("SELECT a FROM t LIMIT 5 OFFSET ?"), [true]);
    assert_eq!(counts_of_rows("SELECT a FROM t FETCH FIRST ? ROWS ONLY"), [true]);
}

/// The places are those of the text, and every byte between two of them is white space or a comment.
#[test]
fn a_token_knows_its_place_and_a_session_reads_its_own_way() {
    let mysql = Rules { backslash: true, double_is_text: true, brackets: false, tidb_comments: false };
    let read = |text: &str, rules: Rules| placed(text, rules).into_iter().map(|(_, place)| text[place].to_string()).collect::<Vec<_>>();
    let text = "SELECT `a``b`,'it''s \\' é', \"x\\\"y\" /* c */ FROM[t] WHERE ä>=1.5e3 -- end";
    assert_eq!(read(text, mysql), ["SELECT", "`a``b`", ",", "'it''s \\' é'", ",", "\"x\\\"y\"", "FROM", "[", "t", "]", "WHERE", "ä", ">", "=", "1.5e3"]);
    // The same text without backslashes that escape: the string ends sooner.
    assert_eq!(read("'a\\' b", Rules { backslash: false, ..mysql }), ["'a\\'", "b"]);
    assert_eq!(read("\"a\\\" b", Rules { double_is_text: false, ..mysql }), ["\"a\\\"", "b"]);
    assert_eq!(read("a--1 'open", mysql), ["a", "-", "-", "1", "'open"]);
    let tidb = Rules { tidb_comments: true, ..mysql };
    for (text, in_mysql, in_tidb) in [("/*T! DROP */", 0, 3), ("/*T![auto_rand] DROP */", 0, 3), ("/*T DROP */", 0, 0), ("/*T![", 0, 0), ("/*!80000 DROP */", 3, 3)] {
        assert_eq!((read(text, mysql).len(), read(text, tidb).len()), (in_mysql, in_tidb), "{text}");
    }
}
