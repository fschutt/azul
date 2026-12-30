//! Every secret here is made at run time from pieces, so this file holds nothing that looks like a secret to a scanner (ours,
//! or the one of a forge). None of them was ever a real one.

use super::*;

/// A token body of `count` mixed characters that is no placeholder.
fn body(count: usize) -> String {
    "q7Lm2Zr9Tb4Wk8Hd3Np6".chars().cycle().take(count).collect()
}

fn joined(parts: &[&str]) -> String {
    parts.concat()
}

fn kinds(line: &str, browser: bool) -> Vec<(&'static str, Class)> {
    scan_line(line.as_bytes(), if browser { Lang::Script } else { Lang::Php })
}

/// Whether a file is refused.
fn is_live(path: &str, text: &str) -> bool {
    scan_file(path, text.as_bytes(), ScanLimits::default()).iter().any(|finding| finding.class == Class::Live)
}

fn classes(path: &str, text: &str) -> Vec<Class> {
    scan_file(path, text.as_bytes(), ScanLimits::default()).iter().map(|finding| finding.class).collect()
}

#[test]
fn private_keys_are_found_by_their_block_and_their_file_name() {
    let begin = joined(&["-----BEGIN ", "OPENSSH PRIVATE", " KEY-----"]);
    assert_eq!(kinds(&begin, false), [("private-key", Class::Live)]);
    assert_eq!(kinds(&joined(&["-----BEGIN ", "RSA PRIVATE", " KEY-----"]), false), [("private-key", Class::Live)]);
    assert_eq!(kinds(&joined(&["PuTTY-User-", "Key-File-3: ssh-ed25519"]), false), [("private-key", Class::Live)]);
    assert!(kinds("-----BEGIN PUBLIC KEY-----", false).is_empty());
    assert_eq!(scan_name("home/.ssh/id_ed25519").unwrap().kind, "ssh-private-key-file");
    assert!(scan_name("home/.ssh/id_ed25519.pub").is_none());
    assert_eq!(scan_name("certs/site.pfx").unwrap().kind, "keystore-file");
    assert_eq!(scan_name("keys/deploy.ppk").unwrap().kind, "putty-key-file");
    let pem = joined(&["-----BEGIN ", "RSA PRIVATE", " KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00\n\nabc\n-----END ", "RSA PRIVATE", " KEY-----\n"]);
    let found = scan_file("deploy/key.pem", pem.as_bytes(), ScanLimits::default());
    assert_eq!(found.iter().map(|finding| (finding.line, finding.kind)).collect::<Vec<_>>(), [(1, "private-key-encrypted")]);
    let json = joined(&["{\"key\": \"-----BEGIN ", "OPENSSH PRIVATE", " KEY-----\\nb3Bl\\n-----END\"}"]);
    assert_eq!(kinds(&json, false), [("private-key", Class::Live)], "a key inside a JSON string");
    assert_eq!(scan_name(".env").unwrap().kind, "env-file");
    assert_eq!(scan_name("app/.env.production").unwrap().kind, "env-file");
    assert!(scan_name(".env.example").is_none());
    assert!(scan_name("environment.php").is_none());
}

#[test]
fn tokens_are_found_by_their_prefixes_and_classed() {
    let stripe = joined(&["$key = '", "sk_", "live_", &body(24), "';"]);
    assert_eq!(kinds(&stripe, false), [("stripe-secret-key", Class::Live)]);
    let test_key = joined(&["Stripe::setApiKey(\"", "sk_", "test_", &body(24), "\");"]);
    assert_eq!(kinds(&test_key, false), [("stripe-test-key", Class::Live)], "a test key opens the test account: it is a secret too");
    assert!(is_proven("stripe-secret-key") && !is_proven("stripe-test-key"), "the documents of the library have one");
    let publishable = joined(&["var stripe = Stripe('", "pk_", "test_", &body(24), "');"]);
    assert_eq!(kinds(&publishable, true), [("stripe-publishable-key", Class::Public)]);
    let aws = joined(&["aws_id = ", "AK", "IA", &body(16).to_ascii_uppercase()]);
    assert_eq!(kinds(&aws, false), [("aws-access-key-id", Class::Live)]);
    let github = joined(&["token: ", "gh", "p_", &body(36)]);
    assert!(kinds(&github, false).contains(&("github-token", Class::Live)));
    let slack = joined(&["SLACK=", "xo", "xb-", "1234-5678-", &body(20)]);
    assert!(kinds(&slack, false).contains(&("slack-token", Class::Live)));
    let deploy = joined(&["AZPAGES_KEY=", "azlin-", "deploy-1:", "docs.example.org:3:", &"ab".repeat(32)]);
    assert!(kinds(&deploy, false).contains(&("azlin-deploy-key", Class::Live)));
    let sample = joined(&["AZPAGES_KEY=", "azlin-", "deploy-1:", "docs.shop.test:3:", &"x".repeat(64)]);
    assert!(!kinds(&sample, false).contains(&("azlin-deploy-key", Class::Live)), "a key of nothing but x is none");
    let google = joined(&["<script src=\"https://maps.example.test/js?key=", "AI", "za", &body(35), "\"></script>"]);
    assert!(kinds(&google, true).contains(&("google-api-key", Class::Public)));
}

