use std::fs;

use azlin_sdt::{sitefile, Limits as SdtLimits};

use super::*;
use crate::package::walk::tests::fixture;

const KEY: &[u8] = b"the statement key of a test site";

const SITE: [(&str, &str); 7] = [
    ("index.php", "<? include 'php/core/init.php'; ?>\n<h1><?= $t->get('title') ?></h1>\n"),
    ("account.php", "<?php\nrequire_once 'php/core/init.php';\n$u = $db->query('SELECT * FROM users WHERE email = ?', array($email));\n"),
    ("php/classes/Translation.php", "<?php\nclass T {\n function g() {\n  return $this->db->query(\"SELECT s FROM \".$this->table.\" WHERE page_id = 'GLOBAL'\");\n }\n}\n"),
    ("php/.htaccess", "Require local\n"),
    ("css/site.css", "a{}"),
    ("img/logo.svg", "<svg/>"),
    ("_htaccess", "ExpiresByType text/css \"access plus 1 year\"\n"),
];

fn request<'a>(repo: &'a Path, overlay: Option<&'a Path>, secret_ok: &'a [String], sql: SqlMode) -> Request<'a> {
    Request {
        repo,
        host: "old.example.test",
        overlay,
        secret_ok,
        sql,
        engine: BackendKind::MySql,
        site_key: KEY,
        walk: WalkLimits::default(),
        scan: ScanLimits::default(),
        history: true,
        private_dir: None,
        filter_repo: false,
        fix_history: false,
    }
}

#[test]
fn a_raw_php_site_is_detected_and_its_build_is_written() {
    let repo = fixture("pkg-repo", &SITE);
    let overlay = fixture("pkg-overlay", &[("php/core/init.php", "<?php\n$db = new PDO('mysql:host=127.0.0.1;dbname=m4p', 'm4p', getenv('DB_PASSWORD'));\n")]);
    let outcome = prepare(&request(repo.path(), Some(overlay.path()), &[], SqlMode::Text)).unwrap();
    assert_eq!(outcome.refusals, [], "{}", report::text(&outcome));
    assert_eq!(outcome.detection.framework, Framework::RawPhp);
    assert_eq!(outcome.rules.deny, ["/php/*"]);
    assert_eq!(outcome.sites.len(), 2);
    assert_eq!(outcome.planner.entries.len(), 1);
    assert!(outcome.warnings.iter().any(|warning| warning.contains("_htaccess: not active")));
    let build = &outcome.build_dir;
    for path in ["azproxy.json", ".azproxy-build", "app/index.php", "app/php/core/init.php", "app/azrun.ini", "app/css/site.css"] {
        assert!(build.join(path).is_file(), "{path}");
    }
    assert_eq!(fs::read_to_string(build.join("app/account.php")).unwrap(), SITE[1].1, "the text mode leaves the SQL as it is");
    let ini = fs::read_to_string(build.join("app/azrun.ini")).unwrap();
    assert!(ini.contains("short_open_tag = On") && ini.ends_with("\nauto_prepend_file = /app/azrun-prepend.php\n"), "{ini}");
    let sdt = fs::read_to_string(build.join("azproxy.json")).unwrap();
    let meta = sitefile::parse(&sdt, env!("CARGO_PKG_VERSION")).unwrap().meta;
    assert_eq!(meta.package.browser_baseline, Some(vec!["es2020".to_string()]));
    let script = azlin_sdt::browser_check::script(&["es2020"]);
    let name = azlin_sdt::browser_check::file_name(&script);
    assert_eq!(fs::read_to_string(build.join("app").join(&name)).unwrap(), script, "the script is in the docroot");
    let prepend = fs::read_to_string(build.join("app/azrun-prepend.php")).unwrap();
    assert!(prepend.contains(&format!("'<script src=\"/{name}\" integrity=\"{}\" defer></script>'", azlin_sdt::browser_check::hash_source(&script))), "{prepend}");
    assert!(sdt.contains("\"/azrun-*\""), "the prepend file is not served");
    assert!(sdt.contains("\"prefix\": \"/css/\"") && sdt.contains("\"prefix\": \"/img/\""));
    let out = &outcome.out_dir;
    let manifest = fs::read_to_string(out.join("relay/statements.toml")).unwrap();
    assert!(!manifest.contains("SELECT") && manifest.contains("handle = "));
    assert!(fs::read_to_string(out.join("relay/statements.text.toml")).unwrap().contains("SELECT * FROM users WHERE email = ?"));
    let migration = fs::read_to_string(out.join("relay/migration.md")).unwrap();
    assert!(migration.contains("SELECT s FROM {$this->table} WHERE page_id = 'GLOBAL'"), "{migration}");
    assert!(fs::read_to_string(out.join(".gitignore")).unwrap().contains("relay/statements.text.toml"));
    assert!(out.join("report.txt").is_file());
    let repo_files: Vec<String> = walk::walk(repo.path(), WalkLimits::default()).unwrap().files.into_iter().map(|file| file.path).collect();
    assert_eq!(repo_files.len(), SITE.len(), "the repository itself is not changed");
}

