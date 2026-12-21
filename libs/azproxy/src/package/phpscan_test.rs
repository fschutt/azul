use super::*;

fn sites_of(text: &str) -> Vec<Site> {
    let lexed = lex(text.as_bytes(), true);
    sites(text.as_bytes(), &lexed)
}

#[test]
fn the_lexer_knows_html_php_strings_comments_and_short_tags() {
    let text = "<html><?php echo 'a\\'b'; // c ?>\n<p><? $x = \"n\\x41\\101\\n\"; # ?> d\n<?= $y ?><?xml version=\"1.0\"?>";
    let lexed = lex(text.as_bytes(), true);
    let kinds: Vec<&Tok> = lexed.tokens.iter().map(|token| &token.tok).collect();
    assert_eq!(
        kinds,
        [
            &Tok::Open,
            &Tok::Ident("echo".into()),
            &Tok::Str(Some("a'b".into())),
            &Tok::Op(";"),
            &Tok::Close,
            &Tok::Open,
            &Tok::Var("x".into()),
            &Tok::Op("="),
            &Tok::Str(Some("nAA\n".into())),
            &Tok::Op(";"),
            &Tok::Close,
            &Tok::Open,
            &Tok::Var("y".into()),
            &Tok::Close,
        ]
    );
    assert_eq!(lexed.short_tags, [2]);
    assert_eq!(lexed.tokens[6].line, 2);
    assert!(lex(b"<? echo 1; ?>", false).tokens.is_empty(), "without short tags <? is text");
}

#[test]
fn interpolation_heredoc_and_nowdoc() {
    let lexed = lex(b"<?php $a = \"x $b\"; $c = \"{$d}\"; $e = \"\\$f\"; $g = <<<SQL\n  SELECT 1\n  SQL;\n$h = <<<'N'\n$i\nN;\n$j = <<<\"Q\"\n$k\nQ;\n", false);
    let strings: Vec<&Option<String>> = lexed
        .tokens
        .iter()
        .filter_map(|token| match &token.tok {
            Tok::Str(value) => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(strings, [&None, &None, &Some("$f".to_string()), &Some("  SELECT 1".to_string()), &Some("$i".to_string()), &None]);
    let last = lexed.tokens.last().unwrap();
    assert_eq!((&last.tok, last.line), (&Tok::Op(";"), 9));
}

#[test]
fn literal_sites_and_variables_given_one_string() {
    let found = sites_of(
        "<?php\nclass User {\n  public function verify($email) {\n    $r = $this->db->query('SELECT * FROM users WHERE email = ?', array($email));\n    $sql = \"SELECT id FROM maps\n WHERE hash = ?\";\n    $res = $this->db->query($sql, array($h));\n  }\n}\n",
    );
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].line, 4);
    assert_eq!(found[0].call, "->query");
    assert!(matches!(found[0].class, Class::Literal { .. }));
    assert_eq!(found[0].sql.as_deref(), Some("SELECT * FROM users WHERE email = ?"));
    assert!(matches!(&found[1].class, Class::VarLiteral { var, .. } if var == "sql"));
    assert_eq!(found[1].sql.as_deref(), Some("SELECT id FROM maps\n WHERE hash = ?"));
}

#[test]
fn the_db_layer_itself_and_a_builder_are_told_apart() {
    let found = sites_of(
        "<?php\nclass DB {\n public function query($sql, $params = array()) {\n  $this->_query = $this->_pdo->prepare($sql);\n }\n public function create($f) { return $this->db->insert('users', $f); }\n}\n",
    );
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].class, Class::PassThrough { var: "sql".into() });
    assert_eq!(found[1].class, Class::Builder);
    assert_eq!(found[1].call, "->insert");
}

#[test]
fn a_concatenation_is_reported_with_an_offered_rewrite() {
    let found = sites_of("<?php\n$r = $db->query(\"SELECT * FROM users WHERE name = '\" . $name . \"' AND id = \" . (int)$id);\n");
    let Class::Dynamic { offer: Some(offer), .. } = &found[0].class else { panic!("{found:?}") };
    assert_eq!(offer.text, "SELECT * FROM users WHERE name = ? AND id = ?");
    assert_eq!(offer.params, ["$name", "(int)$id"]);
    assert!(offer.names.is_empty());
    let found = sites_of("<?php\nfunction t() {\n $q = \"SELECT s FROM \".$this->table.\" INNER JOIN p ON p.n = \".$this->table.\".page_id WHERE p.r = ?\";\n $x = $this->db->query($q, array($f));\n}\n");
    let Class::Dynamic { offer: Some(offer), .. } = &found[0].class else { panic!("{found:?}") };
    assert_eq!(offer.text, "SELECT s FROM {$this->table} INNER JOIN p ON p.n = {$this->table}.page_id WHERE p.r = ?");
    assert_eq!(offer.names.len(), 2);
    let found = sites_of("<?php\n$r = mysqli_query($link, \"SELECT * FROM t WHERE a = '$a' AND b = {$o->b}\");\n");
    let Class::Dynamic { offer: Some(offer), .. } = &found[0].class else { panic!("{found:?}") };
    assert_eq!(offer.text, "SELECT * FROM t WHERE a = ? AND b = ?");
    assert_eq!(offer.params, ["$a", "$o->b"]);
    assert_eq!(found[0].call, "mysqli_query");
}

