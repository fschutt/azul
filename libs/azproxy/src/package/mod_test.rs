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
        allow: &[],
        lenient: false,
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
    let repo = fixture("pkg-repo-secret", &[("index.php", "<?php echo 1;"), ("README.md", &readme), ("vendor/lib/tests/key.txt", &format!("DB_PASSWORD={value}")), ("vendor/autoload.php", "<?php")]);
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
    let request = Request { private_dir: Some(private.path()), allow: &[], lenient: false, fix_history: true, ..request(repo.path(), None, &[], SqlMode::Text) };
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

/// The repository `fixture` in a folder, and beside it `ann`, a folder of the person with two files.
#[cfg(unix)]
fn beside_ann(what: &str) -> (azul_storage::testing::TempDir, PathBuf, PathBuf) {
    let dir = fixture(what, &[("repo/index.php", "<?php mysqli_query($c, \"SELECT a FROM t WHERE b = 1\");"), ("ann/own", "of Ann"), ("ann/browser/photo", "of Ann")]);
    let (repo, ann) = (dir.path().join("repo"), dir.path().join("ann"));
    (dir, repo, ann)
}

#[cfg(unix)]
#[track_caller]
fn ann_is_as_she_was(ann: &Path) {
    let files: Vec<String> = walk::walk(ann, WalkLimits::default()).unwrap().files.into_iter().map(|file| file.path).collect();
    assert_eq!(files, ["browser/photo", "own"]);
    for file in &files {
        assert_eq!(fs::read_to_string(ann.join(file)).unwrap(), "of Ann", "{file}");
    }
}

/// A repository brings `.azproxy` as a link to a folder of the person, or a folder in it.
#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_folder_is_refused_by_its_name() {
    for name in [".azproxy", ".azproxy/relay", ".azproxy/build"] {
        let (_dir, repo, ann) = beside_ann("pkg-link-folder");
        if name != ".azproxy" {
            fs::create_dir(repo.join(".azproxy")).unwrap();
        }
        std::os::unix::fs::symlink(&ann, repo.join(name)).unwrap();
        let failure = prepare(&request(&repo, None, &[], SqlMode::Text)).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "folder-link"), "{name}: {}", failure.message);
        assert!(failure.message.contains(&repo.join(name).display().to_string()) && failure.message.lines().count() == 1, "{}", failure.message);
        ann_is_as_she_was(&ann);
    }
}

/// A repository brings links with the names of the files that are written.
#[cfg(unix)]
#[test]
fn a_link_with_the_name_of_a_file_is_replaced_and_its_target_stays() {
    let files = [".gitignore", "report.txt", "php-review.md", "azproxy.generated.json", "relay/migration.md", "relay/mode.toml", "relay/statements.toml", "relay/statements.text.toml"];
    let (_dir, repo, ann) = beside_ann("pkg-link-file");
    fs::create_dir_all(repo.join(".azproxy/relay")).unwrap();
    for (number, name) in files.iter().enumerate() {
        // a file that is there, and one that would be made
        let to = if number % 2 == 0 { ann.join("own") } else { ann.join(format!("new-{number}")) };
        std::os::unix::fs::symlink(to, repo.join(".azproxy").join(name)).unwrap();
    }
    let outcome = prepare(&request(&repo, None, &[], SqlMode::Text));
    ann_is_as_she_was(&ann);
    // what the last run detected is read as well, so that one is a refusal
    assert_eq!(outcome.unwrap_err().code, "folder-link");
    fs::remove_file(repo.join(".azproxy/azproxy.generated.json")).unwrap();
    prepare(&request(&repo, None, &[], SqlMode::Text)).unwrap();
    ann_is_as_she_was(&ann);
    for name in files.iter().filter(|name| **name != "php-review.md") {
        assert!(fs::symlink_metadata(repo.join(".azproxy").join(name)).unwrap().is_file(), "{name}");
    }
}

/// The names in a repository are chosen by its authors. In a report no character of them is a command for the terminal.
#[cfg(unix)]
#[test]
fn a_name_in_the_repository_gives_no_command_to_the_terminal() {
    let key = ["sk_", "live_", "4eC39HqLyjWDarjtT1zdp7dcAAAA"].concat();
    let config = format!("<?php $key = '{key}';");
    let repo = fixture("pkg-control", &[("index.php", "<?php echo 1;"), ("a\u{202e}b.php", &config), ("c\u{1b}[2J\nrm -rf x.php", &config)]);
    let outcome = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    let text = report::text(&outcome);
    let is_plain = |text: &str| !text.chars().any(|c| c != '\n' && (c.is_control() || c == '\u{202e}'));
    assert!(is_plain(&text) && text.contains("a\\u{202e}b.php:1"), "{text}");
    assert!(text.contains("c\\u{1b}[2J\\u{a}rm -rf x.php: left out, a control character in the name"), "{text}");
    for file in ["report.txt", "relay/migration.md"] {
        assert!(is_plain(&fs::read_to_string(outcome.out_dir.join(file)).unwrap()), "{file}");
    }
}