#[test]
fn the_edited_file_is_kept_and_one_of_before_is_taken_over() {
    let repo = fixture("pkg-repo-edited", &[("index.php", "<?php echo 1;")]);
    let first = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    let edited = first.out_dir.join("azproxy.json");
    let text = fs::read_to_string(&edited).unwrap();
    assert_eq!(text, fs::read_to_string(first.out_dir.join("azproxy.generated.json")).unwrap());
    fs::write(&edited, text.replacen("\"memory_mb\": 768", "\"memory_mb\": 900", 1)).unwrap();
    let second = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    let memory = |outcome: &Outcome| sitefile::parse(&fs::read_to_string(outcome.build_dir.join("azproxy.json")).unwrap(), "0.3.0").unwrap().meta.run.unwrap().limits.memory_mb;
    assert_eq!(memory(&second), 900, "what the person wrote is packaged");
    assert!(fs::read_to_string(second.out_dir.join("azproxy.generated.json")).unwrap().contains("\"memory_mb\": 768"));
    // An .azproxy/ of before has the edited text as sdt.toml.
    let old = sitefile::parse(&text, "0.3.0").unwrap().signed.replacen("memory_mb = 768", "memory_mb = 800", 1);
    fs::remove_file(&edited).unwrap();
    fs::write(second.out_dir.join("sdt.toml"), &old).unwrap();
    let third = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    assert_eq!(memory(&third), 800);
    assert!(third.warnings.iter().any(|warning| warning.contains("azproxy.json is new: it says what sdt.toml says")), "{:?}", third.warnings);
    fs::write(&edited, text.replacen("\"memory_mb\"", "\"memory\"", 1)).unwrap();
    let failure = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap_err();
    assert!(failure.message.contains("azproxy.json line ") && failure.message.contains("run.limits.memory: the key memory is not known here"), "{}", failure.message);
}

#[test]
fn the_handles_mode_rewrites_and_refuses_what_is_put_together_at_run_time() {
    let repo = fixture("pkg-repo-handles", &SITE);
    let overlay = fixture("pkg-overlay-handles", &[("php/core/init.php", "<?php\n")]);
    let outcome = prepare(&request(repo.path(), Some(overlay.path()), &[], SqlMode::Handles)).unwrap();
    let codes: Vec<&str> = outcome.refusals.iter().map(|refusal| refusal.code).collect();
    assert_eq!(codes, ["pkg-sql-dynamic"]);
    assert!(!outcome.build_dir.exists(), "nothing is built when something is refused");
    assert!(outcome.out_dir.join("report.txt").is_file());
    let only_literal = fixture("pkg-repo-literal", &[SITE[1], ("php/core/init.php", "<?php\n")]);
    let outcome = prepare(&request(only_literal.path(), None, &[], SqlMode::Handles)).unwrap();
    assert_eq!(outcome.refusals, []);
    let account = fs::read_to_string(outcome.build_dir.join("app/account.php")).unwrap();
    assert!(account.contains(&format!("$db->query('CALL az_{}(?)', array($email))", outcome.planner.entries[0].handle)), "{account}");
}

#[test]
fn a_missing_include_is_refused_until_the_overlay_gives_it() {
    let repo = fixture("pkg-repo-missing", &SITE);
    let outcome = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    let missing = outcome.refusals.iter().find(|refusal| refusal.code == "pkg-missing-include").unwrap();
    assert!(missing.text.starts_with("php/core/init.php is included by 2 files"), "{}", missing.text);
}

#[test]
fn a_live_secret_is_refused_with_the_ways_out_and_a_mark_lets_it_through() {
    let value: String = "Zq81Lm2pXr".to_string();
    let readme = format!("# Setup\n\nDB_HOST=127.0.0.1\nDB_PASSWORD={value}\n");
    let repo = fixture("pkg-repo-secret", &[("index.php", "<?php echo 1;"), ("README.md", &readme), ("vendor/lib/tests/key.txt", &format!("DB_PASSWORD={value}"))]);
    let outcome = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    let secret = outcome.refusals.iter().find(|refusal| refusal.code == "pkg-secret").unwrap();
    assert_eq!(secret.text, "1 secrets that look live: README.md:4 (password)");
    assert!(secret.fix.contains("getenv(NAME)") && secret.fix.contains("the report has the commands") && secret.fix.contains("--secret-ok PATH:LINE"));
    assert!(outcome.warnings.iter().any(|warning| warning.starts_with("1 secret-like findings in files of a package manager")));
    let report = fs::read_to_string(outcome.out_dir.join("report.txt")).unwrap();
    assert!(report.contains("LIVE    README.md:4 password (working tree)"), "{report}");
    assert!(!report.contains(&value), "the report never holds the value");
    let marked = ["README.md:4".to_string()];
    let outcome = prepare(&request(repo.path(), None, &marked, SqlMode::Text)).unwrap();
    assert!(outcome.refusals.iter().all(|refusal| refusal.code != "pkg-secret"));
}

