#[path = "../../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};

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

/// Prints, for each file named on the standard input, the strings (`s`), variables (`v`) and words (`w`) that PHP's own tokenizer finds, with
/// their places. A string with code in it counts as one; what is inside it is not listed.
const TOKENS_PHP: &str = r#"
function text(array $t, int &$i, callable $ends): int {
    for ($depth = 0, $i++; isset($t[$i]); $i++) {
        $x = $t[$i];
        if ($depth === 0 && $ends($x)) { return $x->pos + strlen($x->text); }
        if ($x->is([T_CURLY_OPEN, T_DOLLAR_OPEN_CURLY_BRACES]) || ($depth > 0 && $x->text === '{')) { $depth++; }
        elseif ($depth > 0 && $x->text === '}') { $depth--; }
        elseif ($depth > 0 && ($x->text === '"' || $x->text === '`')) { $q = $x->text; text($t, $i, fn($y) => $y->text === $q); }
        elseif ($depth > 0 && $x->is(T_START_HEREDOC)) { text($t, $i, fn($y) => $y->is(T_END_HEREDOC)); }
    }
    return -1;
}
while (($file = fgets(STDIN)) !== false) {
    $t = @PhpToken::tokenize(file_get_contents(rtrim($file, "\n")));
    $out = [];
    for ($i = 0; $i < count($t); $i++) {
        $x = $t[$i];
        if ($x->is([T_INLINE_HTML, T_WHITESPACE, T_COMMENT, T_DOC_COMMENT, T_OPEN_TAG, T_OPEN_TAG_WITH_ECHO, T_CLOSE_TAG, T_LNUMBER, T_DNUMBER])) { continue; }
        if ($x->text === '"' || $x->text === '`' || $x->text === 'b"') { $q = substr($x->text, -1); $p = $x->pos + strlen($x->text) - 1; $out[] = "s$p-" . text($t, $i, fn($y) => $y->text === $q); continue; }
        if ($x->is(T_START_HEREDOC)) { $p = $x->pos; $out[] = "s$p-" . text($t, $i, fn($y) => $y->is(T_END_HEREDOC)); continue; }
        if ($x->is(T_CONSTANT_ENCAPSED_STRING)) { $b = strcspn($x->text, '\'"'); $out[] = 's' . ($x->pos + $b) . '-' . ($x->pos + strlen($x->text)); continue; }
        if ($x->is(T_VARIABLE)) { $out[] = "v$x->pos-" . ($x->pos + strlen($x->text)); continue; }
        preg_match_all('/[A-Za-z_\x80-\xff][A-Za-z0-9_\x80-\xff]*/', $x->text, $m, PREG_OFFSET_CAPTURE);
        foreach ($m[0] as [$w, $at]) { $out[] = 'w' . ($x->pos + $at) . '-' . ($x->pos + $at + strlen($w)); }
        if ($x->is(T_HALT_COMPILER)) { break; }
    }
    echo implode(' ', $out), "\n";
}
"#;

/// The lexer against PHP's own tokenizer: over the corpus, the files of `compat/`, and every PHP file under the folders of
/// `AZL_PHP_TREES` (separated by `:`; the release archives on a test host). A machine without PHP leaves it out by name.
#[test]
fn the_lexer_finds_what_the_tokenizer_of_php_finds() {
    use std::{io::Write, path::PathBuf, process::{Command, Stdio}};
    if Command::new("php").arg("-v").output().is_err() {
        leave_out(Needs::Php, "php does not start");
        return;
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let mut folders = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("compat")];
    folders.extend(std::env::var("AZL_PHP_TREES").unwrap_or_default().split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from));
    while let Some(folder) = folders.pop() {
        for item in std::fs::read_dir(&folder).unwrap() {
            let item = item.unwrap();
            let kind = item.file_type().unwrap();
            if kind.is_dir() && item.file_name() != ".azproxy" && item.file_name() != ".git" {
                folders.push(item.path());
            } else if kind.is_file() && crate::package::detect::is_php_path(&item.path().to_string_lossy()) {
                files.push(item.path());
            }
        }
    }
    files.sort();
    let mut child = Command::new("php").args(["-d", "short_open_tag=1", "-d", "memory_limit=2G", "-d", "display_errors=stderr", "-r", TOKENS_PHP]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("php starts");
    let mut input = child.stdin.take().unwrap();
    let names: String = files.iter().map(|file| format!("{}\n", file.display())).collect();
    let writer = std::thread::spawn(move || input.write_all(names.as_bytes()));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(output.status.success(), "the PHP of this machine did not read the files (it needs the extension tokenizer)");
    let theirs = String::from_utf8(output.stdout).unwrap();
    assert_eq!(theirs.lines().count(), files.len());
    let mut wrong = Vec::new();
    for (file, theirs) in files.iter().zip(theirs.lines()) {
        let source = std::fs::read(file).unwrap();
        let lexed = lex_full(&source, true);
        if !lexed.old_comments.is_empty() {
            // PHP 8 reads an attribute where an old comment is: here its reading is the wrong one, and the rewrite fixes it.
            eprintln!("not compared, it has a comment that starts with #[: {}", file.display());
            continue;
        }
        let ours: Vec<String> = lexed
            .tokens
            .iter()
            .filter_map(|token| {
                let kind = match &token.tok {
                    Tok::Str(_) => 's',
                    Tok::Var(_) => 'v',
                    Tok::Ident(_) => 'w',
                    _ => return None,
                };
                Some(format!("{kind}{}-{}", token.start, token.end))
            })
            .collect();
        let theirs: Vec<&str> = theirs.split(' ').filter(|token| !token.is_empty()).collect();
        if let Some(at) = (0..ours.len().max(theirs.len())).find(|&at| ours.get(at).map(String::as_str) != theirs.get(at).copied()) {
            let place = |token: Option<&str>| token.and_then(|token| token[1..].split('-').next()?.parse::<usize>().ok()).map_or(0, |start| source[..start.min(source.len())].iter().filter(|&&byte| byte == b'\n').count() + 1);
            wrong.push(format!("{}: ours {:?} (line {}), theirs {:?} (line {})", file.display(), ours.get(at), place(ours.get(at).map(String::as_str)), theirs.get(at), place(theirs.get(at).copied())));
        }
    }
    eprintln!("{} files compared, {} differ", files.len(), wrong.len());
    assert!(wrong.is_empty(), "{} of {} files differ:\n{}", wrong.len(), files.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}