#[test]
fn a_repository_that_is_no_php_site_is_refused_with_the_templates() {
    let repo = fixture("pkg-repo-static", &[("index.html", "<p>")]);
    let outcome = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    assert_eq!(outcome.refusals[0].code, "pkg-not-php");
}

#[test]
fn a_database_in_the_build_is_named() {
    let repo = fixture("pkg-repo-sqlite", &[("index.php", "<?php echo 1;"), ("data/store.db", "SQLite format 3\0rows"), ("data/notes.db", "text"), ("data/a.sqlite", "SQLite format 3\0rows")]);
    let outcome = prepare(&request(repo.path(), None, &[], SqlMode::Text)).unwrap();
    let said: Vec<&String> = outcome.warnings.iter().filter(|line| line.contains("SQLite")).collect();
    assert!(said.len() == 1 && said[0].starts_with("1 SQLite") && said[0].ends_with(": data/store.db"), "{said:?}");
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
fn a_dump_that_the_site_needs_goes_in_when_it_is_named_and_a_secret_in_it_still_refuses() {
    let files = [("index.php", "<?php"), ("shop/install.sql", "CREATE TABLE a (b INT);\n"), ("shop/other.sql", "CREATE TABLE c (d INT);\n")];
    let repo = fixture("pkg-allow-sql", &files);
    let allow = ["/shop/install.sql".to_string()];
    let outcome = prepare(&Request { allow: &allow, history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert!(outcome.build_dir.join("app/shop/install.sql").is_file() && !outcome.build_dir.join("app/shop/other.sql").exists());
    assert!(outcome.warnings.iter().any(|warning| warning.contains("--allow /PATH") && warning.ends_with("shop/other.sql")), "{:?}", outcome.warnings);
    let leak = format!("CREATE USER x IDENTIFIED BY '{}';\n", ["Zq81", "Lm2pXr"].concat());
    let repo = fixture("pkg-allow-sql-secret", &[files[0], ("shop/install.sql", &leak)]);
    let outcome = prepare(&Request { allow: &allow, history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-secret"]);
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
    assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), Vec::<&str>::new(), "what is marked does not count");
    let outcome = prepare(&Request { scan, history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-secret-scan", "pkg-secret"], "not all was read");
}

#[test]
fn how_a_person_signs_in_elsewhere_and_backups_are_in_no_build() {
    let names = [
        ".npmrc", ".netrc", ".bash_history", ".htpasswd-admin", "users.htpasswd", "auth.json", "sitemanager.xml", ".git-credentials", "dump.sql.tgz", "db.dump", "shop.mysql", "export.sql.txt", "backup.zip", "site_backup-2026.tar.gz", "error_log",
        "wp-content/updraft/backup_2026-12-01-1200_Shop_a1-db.gz", ".ssh/known_hosts", ".kube/config", ".vscode/sftp.json", ".idea/webServers.xml", "WinSCP.ini", ".mylogin.cnf", "core.1234", ".bash_profile", "terraform.tfstate",
    ];
    let mut files = vec![("index.php", "<?php echo 1;"), ("img/a.png", "x"), ("img/logo.zip", "x")];
    let paths: Vec<String> = names.iter().map(|name| format!("img/{name}")).collect();
    files.extend(paths.iter().map(|path| (path.as_str(), "harmless\n")));
    let repo = fixture("pkg-private-files", &files);
    let outcome = prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert_eq!(outcome.refusals, []);
    let left: Vec<&String> = paths.iter().filter(|path| outcome.build_dir.join("app").join(path).exists()).collect();
    assert_eq!(left, Vec::<&String>::new());
    assert!(outcome.build_dir.join("app/img/logo.zip").is_file(), "a download stays");
    assert!(outcome.warnings.iter().any(|warning| warning.starts_with(&format!("{} files are not in the build", names.len()))), "{:?}", outcome.warnings);
    let allow = ["/img/backup.zip".to_string()];
    let outcome = prepare(&Request { history: false, allow: &allow, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert!(outcome.build_dir.join("app/img/backup.zip").is_file() && !outcome.build_dir.join("app/img/db.dump").exists());
}

#[test]
fn a_key_with_a_form_of_its_own_is_one_in_a_package_too() {
    let token = ["sk_", "live_", &"q7Lm2Zr9Tb4Wk8Hd3Np6".repeat(2)].concat();
    let value = ["Zq81", "Lm2pXr"].concat();
    let key = format!("<?php\n$k = '{token}';\n");
    let password = format!("<?php\nreturn ['password' => '{value}'];\n");
    let refused = |files: &[(&str, &str)]| {
        let repo = fixture("pkg-vendor-key", files);
        prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap().refusals.iter().any(|refusal| refusal.code == "pkg-secret")
    };
    let loader = ("vendor/autoload.php", "<?php\n");
    let index = ("index.php", "<?php\n");
    assert!(refused(&[index, loader, ("vendor/acme/shop/config.php", &key)]));
    assert!(!refused(&[index, loader, ("vendor/acme/shop/test.php", &password)]), "the tests of a library");
    assert!(refused(&[index, ("shop/vendor/pay.php", &password)]), "a folder that only has the name");
}

/// A sample in the documents of a library is shown, and the key of an account that takes money is refused there too.
#[test]
fn a_test_key_in_a_package_is_listed() {
    let key = |start: &str| format!("Stripe::setApiKey(\"{start}{}\");\n", "q7Lm2Zr9Tb4Wk8Hd3Np6Xy1V");
    let codes = |readme: &str| {
        let repo = fixture("pkg-stripe", &[("index.php", "<?php\n"), ("vendor/autoload.php", "<?php\n"), ("vendor/stripe/stripe-php/README.md", readme)]);
        prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap().refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>()
    };
    assert_eq!(codes(&key(&["sk_", "test_"].concat())), Vec::<&str>::new());
    assert_eq!(codes(&key(&["sk_", "live_"].concat())), ["pkg-secret"]);
}

/// The packer refuses a file with a key, and no page needs the README of a library.
#[test]
fn a_sample_key_in_the_documents_of_a_library_stops_nothing() {
    let key = ["-----BEGIN ", "RSA PRIVATE", " KEY-----\n"].concat() + &"q7Lm2Zr9Tb4Wk8Hd3Np6Xy1V".repeat(8) + "\n";
    let repo = fixture("pkg-readme-key", &[("index.php", "<?php\n"), ("vendor/autoload.php", "<?php\n"), ("vendor/firebase/php-jwt/README.md", &key), ("vendor/firebase/php-jwt/src/a.php", "<?php\n")]);
    let outcome = prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert_eq!(outcome.refusals, []);
    let built = |path: &str| outcome.build_dir.join("app/vendor/firebase/php-jwt").join(path).exists();
    assert!(built("src/a.php") && !built("README.md"));
}

#[test]
fn backups_of_usual_tools_stay_here_and_other_archives_are_named() {
    let left = ["administrator/components/com_akeeba/backup/site-1.jpa", "files/shop.mysql.gz", "up/backwpup-1a2b-backups/2026.tar.gz", "20261201_shop_archive.zip"];
    let mut files = vec![("index.php", "<?php\n"), ("db_shop.tar.gz", "x"), ("css/a.css.gz", "x")];
    files.extend(left.iter().map(|path| (*path, "x")));
    let repo = fixture("pkg-backups", &files);
    let outcome = prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    assert!(left.iter().all(|path| !outcome.build_dir.join("app").join(path).exists()) && outcome.build_dir.join("app/css/a.css.gz").is_file());
    assert!(outcome.warnings.iter().any(|line| line.starts_with("1 archives are in the build") && line.ends_with(": db_shop.tar.gz")), "{:?}", outcome.warnings);
}

/// Where only one folder of the app is served, no run names a folder for the proxy: a person may.
#[test]
fn a_person_names_a_folder_that_the_proxy_may_send() {
    let repo = fixture("pkg-named-folder", &[("artisan", "x"), ("composer.json", r#"{"require": {"laravel/framework": "11.*"}}"#), ("vendor/autoload.php", "<?php\n"), ("bootstrap/app.php", "<?php\nreturn $app;\n"), ("public/index.php", "<?php\n"), ("public/build/a.css", "x"), ("public/up/a.php", "<?php\n")]);
    let run = || prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    let settings = run().out_dir.join("azproxy.json");
    let text = fs::read_to_string(&settings).unwrap();
    for (prefix, codes) in [("/build/", vec![]), ("/up/", vec!["pkg-old-settings"])] {
        let mut own: serde_json::Value = serde_json::from_str(&text).unwrap();
        own["routes"]["static"] = serde_json::json!([{ "prefix": prefix, "from": "tree" }]);
        fs::write(&settings, own.to_string()).unwrap();
        assert_eq!(run().refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), codes, "{prefix}");
    }
}

#[test]
fn the_rules_of_the_overlay_count() {
    let repo = fixture("pkg-overlay-rules", &[("index.php", "<?php"), ("up/a.txt", "x"), ("up/.htaccess", "Require all granted\n")]);
    let overlay = fixture("pkg-overlay-rules-over", &[("up/.htaccess", "Deny from all\n"), ("new/.htaccess", "Deny from all\n")]);
    let outcome = prepare(&Request { history: false, ..request(repo.path(), Some(overlay.path()), &[], SqlMode::Text) }).unwrap();
    assert_eq!(outcome.refusals, []);
    assert!(outcome.rules.deny.contains(&"/up/*".to_string()) && outcome.rules.deny.contains(&"/new/*".to_string()), "{:?}", outcome.rules);
}

/// An app waits until every secret that it names is set, so one without a database was closed for good.
#[test]
fn only_a_site_that_opens_a_database_is_asked_for_its_password() {
    let slim = r#"{"require": {"slim/slim": "4.*", "monolog/monolog": "*"}}"#;
    let doctrine = r#"{"require": {"slim/slim": "4.*", "doctrine/dbal": "3.*"}}"#;
    let vendor = ("vendor/autoload.php", "<?php\nfunction db() { return new PDO('x'); }\n");
    for (files, laid, asks) in [
        (vec![("index.php", "<h1>Ohne Datenbank</h1><?php echo date(\"Y\"); ?>")], None, false),
        (vec![("index.php", "<?php // the old one used mysqli and PDO\nmail('a@b.test', 'x', 'y');")], None, false),
        (vec![("index.php", "<?php\n"), ("composer.json", slim), vendor], None, false),
        (vec![("index.php", "<?php\n"), ("composer.json", doctrine), vendor], None, true),
        (vec![("index.php", "<?php\n$db = new mysqli('localhost');")], None, true),
        (vec![("index.php", "<?php\nmysql_connect('localhost');")], None, true),
        (vec![("index.php", "<?php\n$db = new \\PDO($dsn);")], None, true),
        (vec![("index.php", "<?php\n$p = getenv('DB_PASSWORD');")], None, true),
        (vec![("index.php", "<?php\n$u = $db->query('SELECT * FROM users WHERE id = ?', [1]);")], None, true),
        (vec![("index.php", "<?php\nrequire 'db.php';")], Some("<?php\n$db = new PDO($dsn);"), true),
    ] {
        let repo = fixture("pkg-database", &files);
        let overlay = laid.map(|text| fixture("pkg-database-over", &[("db.php", text)]));
        let outcome = prepare(&Request { history: false, ..request(repo.path(), overlay.as_ref().map(|dir| dir.path()), &[], SqlMode::Text) }).unwrap();
        let run = sitefile::parse(&fs::read_to_string(outcome.out_dir.join("azproxy.json")).unwrap(), env!("CARGO_PKG_VERSION")).unwrap().meta.run.unwrap();
        assert_eq!((outcome.uses_database, run.secrets.contains(&"DB_PASSWORD".to_string()), run.env.iter().any(|(name, _)| name == "DB_PASSWORD")), (asks, asks, asks), "{files:?}");
    }
}

const PASSWORD: &str = "AuthType Basic\nAuthUserFile /home/anna/.htpasswd\nRequire valid-user\n";

/// The rule is in the package itself, so the first version is closed as well.
#[test]
fn a_password_of_the_old_server_is_a_sign_in_of_the_package() {
    let repo = fixture("pkg-password", &[("index.php", "<?php"), ("kasse/index.php", "<?php echo 'BUCH';"), ("kasse/.htaccess", PASSWORD)]);
    let run = || prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    let outcome = run();
    assert_eq!((outcome.refusals.as_slice(), outcome.loud.as_slice()), (&[][..], &[][..]));
    let access = |path: &Path| sitefile::parse(&fs::read_to_string(path).unwrap(), env!("CARGO_PKG_VERSION")).unwrap().meta.access.unwrap();
    for path in [outcome.build_dir.join("azproxy.json"), outcome.out_dir.join("azproxy.json")] {
        assert_eq!((access(&path).mode, access(&path).require), (azlin_sdt::access::Mode::Passkeys, vec!["/kasse/*".to_string()]), "{path:?}");
    }
    assert!(report::text(&outcome).contains("\nSign-in: /kasse/* asked for a password on the old server (kasse/.htaccess:1)."));
    // Whoever takes the rule out of the file by hand gets no package; another mode is the owner's own choice.
    let settings = outcome.out_dir.join("azproxy.json");
    let mut own: serde_json::Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    own["access"]["mode"] = "team".into();
    fs::write(&settings, own.to_string()).unwrap();
    assert_eq!(run().refusals, []);
    own.as_object_mut().unwrap().remove("access");
    fs::write(&settings, own.to_string()).unwrap();
    let refusals = run().refusals;
    assert_eq!(refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-old-settings"]);
    assert!(refusals[0].text.contains("the old server asks for a password at /kasse/*"), "{}", refusals[0].text);
}

#[test]
fn a_copy_without_the_password_is_said_loudly() {
    let repo = fixture("pkg-password-out", &[("index.php", "<?php"), ("kasse/index.php", "<?php"), ("kasse/.htaccess", PASSWORD)]);
    let overlay = fixture("pkg-password-out-over", &[("kasse/.htaccess", "Options -Indexes\n")]);
    let run = || prepare(&Request { history: false, ..request(repo.path(), Some(overlay.path()), &[], SqlMode::Text) }).unwrap();
    let outcome = run();
    assert_eq!(outcome.refusals, []);
    assert_eq!(outcome.loud.len(), 1, "{:?}", outcome.loud);
    assert!(outcome.loud[0].contains("EVERYBODY gets /kasse/* now"), "{}", outcome.loud[0]);
    assert!(report::text(&outcome).contains("\nOPEN: kasse/.htaccess:1 asks for a password"));
    // With the line that it says, nothing is open.
    let settings = outcome.out_dir.join("azproxy.json");
    let mut own: serde_json::Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    own["access"] = serde_json::json!({ "mode": "passkeys", "require": ["/kasse/*"] });
    fs::write(&settings, own.to_string()).unwrap();
    assert_eq!(run().loud, Vec::<String>::new());
}

#[test]
fn a_second_run_follows_the_site_until_a_person_changed_the_settings() {
    let repo = fixture("pkg-second-run", &[("index.php", "<?php"), ("up/a.txt", "x"), ("img/a.png", "x")]);
    let run = || prepare(&Request { history: false, ..request(repo.path(), None, &[], SqlMode::Text) }).unwrap();
    let settings = repo.path().join(".azproxy/azproxy.json");
    let read = || fs::read_to_string(&settings).unwrap();
    let meta = |text: &str| sitefile::parse(text, "0.3.0").unwrap().meta;
    let sends_up = |text: &str| meta(text).routes.statics.iter().any(|route| route.prefix == "/up/");
    run();
    assert!(sends_up(&read()));
    fs::write(repo.path().join("up/.htaccess"), "Deny from all\n").unwrap();
    let outcome = run();
    assert_eq!(outcome.refusals, []);
    let text = read();
    assert!(!sends_up(&text) && meta(&text).routes.deny.contains(&"/up/*".to_string()), "nobody changed it, so it is written anew");
    assert_eq!(meta(&fs::read_to_string(outcome.build_dir.join("azproxy.json")).unwrap()).routes, meta(&text).routes);
    // Changed by hand, and older than the rules: named, with the line.
    let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
    old["run"]["command"].as_array_mut().unwrap().retain(|word| word != "/app/azrun-router.php");
    old["routes"]["static"].as_array_mut().unwrap().push(serde_json::json!({ "prefix": "/up/", "from": "tree" }));
    old["routes"]["deny"].as_array_mut().unwrap().iter_mut().filter(|path| **path == "/up/*").for_each(|path| *path = "/other/*".into());
    let old = serde_json::to_string_pretty(&old).unwrap();
    fs::write(&settings, &old).unwrap();
    let outcome = run();
    assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-old-settings", "pkg-old-settings"]);
    assert!(outcome.refusals[1].text.contains("/up/ by itself") && outcome.warnings.iter().any(|warning| warning.contains("do not have: /up/*")), "{:?}", outcome.warnings);
    assert_eq!(read(), old, "the file of the person stays");
    // A change that opens nothing is kept without a word.
    let own = text.replace("\"memory_mb\": 768", "\"memory_mb\": 900");
    fs::write(&settings, &own).unwrap();
    assert_eq!((run().refusals, read()), (Vec::new(), own));
}