#[test]
fn a_secret_in_the_history_gets_the_clean_up_commands_and_fix_history_writes_them() {
    let token = ["sk_", "live_", &"q7Lm2Zr9Tb4Wk8Hd3Np6".repeat(2)].concat();
    let repo = fixture("pkg-repo-history", &[("index.php", "<?php echo 1;"), ("pay.php", &["<?php\n$k = '", &token, "';\n"].concat())]);
    let git = crate::package::history::tests::git;
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "one"]);
    fs::write(repo.path().join("pay.php"), "<?php\n$k = getenv('STRIPE_SECRET');\n").unwrap();
    git(repo.path(), &["commit", "-q", "-am", "two"]);
    let private = fixture("pkg-repo-history-private", &[]);
    let request = Request { private_dir: Some(private.path()), fix_history: true, ..request(repo.path(), None, &[], SqlMode::Text) };
    let outcome = prepare(&request).unwrap();
    let secret = outcome.refusals.iter().find(|refusal| refusal.code == "pkg-secret").unwrap();
    assert!(secret.text.contains(":pay.php:2 (stripe-secret-key)"), "{}", secret.text);
    let stats = outcome.history.as_ref().unwrap();
    assert_eq!((stats.commits, stats.blobs), (2, 3));
    let report = fs::read_to_string(outcome.out_dir.join("report.txt")).unwrap();
    for part in ["(history: added in ", "History: 2 commits, 3 distinct blobs", "1. Rotate first", "3. Rewrite the history", "git filter-branch", "fix-history.sh for review"] {
        assert!(report.contains(part), "{part} in:\n{report}");
    }
    assert!(!report.contains("2. Take it out of the tree"), "the tree holds no secret any more");
    let script_path = outcome.fix_script.as_ref().unwrap();
    let script = fs::read_to_string(script_path).unwrap();
    assert!(script.contains("filter-branch") && script.contains("exit 1"));
    assert!(fs::read_to_string(outcome.out_dir.join(".gitignore")).unwrap().contains("fix-history.sh"));
    for text in [&report, &script] {
        assert!(!text.contains(&token), "a value is printed");
    }
    assert!(fs::read_to_string(private.path().join("values.txt")).unwrap().contains(&token), "the value is only in the private file");
}

#[test]
fn a_build_folder_that_azproxy_did_not_write_is_never_removed() {
    let repo = fixture("pkg-repo-foreign", &[("index.php", "<?php echo 1;"), (".azproxy/build/mine.txt", "keep")]);
    let failure = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap_err();
    assert_eq!(failure.code, "pkg-build-folder");
    assert!(repo.path().join(".azproxy/build/mine.txt").is_file());
}

#[test]
fn a_repository_that_is_no_php_site_is_refused_with_the_templates() {
    let repo = fixture("pkg-repo-static", &[("index.html", "<p>")]);
    let outcome = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    assert_eq!(outcome.refusals[0].code, "pkg-not-php");
}

/// The names in a finished file, and whether any entry holds `value`.
fn entries_of(file: &Path) -> Vec<String> {
    let source = azlin_sdt::source::FileSource::open(file).unwrap();
    azlin_sdt::zip::open(&source, &SdtLimits::default()).unwrap().entries.into_iter().map(|entry| entry.name).collect()
}

/// What nobody wants on a server, in a sub folder: the name, and whether git has it.
const LEFT_BEHIND: [&str; 9] = [".env.local", ".env.production", ".env", "config.bak", "index.php~", "dump.sql", "wp-config.php.old", "dump.sql.gz", ".git/config"];