#[test]
fn placeholders_and_short_bodies_are_no_findings() {
    assert!(kinds(&joined(&["sk_", "test_", "123"]), false).is_empty(), "the stripe library's tests use short fake keys");
    assert!(kinds(&joined(&["sk_", "live_", &"x".repeat(24)]), false).is_empty());
    assert!(kinds(&joined(&["AK", "IA", "IOSFODNN7", "EXAMPLE"]), false).is_empty(), "the example key of the AWS documentation");
    assert!(kinds(&joined(&["mask", "sk_", "live_", &body(24)]), false).is_empty(), "a prefix inside a word is no prefix");
    for line in [
        "DB_PASSWORD=secret",
        "DB_PASSWORD=",
        "DB_PASSWORD=${DB_PASSWORD}",
        "'password' => env('DB_PASSWORD', ''),",
        "'password' => 'required|string|min:6|confirmed',",
        "'password' => 'Passwords must be at least six characters.',",
        "$password = $_POST['password'];",
        "'password' => bcrypt($data['password']),",
        "define('DB_PASSWORD', 'your_password_here');",
        "IDENTIFIED BY 'password2';",
        "password: changeme",
        "MAIL_PASSWORD=null",
        "<input type=\"password\" name=\"password\">",
        "'password' => DB_PASSWORD,",
    ] {
        assert!(kinds(line, false).is_empty(), "{line}");
    }
}

#[test]
fn a_literal_password_in_an_assignment_is_live_and_its_value_is_never_kept() {
    let value = body(8);
    for (line, kind) in [
        (joined(&["DB_PASSWORD=", &value]), "password"),
        (joined(&["export MYSQL_ROOT_PASSWORD=\"", &value, "\""]), "password"),
        (joined(&["define('DB_PASSWORD', '", &value, "');"]), "password"),
        (joined(&["'password' => '", &value, "',"]), "password"),
        (joined(&["\"client_secret\": \"", &value, "\""]), "secret"),
        (joined(&["$db_pass = '", &value, "';"]), "password"),
        (joined(&["GRANT ALL ON x.* TO 'u'@'localhost' IDENTIFIED BY '", &value, "';"]), "sql-password"),
        (joined(&["$pdo = new PDO('mysql:host=localhost;dbname=x', 'user', '", &value, "');"]), "db-password"),
        (joined(&["$link = mysqli_connect('localhost', 'user', '", &value, "', 'db');"]), "db-password"),
    ] {
        assert!(kinds(&line, false).iter().any(|found| *found == (kind, Class::Live)), "{line}: {:?}", kinds(&line, false));
    }
    let app_key = joined(&["APP_KEY=base64:", &body(44)]);
    assert_eq!(kinds(&app_key, false), [("laravel-app-key", Class::Live)]);
    let file = joined(&["# setup\n\nDB_HOST=127.0.0.1\nDB_PASSWORD=", &value, "\n"]);
    let found = scan_file("README.md", file.as_bytes(), ScanLimits::default());
    assert_eq!(found, [Finding::new("README.md", 4, "password", Class::Live)]);
    assert!(!format!("{found:?}").contains(&value), "a finding never holds the value");
}

#[test]
fn a_key_in_a_url_is_public_in_a_browser_file_and_live_on_the_server() {
    let line = joined(&["var url = base + '/search/v2/place?key=", &body(32), "&format=json';"]);
    assert_eq!(kinds(&line, true), [("api-key", Class::Public)]);
    assert_eq!(kinds(&line, false), [("api-key", Class::Live)]);
    assert!(kinds("var url = '/search?key=abc&x=1';", true).is_empty(), "too short to be a key");
}

#[test]
fn a_binary_file_is_judged_by_its_name_only_and_the_caps_hold() {
    let mut bytes = vec![0u8, 1, 2];
    bytes.extend_from_slice(joined(&["DB_PASSWORD=", &body(8)]).as_bytes());
    assert!(scan_file("img/a.png", &bytes, ScanLimits::default()).is_empty());
    let many: String = (0..50).map(|_| joined(&["DB_PASSWORD=", &body(8), "\n"])).collect();
    assert_eq!(scan_file("a.env.txt", many.as_bytes(), ScanLimits { max_findings: 7, ..ScanLimits::default() }).len(), 7);
    let zero = ScanLimits { max_findings: 0, max_history_bytes: u64::MAX, max_line_bytes: 0, max_blob_bytes: 0, max_blobs: usize::MAX, max_refs: 0 };
    assert_eq!(zero.capped(), ScanLimits { max_findings: 1, max_history_bytes: HARD_SCAN.max_history_bytes, max_line_bytes: 64, max_blob_bytes: 1, max_blobs: HARD_SCAN.max_blobs, max_refs: 1 });
}

#[test]
fn the_value_of_each_finding_is_located_and_kept_apart_from_the_finding() {
    let token = joined(&["sk_", "live_", &body(24)]);
    let password = body(9);
    let line = joined(&["$a = '", &token, "'; define('DB_PASSWORD', '", &password, "');"]);
    let spans = scan_line_spans(line.as_bytes(), Lang::Php);
    let values: Vec<&str> = spans.iter().filter_map(|(_, _, span)| span.map(|(start, end)| &line[start..end])).collect();
    assert!(values.contains(&token.as_str()) && values.contains(&password.as_str()), "{} spans", spans.len());
    let mut kept = Values::default();
    let file = joined(&["<?php\n", &line, "\n"]);
    let found = scan_bytes("conf.php", file.as_bytes(), ScanLimits::default(), Some(&mut kept));
    assert_eq!(found.len(), 2);
    assert_eq!(kept.len(), 2);
    let all = |_: &str| true;
    let none = |_: &str| false;
    assert_eq!(kept.lines(&all).count(), 2);
    assert_eq!(kept.lines(&none).count(), 0);
    assert!(!format!("{kept:?} {found:?}").contains(&password), "Debug shows no value");
}

