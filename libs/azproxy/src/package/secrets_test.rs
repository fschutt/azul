//! Every secret here is made at run time from pieces, so this file holds nothing that looks like a secret to a scanner (ours,
//! or the one of a forge). None of them was ever a real one.

use std::process::Command;

use super::*;
use crate::package::walk::tests::fixture;

/// A token body of `count` mixed characters that is no placeholder.
fn body(count: usize) -> String {
    "q7Lm2Zr9Tb4Wk8Hd3Np6".chars().cycle().take(count).collect()
}

fn joined(parts: &[&str]) -> String {
    parts.concat()
}

fn kinds(line: &str, browser: bool) -> Vec<(&'static str, Class)> {
    scan_line(line.as_bytes(), browser)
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
    assert_eq!(kinds(&test_key, false), [("stripe-secret-key", Class::Live)], "a test key opens the test account: it is a secret too");
    let publishable = joined(&["var stripe = Stripe('", "pk_", "test_", &body(24), "');"]);
    assert_eq!(kinds(&publishable, true), [("stripe-publishable-key", Class::Public)]);
    let aws = joined(&["aws_id = ", "AK", "IA", &body(16).to_ascii_uppercase()]);
    assert_eq!(kinds(&aws, false), [("aws-access-key-id", Class::Live)]);
    let github = joined(&["token: ", "gh", "p_", &body(36)]);
    assert!(kinds(&github, false).contains(&("github-token", Class::Live)));
    let slack = joined(&["SLACK=", "xo", "xb-", "1234-5678-", &body(20)]);
    assert!(kinds(&slack, false).contains(&("slack-token", Class::Live)));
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
    assert_eq!(found, [Finding { path: "README.md".to_string(), line: 4, kind: "password", class: Class::Live, commit: None }]);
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
    assert_eq!(ScanLimits { max_findings: 0, max_history_bytes: u64::MAX, max_line_bytes: 0 }.capped(), ScanLimits { max_findings: 1, max_history_bytes: HARD_SCAN.max_history_bytes, max_line_bytes: 64 });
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
                b"'\"`=:>,(?&\\ $_.-aAsSkK0_ldefinePASSWORD"[(state % 40) as usize]
            })
            .collect();
        let _ = scan_line(&line, false);
    }
}

#[test]
fn acks_name_a_path_a_line_or_a_commit() {
    let finding = Finding { path: "README.md".to_string(), line: 4, kind: "password", class: Class::Live, commit: Some("0123456789ab".to_string()) };
    assert_eq!(finding.place(), "0123456789ab:README.md:4");
    assert!(finding.acked(&["README.md".to_string()]));
    assert!(finding.acked(&["README.md:4".to_string()]));
    assert!(finding.acked(&["0123456789ab:README.md".to_string()]));
    assert!(!finding.acked(&["README.md:5".to_string(), "other.md".to_string()]));
}

#[test]
fn the_log_scanner_reads_the_added_lines_with_their_numbers() {
    let secret = joined(&["DB_PASSWORD=", &body(8)]);
    let log = joined(&[
        "commit 0123456789abcdef0123456789abcdef01234567\n",
        "diff --git a/config.ini b/config.ini\n",
        "--- a/config.ini\n",
        "+++ b/config.ini\n",
        "@@ -3,0 +4,2 @@\n",
        "+DB_HOST=x\n",
        "+", &secret, "\n",
        "@@ -9 +10 @@\n",
        "-old\n",
        "+++ a line that starts with two plus signs\n",
        "diff --git a/.env b/.env\n",
        "new file mode 100644\n",
        "--- /dev/null\n",
        "+++ b/.env\n",
        "@@ -0,0 +1 @@\n",
        "+X=1\n",
        "commit fedcba9876543210fedcba9876543210fedcba98\n",
        "diff --git a/config.ini b/config.ini\n",
        "--- a/config.ini\n",
        "+++ /dev/null\n",
        "@@ -1,5 +0,0 @@\n",
        "-", &secret, "\n",
    ]);
    let mut scanner = LogScanner::new(ScanLimits::default());
    for line in log.as_bytes().split(|&byte| byte == b'\n') {
        scanner.line(line);
    }
    let places: Vec<(String, &str)> = scanner.history.findings.iter().map(|finding| (finding.place(), finding.kind)).collect();
    assert_eq!(places, [("0123456789ab:config.ini:5".to_string(), "password"), ("0123456789ab:.env:0".to_string(), "env-file")]);
    assert_eq!(scanner.history.commits, 2);
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "commit.gpgsign=false"]).args(args).status().expect("git is on the test machine");
    assert!(status.success(), "git {args:?}");
}

#[test]
fn the_history_scan_finds_a_secret_that_a_later_commit_removed() {
    let secret = joined(&["$key = '", "sk_", "live_", &body(24), "';\n"]);
    let dir = fixture("pkg-secrets-history", &[("pay.php", &joined(&["<?php\n", &secret]))]);
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "one"]);
    std::fs::write(dir.path().join("pay.php"), "<?php\n$key = getenv('STRIPE_KEY');\n").unwrap();
    git(dir.path(), &["commit", "-q", "-am", "two"]);
    let history = scan_history(dir.path(), ScanLimits::default()).unwrap();
    assert_eq!(history.commits, 2);
    assert_eq!(history.findings.len(), 1, "{:?}", history.findings);
    let finding = &history.findings[0];
    assert_eq!((finding.path.as_str(), finding.line, finding.kind), ("pay.php", 2, "stripe-secret-key"));
    assert_eq!(finding.commit.as_ref().map(String::len), Some(12));
    let capped = scan_history(dir.path(), ScanLimits { max_history_bytes: 64, ..ScanLimits::default() }).unwrap();
    assert!(capped.capped);
    let plain = fixture("pkg-secrets-nogit", &[("a.txt", "a")]);
    assert_eq!(scan_history(plain.path(), ScanLimits::default()).unwrap().commits, 0);
}