#[test]
fn env_files_copies_dumps_and_repositories_are_in_no_build_and_a_secret_in_them_refuses() {
    let value = ["Zq81", "Lm2pXr"].concat();
    let token = ["sk_", "live_", &"q7Lm2Zr9Tb4Wk8Hd3Np6".repeat(2)].concat();
    let secret = format!("DB_PASSWORD={value}\nSTRIPE={token}\n");
    // Once in a folder that the proxy sends itself, once beside scripts. Git ignores the .env files, as it should, and has the rest.
    for (folder, neighbour) in [("assets", ("assets/site.css", "a{}")), ("lib/shop", ("lib/shop/cart.php", "<?php\n"))] {
        for name in LEFT_BEHIND {
            let path = format!("{folder}/{name}");
            let base = [("index.php", "<?php echo 1;"), neighbour, (".gitignore", ".env*\n")];
            let git = crate::package::history::tests::git;

            // With a secret in it: refused, and the finding is live, not only listed.
            let mut files = base.to_vec();
            files.push((path.as_str(), secret.as_str()));
            let repo = fixture("pkg-left-behind", &files);
            git(repo.path(), &["init", "-q"]);
            git(repo.path(), &["add", "-A"]);
            git(repo.path(), &["commit", "-q", "-m", "one"]);
            let outcome = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
            let found: Vec<&Finding> = outcome.secrets.iter().filter(|finding| finding.path == path).collect();
            assert!(found.iter().all(|finding| finding.class == SecretClass::Live), "{path}: {found:?}");
            if name == ".git/config" {
                assert!(outcome.warnings.iter().any(|warning| warning.starts_with(&format!("{folder}/.git: left out"))), "{:?}", outcome.warnings);
            } else {
                assert!(found.iter().any(|finding| finding.kind == "stripe-secret-key"), "{path}: {found:?}");
                assert!(outcome.refusals.iter().any(|refusal| refusal.code == "pkg-secret"), "{path}");
                assert!(!outcome.build_dir.exists(), "{path}");
            }

            // Marked as public, or without a secret: packaged, and not in the file.
            let marks = [path.clone()];
            for (text, marks) in [(secret.as_str(), &marks[..]), ("a harmless line\n", &marks[..])] {
                let mut files = base.to_vec();
                files.push((path.as_str(), text));
                let repo = fixture("pkg-left-behind-marked", &files);
                let outcome = prepare(&Request { history: false, ..request(repo.path(), None, marks, SqlMode::Text) }).unwrap();
                assert_eq!(outcome.refusals, [], "{path}");
                let home = fixture("pkg-left-behind-home", &[]);
                let out = home.path().join("site.sdt");
                package_folder(&Home::new(home.path().join("home")), &FolderRequest { folder: &outcome.build_dir, out: &out, version: None, allow: &[], now: 1_800_000_000, valid_days: None, php: PhpRequest::default() }, &SdtLimits::default(), &mut OsRng).unwrap_or_else(|failure| panic!("{path}: {}", failure.message));
                let entries = entries_of(&out);
                assert!(entries.iter().any(|entry| entry.ends_with(neighbour.0)) && entries.iter().any(|entry| entry.ends_with("/index.php")), "{entries:?}");
                let last = name.rsplit('/').next().unwrap();
                assert!(!entries.iter().any(|entry| entry.ends_with(&path) || entry.contains(&format!("{folder}/{last}")) || entry.contains("/.git/")), "{path} is in {entries:?}");
                assert!(!fs::read(&out).unwrap().windows(token.len()).any(|window| window == token.as_bytes()));
            }
        }
    }
}

#[test]
fn a_scan_that_ends_at_its_cap_refuses_and_words_do_not_end_it() {
    let value = ["Zq81", "Lm2pXr"].concat();
    let words = "{token: \"keyword.operator\"}\n".repeat(400);
    let settings = format!("<?php\n$db_password = '{value}';\n");
    let scan = ScanLimits { max_findings: 20, ..ScanLimits::default() };
    let repo = fixture("pkg-many-words", &[("index.php", "<?php"), ("ace/modes.js", &words), ("ace/more.js", &words), ("includes/config.php", &settings)]);
    let outcome = prepare(&Request { scan, history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert_eq!(outcome.refusals.iter().map(|refusal| (refusal.code, refusal.text.as_str())).collect::<Vec<_>>(), [("pkg-secret", "1 secrets that look live: includes/config.php:2 (password)")]);
    let many: Vec<(String, String)> = (0..30).map(|at| (format!("conf/a{at:02}.ini"), format!("password = {value}\n"))).collect();
    let mut files: Vec<(&str, &str)> = many.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    files.push(("index.php", "<?php"));
    let repo = fixture("pkg-many-secrets", &files);
    let marks: Vec<String> = many.iter().map(|(path, _)| path.clone()).collect();
    let outcome = prepare(&Request { scan, history: false, ..request(repo.path(), None, &marks, SqlMode::Text) }).unwrap();
    assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-secret-scan"], "all that was read is marked, and not all was read");
}