#[test]
fn hostile_lines_never_panic() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..2000 {
        let length = (state % 200) as usize;
        let line: Vec<u8> = (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let bytes = b"'\"`=:>,(?&\\ $_.-aAsSkK0_ldefinePASSWORD";
                bytes[(state % bytes.len() as u64) as usize]
            })
            .collect();
        for lang in [Lang::Php, Lang::Script, Lang::Page, Lang::Plain] {
            let _ = scan_line(&line, lang);
        }
        let _ = scan_file("a.php", &line, ScanLimits::default());
        let _ = scan_file("a.html", &line, ScanLimits::default());
    }
}

#[test]
fn acks_name_a_path_a_line_or_a_commit() {
    let finding = Finding { commit: Some("0123456789ab".to_string()), ..Finding::new("README.md", 4, "password", Class::Live) };
    assert_eq!(finding.place(), "0123456789ab:README.md:4");
    assert!(finding.acked(&["README.md".to_string()]));
    assert!(finding.acked(&["README.md:4".to_string()]));
    assert!(finding.acked(&["0123456789ab:README.md".to_string()]));
    assert!(!finding.acked(&["README.md:5".to_string(), "other.md".to_string()]));
}

#[test]
fn a_word_of_the_program_is_listed_and_every_other_word_is_a_password() {
    assert_eq!(classes("web/ace.js", "{token: \"keyword.operator\", regex: 1}"), [Class::Listed]);
    for line in ["'password' => 'hashed',", "'token' => 'X-CSRF-Token',", "'password' => 'new-password',", "'secret' => 'recaptcha-secret',", "'token' => 'WC_Payment_Token',", "'TOKEN' => 'Tokens',"] {
        assert_eq!(classes("app/Models/User.php", line), [Class::Listed], "{line}");
        let settings = if line.contains("'hashed'") { Class::Listed } else { Class::Live };
        assert_eq!(classes("config/database.php", line), [settings], "a file of settings: {line}");
        assert_eq!(classes("notes.txt", line), [Class::Live], "no program code: {line}");
    }
    for word in ["login", "stable", "unknown", "new-secret"] {
        assert_eq!(classes("config/database.php", &format!("'password' => '{word}',")), [Class::Live], "a weak password of a database: {word}");
    }
    let words = [joined(&["Sommer", "urlaub!"]), joined(&["qwmzkf", "jxtrplvbna"]), joined(&["geheimes", "-passwort"])];
    for word in &words {
        assert_eq!(classes("contact.php", &format!("$password = '{word}';")), [Class::Live]);
        assert_eq!(classes("contact.php", &format!("$token = '{}';", word.repeat(2))), [Class::Live], "a long token without a digit");
    }
    assert_eq!(classes("contact.php", "$mail->Password = 'new-password';"), [Class::Live], "a line about a mail account");
    assert_eq!(classes("lib/Shop.php", &format!("$password = '{}';", body(8))), [Class::Live], "a value with digits");
}

#[test]
fn harmless_words_hide_no_secret_and_the_worst_of_a_line_counts() {
    let limits = ScanLimits { max_findings: 10, ..ScanLimits::default() };
    let mut text = "{token: \"keyword.operator\"}\n".repeat(500);
    text.push_str(&format!("password = '{}'\n", body(9)));
    let found = scan_file("ace/modes.js", text.as_bytes(), limits);
    assert_eq!(found.iter().filter(|finding| finding.class == Class::Listed).count(), 10, "the words are kept up to the cap");
    assert_eq!(found.last().map(|finding| (finding.line, finding.class)), Some((501, Class::Live)));
    let both = format!("a('password' => 'hashed', 'password' => '{}');", body(9));
    assert_eq!(scan_file("a.php", both.as_bytes(), limits), [Finding::new("a.php", 1, "password", Class::Live)]);
    let many = format!("password = '{}'\n", body(9)).repeat(50);
    assert_eq!(scan_file("a.php", many.as_bytes(), limits).len(), 10);
}