#[test]
fn calls_that_are_no_sql_are_left_alone() {
    assert!(sites_of("<?php\n$u = $http->query('page=2'); $x->get('key'); function query($a) {} $q->select(['a']);\n").is_empty());
    let found = sites_of("<?php\n$rows = DB::select('SELECT * FROM orders WHERE user_id = ?', [$id]);\n");
    assert_eq!(found[0].call, "DB::select");
    assert!(looks_like_sql("  (SELECT 1) UNION (SELECT 2)"));
    assert!(!looks_like_sql("selection"));
}

#[test]
fn includes_with_a_written_target() {
    let text = "<?php\nrequire_once 'php/crm/core/init.php';\ninclude(__DIR__ . '/a.php');\nrequire dirname(__FILE__) . '/b.php';\nrequire_once($_SERVER['DOCUMENT_ROOT'] . '/c.php');\ninclude $dynamic;\n";
    let lexed = lex(text.as_bytes(), false);
    let found = includes(text.as_bytes(), &lexed);
    assert_eq!(
        found,
        [
            Include { target: "php/crm/core/init.php".into(), base: Base::Search, line: 2 },
            Include { target: "/a.php".into(), base: Base::File, line: 3 },
            Include { target: "/b.php".into(), base: Base::File, line: 4 },
            Include { target: "/c.php".into(), base: Base::Root, line: 5 },
        ]
    );
}

#[test]
fn called_functions_and_new_classes() {
    let lexed = lex(b"<?php\n$a = utf8_encode($b); $m = new \\PDO('mysql:x'); $x->mail(); mail($t, $s, $b); function each2() {}\n$i = new IntlDateFormatter();", false);
    let (functions, classes) = called(&lexed);
    let names: Vec<&str> = functions.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["utf8_encode", "mail"]);
    let classes: Vec<&str> = classes.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(classes, ["PDO", "IntlDateFormatter"]);
}

#[test]
fn hostile_text_never_panics() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..3000 {
        let length = (state % 300) as usize;
        let text: Vec<u8> = (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                b"<?php ?>'\"`$\\{}()<<<SQL\n.;=->::#/*x07"[(state % 37) as usize]
            })
            .collect();
        let lexed = lex(&text, true);
        let _ = sites(&text, &lexed);
        let _ = includes(&text, &lexed);
        let _ = called(&lexed);
    }
}

#[test]
fn the_full_lexer_gives_every_operator_and_the_code_inside_strings() {
    let text = "<?php $a = &$b & !$c <> \"x {$r[\"k\"]} y {$s{0}}\" . <<<T\n{$t['a']} \\{$u}\nT;\n";
    let lexed = lex_full(text.as_bytes(), true);
    let ops: Vec<&str> = lexed.tokens.iter().filter_map(|token| if let Tok::Op(op) = token.tok { Some(op) } else { None }).collect();
    assert_eq!(ops, ["=", "&", "&", "!", "<>", ".", ";"]);
    let inner: Vec<&str> = lexed.inner.iter().map(|&(from, to)| &text[from..to]).collect();
    assert_eq!(inner, ["$r[\"k\"]", "$s{0}", "$t['a']"]);
    assert_eq!(lex_code(b"$s{0}").tokens.len(), 4);
    assert_eq!(lex_full(b"<?php $a <=> $b ?->c ... $d ?? $e;", false).tokens.iter().filter(|token| matches!(token.tok, Tok::Op(_))).count(), 5);
    // A string that ends inside its code is no panic, and the plain lexer reads the quotes inside the braces too.
    assert_eq!(lex_full(b"<?php $a = \"{$b[\"", false).inner.len(), 0);
    assert_eq!(lex(b"<?php f(\"{$b[\"k\"]}\", 1);", false).tokens.len(), 8);
}