#[test]
fn a_long_line_full_of_words_is_read_once() {
    let line = "token:\"keyword\",".repeat(60_000);
    let started = azul_storage::testing::Worked::new();
    assert_eq!(scan_file("ace.js", line.as_bytes(), ScanLimits::default()).len(), 1);
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn passwords_in_every_usual_form() {
    let easy = joined(&["Zq81", "Lm2pXr"]);
    let hard = joined(&["aB3$k", "d9(xZ7m"]);
    let live = |path: &str, text: &str| scan_file(path, text.as_bytes(), ScanLimits::default()).iter().any(|finding| finding.class == Class::Live);
    for value in [&easy, &hard] {
        for line in [
            format!("define('DB_PASSWORD', '{value}');"),
            format!("  'password' => '{value}',"),
            format!("$db['default']['password'] = '{value}';"),
            format!("$cfg['Servers'][1]['password'] = '{value}';"),
            format!("$conf[ \"smtp_pass\" ] = '{value}';"),
            format!("$db = new PDO('mysql:host=localhost;dbname=x', 'root', '{value}');"),
            format!("$passwort = '{value}'; "),
            format!("$db_pw = '{value}';"),
            format!("GRANT ALL ON x.* TO y IDENTIFIED BY '{value}';"),
        ] {
            assert!(live("lib/open.php", &format!("<?php\n{line}\n")), "{line}");
        }
        assert!(live(".env", &format!("DB_PASSWORD={value}\n")) && live("x.sh", &format!("export DB_PASSWORD=\"{value}\"\n")));
        assert!(live("lib/open.php", &format!("<?php\n$db = mysqli_connect(\n  'localhost',\n  'root',\n  '{value}',\n  'shop');\n")), "one argument a line");
    }
    assert!(live("settings.php", &format!("<?php\n$db_url = 'mysql://root:{easy}@localhost/shop';\n")) && live("app.yml", &format!("DATABASE_URL: mysql://root:{easy}@db.shop.test/shop\n")));
    assert!(live(".npmrc", &format!("//registry.npmjs.org/:_authToken=npm_{}\n", body(36))));
    assert!(live("cron.php", "<?php\ndefine('CRON_TOKEN', 'geheimerlauf');\n"), "a word that a person chose");
    for harmless in [
        "'password' => 'required|string|min:6|confirmed',",
        "'password' => '$password',",
        "$x['password'] == 'abcdef1';",
        "$x['password'] = \"a$password\";",
        "'password' => 'md5(password)',",
        "DB_PASSWORD=${SECRET1}",
        "$url = 'mysql://user:password@localhost/db';",
        "$url = \"mysql://$user:$pass@$host/db\";",
        "http://localhost:8080/a@b",
        "$password = md5($a . 'x1');",
    ] {
        assert!(!live("lib/open.php", &format!("<?php\n{harmless}\n")), "{harmless}");
    }
}

#[test]
fn places_that_were_not_read() {
    let token = joined(&["sk_", "live_", &body(24)]);
    let value = body(9);
    // The end of a program in one line, over the longest line that is read at once.
    let long = format!("var a=\"{}\";var k=\"{token}\";", "z".repeat(1_100_000));
    assert_eq!(scan_file("app.min.js", long.as_bytes(), ScanLimits::default()).iter().map(|finding| finding.kind).collect::<Vec<_>>(), ["stripe-secret-key"]);
    let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(format!("DB_PASSWORD={value}\r\n").encode_utf16().flat_map(u16::to_le_bytes)).collect();
    assert_eq!(scan_file("passwords.txt", &wide, ScanLimits::default()).len(), 1);
    let binary = [&b"SQLite format 3\0\0"[..], token.as_bytes(), b"\0"].concat();
    assert_eq!(scan_file("store.db", &binary, ScanLimits::default()).len(), 1);
    // A file in parts: a line on the border, and the numbers of the lines.
    let text = format!("{}DB_PASSWORD={value}\n{}\n", "y\n".repeat(700), "x".repeat(3_000));
    let found = scan_large("big.txt", text.as_bytes(), 1_000, ScanLimits::default()).unwrap();
    assert_eq!(found, [Finding::new("big.txt", 701, "password", Class::Live)]);
}

/// Without quotes of its own: in a text, in a comment, and in settings that end in `.php` or `.inc`.
#[test]
fn a_password_inside_a_text_a_comment_or_a_file_of_settings() {
    let (word, dotted) = (joined(&["Sommer", "urlaub"]), joined(&["Sommer", ".2024"]));
    let bot = joined(&["123456789:", "AAH", &body(30)]);
    let signed = joined(&["eyJhbGciOiJIUzI1NiJ9.", "eyJzdWIiOiIxMjM0In0.", &body(20)]);
    assert!(is_live("hook.php", &format!("<?php\n$u = 'https://api.example.test/hook?token={signed}';\n")));
    for value in [&word, &dotted] {
        for line in [
            format!("pg_connect(\"host=localhost dbname=shop user=shop password={value}\");"),
            format!("pg_connect(\"host=localhost password={value} dbname=shop\");"),
            format!("new PDO('pgsql:host=localhost;dbname=shop;password={value}');"),
            format!("$u = 'https://gw.example.test/send?user=shop&password={value}&to=1';"),
            format!("/* password: {value} */"),
            format!("// Passwort: {value}"),
            format!("$db = 'mysql://root:{value}@localhost/shop';"),
            format!("putenv('DB_PASSWORD={value}');"),
        ] {
            assert!(is_live("lib/open.php", &format!("<?php\n{line}\n")), "{line}");
        }
        for path in ["config.ini.php", "include/config.inc", "config.ini"] {
            assert!(is_live(path, &format!("; settings\n[db]\npassword = {value}\n")), "{path}");
        }
        assert!(is_live(".profile", &format!("export DB_PASSWORD={value}\n")));
        assert!(is_live("index.html", &format!("<!-- Kennwort: {value} -->\n")) && is_live("a.js", &format!("a(); // password: {value}\n")));
    }
    assert!(is_live("bot.php", &format!("<?php\n$u = 'https://api.example.test/send?token={bot}';\n")));
    // A sentence is shown, and a name in the code is one.
    assert_eq!(classes("a.php", "<?php\n// The password: create one with the button\n"), [Class::Listed]);
    assert_eq!(classes("a.php", "<?php\necho \"var token = response.data.token;\";\n"), [Class::Listed], "a script in a text");
    for line in ["$password = DEFAULT_PASS . $x;", "f(password: Sommerurlaub);", "$a = ['token' => Tokens\\create];"] {
        assert_eq!(classes("a.php", &format!("<?php\n{line}\n")), [], "{line}");
    }
    assert_eq!(classes("a.html", "<script>\nlogin({token: this.tokens.first});\n</script>"), []);
    assert_eq!(classes("lib/open.php", "<?php\n$password = 48151623;\n"), [Class::Listed], "a number is a value");
    assert!(is_live("config.php", "<?php\n$password = 48151623;\n"));
}

#[test]
fn the_usual_names_of_a_password_and_of_a_key() {
    let value = body(12);
    for name in ["$dbpass", "$dbPass", "$dbpw", "$ftpPwd", "$CFG->dbpass", "public $smtppass", "$password2", "$config['encryption_key']", "$aop->rsaPrivateKey", "$DBPass"] {
        assert!(is_live("lib/open.php", &format!("<?php\n{name} = '{value}';\n")), "{name}");
    }
    for name in ["secretKey", "privateKey", "accessKey", "authKey", "encryptionKey", "clientSecret", "accessToken"] {
        assert!(is_live("lib/open.php", &format!("<?php\n$a = ['{name}' => '{value}'];\n")), "{name}");
    }
    assert!(is_live("lib/open.php", &format!("<?php\n$aop->rsaPrivateKey = '{}';\n", body(400))));
    for name in ["$compass", "$bypass", "$publicKey", "$cacheKey", "$primary_key", "$tokenizer", "$passwordField", "$keyword"] {
        assert_eq!(classes("lib/open.php", &format!("<?php\n{name} = '{value}';\n")), [], "{name}");
    }
    assert_eq!(words_of("rsaPrivateKey-DBPass_x2"), ["rsa", "private", "key", "db", "pass", "x2"]);
}

/// What a generator of passwords makes has any sign in it. Only a program has variables.
#[test]
fn a_dollar_is_a_variable_only_in_a_program() {
    let value = joined(&["aB3$k", "d9xZ7m"]);
    for (path, text) in [
        ("config.json", format!("{{\n  \"password\": \"{value}\"\n}}")),
        ("config/parameters.yml", format!("parameters:\n    database_password: {value}\n")),
        ("config/parameters.yml", format!("parameters:\n    database_password: \"{value}\"\n")),
        ("config.ini", format!("password = {value}\n")),
        ("config.ini", format!("password = \"{value}\"\n")),
        ("docker-compose.yml", format!("    environment:\n      MYSQL_PASSWORD: {value}\n")),
        ("app.yml", format!("url: mysql://root:{value}@db.shop.test/shop\n")),
        ("settings.xml", format!("<password>{value}</password>\n")),
        ("lib/open.php", format!("<?php\n$a = ['password' => '+{value}'];\n")),
        ("lib/open.php", format!("<?php\nftp_login($c, 'shop', '{value}');\n")),
        ("lib/open.php", format!("<?php\ncurl_setopt($c, CURLOPT_USERPWD, 'shop:{value}');\n")),
        ("lib/open.php", format!("<?php\n$password = '*{value}';\n")),
    ] {
        assert!(is_live(path, &text), "{path}: {text}");
    }
    for path in ["app.yml", "lib/open.php"] {
        assert!(is_live(path, &format!("$url = 'redis://:{}@cache.shop.test:6379';\n", body(10))), "{path}: an address without a user");
    }
    for (path, text) in [("x.sh", "export DB_PASSWORD=\"$PREFIX-$SUFFIX\"\n"), ("docker-compose.yml", "      MYSQL_PASSWORD: $DB_PASS\n"), ("app.yml", "password: ${DB_PASS}\n"), ("lib/open.php", "<?php\n$password = \"a$b1\";\n"), ("app.yml", "url: redis://:${PASS}@host\n")] {
        assert_eq!(classes(path, text), [], "{path}: {text}");
    }
}

#[test]
fn a_whole_secret_before_something_else_and_the_start_of_one() {
    let long = body(22);
    assert!(is_live("config.php", &format!("<?php\n$secret = '{long}' . $_SERVER['HTTP_HOST'];\n")));
    for line in ["$secret = 'webhook_' . $x;", "$temp_password = 'temppwd1-' . make();", "$password = 'shop_password';"] {
        assert_eq!(classes("lib/open.php", &format!("<?php\n{line}\n")), [Class::Listed], "{line}");
    }
    assert_eq!(classes("config.php", "<?php\n$a = ['password' => 'geheim'];\n"), [Class::Listed], "a weak one is shown");
    assert_eq!(classes("config.php", &format!("<?php\n$a = ['password' => '{} {}'];\n", body(4), body(6))), [Class::Listed], "two words may be a password");
    for value in [joined(&["Mein", ".Pass.Wort"]), joined(&["shop-", "geheim-key"])] {
        assert!(is_live("lib/open.php", &format!("<?php\n$webhook_secret = '{value}';\n")), "{value}");
    }
}

#[test]
fn a_key_in_pieces_and_a_key_of_putty() {
    let begin = joined(&["-----BEGIN ", "RSA PRIVATE", " KEY-----"]);
    let piece = |at: usize| body(60)[at..at + 30].to_string();
    let pieces = format!("<?php\n$k = \"{begin}\\n\"\n  . \"{}\"\n  . \"{}\"\n  . \"{}\";\n", piece(0), piece(10), piece(20));
    assert!(is_live("sign.php", &pieces) && !has_marks_only("sign.php", pieces.as_bytes()));
    let putty = format!("<?php\n$k = '{}: ssh-rsa\nEncryption: none\nPublic-Lines: 6\n{}\n';\nif (strpos($x, '{begin}') === 0) {{ f(); }}\n", joined(&["PuTTY-User-", "Key-File-2"]), body(64));
    assert!(is_live("sign.php", &putty) && !has_marks_only("sign.php", putty.as_bytes()));
    let code = format!("<?php\nif (strpos($x, '{begin}') !== false) {{ return openssl_pkey_get_private($x); }}\n$p = '{begin}' . \"\\n\" . chunk_split(base64_encode($der), 64);\n");
    assert!(!is_live("sign.php", &code) && has_marks_only("sign.php", code.as_bytes()));
}

/// Each of these grew with the square of the file.
#[test]
fn large_files_are_read_in_a_time_that_grows_with_them() {
    let started = azul_storage::testing::Worked::new();
    let mark = joined(&["PuTTY-User-", "Key-File"]);
    for text in [format!("<?php\n{}", format!("$a = '{mark}';\n").repeat(8_000)), format!("<?php\n{}", "pdo(".repeat(10_000)), format!("<?php\n{}{}", "\n".repeat(200_000), "new PDO('a', 'b', $c);\n".repeat(5_000))] {
        assert!(!is_live("a.php", &text));
    }
    let tokens = format!("{}password:\"{}\"", "{token:\"keyword.operator\"},".repeat(70_000), body(12));
    assert!(is_live("ace.js", &tokens), "the last one of a long line counts");
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[test]
fn a_text_in_utf_16_without_its_mark_and_a_large_one() {
    let value = body(9);
    let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    assert_eq!(scan_file("passwords.txt", &wide(&format!("DB_PASSWORD={value}\r\n")), ScanLimits::default()).len(), 1);
    let big = [vec![0xff, 0xfe], wide(&format!("{}DB_PASSWORD={value}\nend\n", "a line\n".repeat(700)))].concat();
    assert_eq!(scan_large("big.txt", big.as_slice(), 1_000, ScanLimits::default()).unwrap(), [Finding::new("big.txt", 701, "password", Class::Live)]);
}

#[test]
fn a_translation_is_words() {
    for path in ["wp-content/languages/de_DE.l10n.php", "language/de/ucp.php", "a/lang/fr.php", "x.po"] {
        assert_eq!(classes(path, "'Password'=>'Zugangswort',"), [Class::Listed], "{path}");
        assert_eq!(classes(path, &format!("'Password'=>'{}',", body(9))), [Class::Live], "{path}");
    }
    assert_eq!(classes("language/config.php", "'password'=>'Zugangswort',"), [Class::Live], "settings in such a folder");
    assert_eq!(classes("lang/de/main.php", "<?php\n$lang['password'] = 'Zugangswort';\n$l = ['smtp_password' => 'SMTP-Passwort'];\n"), [Class::Listed, Class::Listed]);
    // Every page of a site in several languages lies in such a folder.
    for line in [format!("$mail->Password = '{}';", joined(&["Sommer", "urlaub"])), format!("$password = '{}';", joined(&["Sommer", "urlaub"])), format!("$a = ['db_password' => '{}'];", joined(&["Sommer", "urlaub"]))] {
        assert_eq!(classes("lang/de/kontakt.php", &format!("<?php\n{line}\n")), [Class::Live], "{line}");
    }
}

/// Points 1 to 4 of the review of 22 December (landing/php-n4-37242957b8.md): each of these was in the file, and nothing was said.
#[test]
fn a_comment_and_a_text_that_go_on_over_their_lines() {
    let (dotted, value) = (joined(&["Sommer", ".2024"]), joined(&["Zq81", "Lm2pXr"]));
    let head = format!("/*\nTheme Name: Shop\nUser: kunde\nPassword: {dotted}\n*/\n.a {{ color: red }}\n");
    assert!(is_live("wp-content/themes/shop/style.css", &head), "the head of a theme has no stars");
    let comment = format!("/*\n  user: shop\n  password: {dotted}\n*/\nstart();\n");
    for path in ["js/main.js", "src/a.ts", "css/a.scss"] {
        assert!(is_live(path, &comment), "{path}");
    }
    for path in ["a.html", "a.vue", "a.php"] {
        assert!(is_live(path, &format!("<p>a</p>\n<script>\n{comment}</script>\n")), "{path}");
    }
    assert!(is_live("tools/build.js", &format!("run(`\nDB_HOST=db\nDB_PASSWORD={dotted}\n`);\n")));
    assert!(is_live("kopf.php", &format!("<?php\necho '<script src=\"a.js\">';\n# DB password: {dotted}\n")));
    for line in [
        format!("var esc = s.replace(/'/g, '&#39;'), password = '{value}';"),
        format!("s.replace(/\"/g, \"x\"); var password = \"{value}\";"),
        format!("if (/'/.test(x)) {{ login({{password: '{value}'}}); }}"),
        format!("return <p>Don't ask</p>; const x = {{password: '{value}'}};"),
        format!("return <p>Don't</p>; const x = {{password: '{value}'}}; // can't"),
    ] {
        assert!(is_live("src/a.jsx", &line) && is_live("src/a.js", &line), "{line}");
    }
    // What may be a word of a page is shown, a name of the code is not.
    assert_eq!(classes("src/a.jsx", &format!("return <p>Kennwort: {}</p>;", joined(&["sommer", "urlaub"]))), [Class::Listed]);
    assert_eq!(classes("src/a.js", &format!("a = b.c; <p>Kennwort: {}</p>;", joined(&["Sommer", "urlaub"]))), [Class::Listed]);
    assert_eq!(classes("src/a.js", "login({password: form.password.value}); url = '?token=' + t + '&b=1';"), []);
    assert_eq!(classes("src/a.js", "url='&token='+encodeURI+'&b=1';"), [Class::Listed], "the code between two texts");
}

#[test]
fn a_weak_password_and_a_name_in_two_words() {
    for (path, text) in [
        ("config.ini", "password = geheim\n"),
        ("config/parameters.yml", "parameters:\n    database_password: passwort\n"),
        ("config.ini", "password = SHOP_2024_XK\n"),
        ("config/parameters.yml", "    database_password: SHOP_2024_XK\n"),
        (".env", "DB_PASSWORD=geheim\n"),
        ("lib/open.php", "<?php\n$d = new PDO($dsn, 'shop', 'geheim');\n"),
        ("lib/open.php", "<?php\n$d = mysqli_connect('localhost', 'shop', 'geheim');\n"),
        ("lib/open.php", "<?php\n$s = \"GRANT ALL ON x.* TO y IDENTIFIED BY 'geheim'\";\n"),
    ] {
        assert!(is_live(path, text), "{path}: {text}");
    }
    assert_eq!(classes("notes.txt", "password = geheim\n"), [Class::Listed], "shown, where it may be a word");
    assert_eq!(classes("lib/open.php", "<?php\n$u = 'mysql://user:pass@localhost/db';\n"), [Class::Listed]);
    assert_eq!(classes("language/de-DE/de-DE.com_config.ini", "COM_CONFIG_MAIL_PASSWORD=\"Passwort\"\n"), [Class::Listed], "the word of a language");
    assert_eq!(classes("lib/open.php", "<?php\n$a = ['password' => SHOP_2024_XK];\n"), [], "a constant of the code");
    for line in [format!("$dbPassWord = '{}';", body(9)), format!("$PassWd = '{}';", body(9)), format!("$a = ['shopsecret_key' => '{}'];", body(22)), format!("$a = ['secret_key' => '{}'];", joined(&["Zq8", "1Lm"]))] {
        assert!(is_live("lib/open.php", &format!("<?php\n{line}\n")), "{line}");
    }
}

#[test]
fn a_password_in_a_command_is_no_sentence() {
    let word = joined(&["Sommer", "urlaub"]);
    for path in ["backup.php", "config.php"] {
        assert!(is_live(path, &format!("<?php\nexec('mysqldump --user=shop --password={word} shop > /tmp/a.sql');\n")), "{path}");
        assert!(is_live(path, &format!("<?php\n// DB password: {word} on the live server\n")), "{path}");
    }
    assert!(is_live("a.php", &format!("<?php\nrun('tool --password={word} shop');\n")), "behind the sign, without an account in the line");
    assert!(is_live("config.php", &format!("<?php\n// The password: {word} for all\n")), "a file of settings");
    assert_eq!(classes("a.php", &format!("<?php\n// The password: {word} for all\n")), [Class::Listed]);
}

/// What stands in the code of eight usual plugins of WordPress beside a name that says password.
#[test]
fn lines_of_programs_that_hold_no_secret() {
    let found = |path: &str, line: &str| scan_file(path, line.as_bytes(), ScanLimits::default()).iter().any(|finding| finding.class == Class::Live);
    for line in [
        "// First pass: create the folders",
        " * @var array{access_token:string}",
        "token = self.symbols_[token] || token;",
        "this.parseError(errStr, { text: 1, token: this.terminals_[symbol] || symbol2 })",
        "$secret = WPCF7_RECAPTCHA_SECRET;",
        "$temp_password = 'updraftplustemppwd1-' . wp_generate_password();",
        "$kSecret = 'AWS4' . $this->__secretKey;",
        "$r = get('https://a.test/revoke?token='.$opts['token1']);",
        "'PW' => '+680',",
        "'password'    => 'text',",
        "const OPTION_SHARED_SYMMETRIC_SECRET_KEY = 'shared-symmetric-secret';",
        "if (strpos($p12, \"-----BEGIN RSA PRIVATE KEY-----\") !== false) {",
        "'access_key' => 'updraftcentral_auth_server_access',",
        "const NONCE_KEY = 'email-preview-nonce';",
        "'maxmind_license_key' => 'maxmind_missing_license_key_notice',",
        "// Generate the auth string: \"AWS AccessKey:Signature\"",
        "const SVC_D_SETUP_TOKEN    = 'd/get_token';",
        "'token' => 'OAI-SearchBot',",
    ] {
        assert!(!found("wp-content/plugins/x/class-shop.php", &format!("<?php\n{line}\n")), "{line}");
    }
    assert!(found("a.php", &format!("define('PW', '{}');", body(9))) && found("a.php", &format!("$x = array('PW' => '{}');", body(9))));
    assert!(!found("a.css", ".fa-user-secret:before{content:\"\\f21b\"}.fa-key{a:b}"), "the name of a symbol");
    let long = "a(1);".repeat(220);
    assert!(!found("settings.min.js", &format!("{long}var pw=\"--panel-height\";x={{generate_password:\"password_field\",b_password:\"Accounts\"}}")));
    assert!(found("settings.min.js", &format!("{long}x={{password:\"{}\"}}", body(12))), "a password in a long line");
    assert!(!found("app-initiator.js", "var ReactPropTypesSecret = \"SECRET_DO_NOT_PASS_THIS_OR_YOU_WILL_BE_FIRED\";"));
    let catalogue = "<?php\nreturn ['messages'=>['Connect to SMTP'=>'Tilslut','Password'=>'Adgangskode']];\n";
    assert!(!found("lang/acf-da_DK.l10n.php", catalogue) && found("lib/open.php", "<?php\ndefine('CRON_TOKEN', 'geheimerlauf');\n"));
    assert!(found("config.php", "<?php\n$config['encryption_key'] = 'mein-geheimer-schluessel';\n"), "a file of settings");
    assert!(found("login.js", &format!("var pw = \"{}\";", body(9))));
    let font = format!("@font-face{{src:url(data:font/woff;base64,{}Pw=ab12cd34{});}}", "d09GRg".repeat(40), "AAAB".repeat(40));
    assert!(!found("fa.css", &font));
    let key = joined(&["$k = \"-----BEGIN ", "RSA PRIVATE", " KEY-----\\n", &"MIIEowIBAAKCAQEA".repeat(4), "\";"]);
    assert!(found("a.php", &key) && !has_marks_only("a.php", key.as_bytes()), "a key in a text");
    assert!(has_marks_only("a.php", b"$a = '-----BEGIN RSA PRIVATE KEY-----';") && !has_marks_only("a.pem", b"-----BEGIN RSA PRIVATE KEY-----"));
    for line in ["# password: ab12cd34ef", &format!("$password = '{}' ;", body(9)), &format!("$a = array('password' => '{}');", body(9))] {
        assert!(found("wp-content/plugins/x/a.php", line), "{line}");
    }
}

/// A call that signs in somewhere is read wherever it stands, and PHP takes its name in any letters.
#[test]
fn a_call_that_signs_in_is_read_in_a_comment_a_text_and_in_notes() {
    let value = body(10);
    let call = format!("mysqli_connect('localhost', 'root', '{value}', 'shop');");
    for line in [
        format!("$db = new MySQLi('localhost', 'root', '{value}', 'shop');"),
        format!("$db = new Pdo ('mysql:host=localhost', 'root', '{value}');"),
        format!("// $db = {call}"),
        format!("# $db = {call}"),
        format!("/* $db = {call} */"),
        format!("$db = open(); // was: {call}"),
        format!("$code = \"{call}\";"),
    ] {
        assert_eq!(classes("lib/open.php", &format!("<?php\n{line}\n")), [Class::Live], "{line}");
    }
    for line in [format!("# {call}"), format!("Don't forget: {call}"), format!("see http://a.test/ and {call}")] {
        assert_eq!(classes("README.md", &format!("{line}\n")), [Class::Live], "{line}");
    }
    // A word of the notes is shown, and a call without a written password is none.
    assert_eq!(classes("README.md", "    mysqli_connect('localhost', 'user', 'pass')\n"), [Class::Listed]);
    assert_eq!(classes("lib/open.php", "<?php\n// $db = new mysqli('localhost', 'my_user', 'my_password', 'my_db');\n"), [Class::Listed], "the example of the manual");
    for line in ["// mysqli_connect('localhost', 'user', $password);", "// mysqli_connect('localhost', 'user', 'your_password');", "// my_mysqli_connect_all('a', 'b', 'c');"] {
        assert_eq!(classes("lib/open.php", &format!("<?php\n{line}\n")), [], "{line}");
    }
    let started = azul_storage::testing::Worked::new();
    assert!(!is_live("README.md", &"pdo(".repeat(10_000)));
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[test]
fn a_key_has_its_name_in_any_letters() {
    let value = body(24);
    for name in ["$oauth_key", "$twitter_oauth_key", "$s3access_key", "$googleapi_key", "$smsapi_key", "$APIkey", "$GoogleAPIkey", "$maps_api3_key"] {
        assert!(is_live("lib/open.php", &format!("<?php\n{name} = '{value}';\n")), "{name}");
    }
    let short = joined(&["Zq8", "1Lm"]);
    for name in ["auth_key", "access_key"] {
        assert!(is_live("lib/open.php", &format!("<?php\n$a = ['{name}' => '{short}'];\n")), "{name}");
    }
    assert_eq!(classes("a.html", "<a accesskey=\"publish\">b</a>"), [], "a key of the keyboard");
}

#[test]
fn a_password_in_small_letters_with_a_dot_is_no_code() {
    let dotted = joined(&["blumen", ".wiese24"]);
    for (path, text) in [
        ("backup.php", format!("<?php\nexec('mysqldump --password={dotted} shop');\n")),
        ("lib/open.php", format!("<?php\npg_connect(\"host=localhost password={dotted}\");\n")),
        ("include/config.inc", format!("password = {dotted}\n")),
        ("index.html", format!("<!-- FTP password: {dotted} -->\n")),
        ("lib/open.php", format!("<?php\n// password: {dotted}\n")),
        ("a.php", format!("<?php\nrun('tool --password={} shop');\n", joined(&["blumen", ".wiese"]))),
    ] {
        assert!(is_live(path, &text), "{path}: {text}");
    }
    for text in ["document.a.password=document.b.password.value;", "var token: data2.token;", "var token: response.data.uid;", "var token=response.data.uid;"] {
        assert_eq!(classes("a.php", &format!("<?php\necho \"{text}\";\n")), [Class::Listed], "{text}");
    }
}

/// Outside PHP nothing that looks like a password is passed over without a word.
#[test]
fn a_password_in_a_long_line_a_style_sheet_and_beside_a_script() {
    let value = body(10);
    let rules = ".a{color:red}".repeat(100);
    assert!(is_live("css/a.min.css", &format!("{rules} /* FTP password: {value} */")));
    assert!(is_live("css/a.css", &format!("@import url(//fonts.a.test/a); /*\nPassword: {value}\n*/\n")));
    let script = "a();".repeat(400);
    assert!(is_live("seite.php", &format!("<p>a</p>\n<script>{script}u='https://a.test/?user=a&password={value}&b=1'</script>\n")));
    assert!(is_live("a.html", &format!("<!-- <script> -->\n<p>Password: {value}</p>\n")));
    assert_eq!(classes("src/a.js", &format!("return <p>Password: {value}</p>;")), [Class::Listed]);
    assert!(!is_live("css/prism.css", ".token:hover{color:red}\n.a .token:not(.b){color:red}\n"));
}

/// The sample of WordPress in its languages, and one that somebody filled in.
#[test]
fn the_sample_of_wordpress_is_judged_by_its_words() {
    let sample = |password: &str, key: &str| classes("wp-config-sample.php", &format!("<?php\ndefine( 'DB_PASSWORD', '{password}' );\ndefine( 'AUTH_KEY', '{key}' );\n"));
    for (password, key) in [("password_here", "put your unique phrase here"), ("passwort_hier_einfuegen", "Füge hier deine Zeichenkette ein"), ("votre_mdp_de_bdd", "mettez une phrase unique ici")] {
        assert!(!sample(password, key).contains(&Class::Live), "{password}");
    }
    assert_eq!(sample(&body(10), "put your unique phrase here"), [Class::Live]);
    assert_eq!(sample("password_here", &body(64)), [Class::Live]);
    assert_eq!(sample(&joined(&["Blumen", "wiese"]), "put your unique phrase here"), [Class::Live]);
}
