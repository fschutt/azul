use std::path::PathBuf;

use azlin_sdt::{
    limits::Limits as SdtLimits,
    sitemeta::{self, Mode as SdtMode, Options},
    sitemeta_run::Program,
};

use super::*;
use crate::{
    engine::{line, Engine},
    mounts,
    plan::{Announce, Mode, RelayLink},
    testkit::{author_toml, Scratch},
};

pub(crate) fn link() -> RelayLink {
    RelayLink { socket: PathBuf::from("/var/lib/azproxy/relay/0123.sock"), user: "azl".to_string(), password: "the-password-of-the-app".to_string(), database: "wp".to_string(), port: Some(20_009), client: Some("/_azl/client.js".to_string()) }
}

fn plan_in(dir: &Path, wordpress: bool, ini: &str) -> Plan {
    let tree = dir.join("tree");
    fs::create_dir_all(tree.join("wp-includes")).unwrap();
    if wordpress {
        fs::write(tree.join("wp-load.php"), "<?php").unwrap();
        fs::write(tree.join("wp-includes/version.php"), "<?php").unwrap();
    }
    fs::write(tree.join("azrun.ini"), ini).unwrap();
    let text = author_toml("blog.test", "memory_mb = 64", "");
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &SdtLimits::default()).unwrap();
    let announce = Announce { site: "blog.test".to_string(), version: 1, dir: dir.to_path_buf(), mode: Mode::Live, secrets: vec![("APP_SECRET".to_string(), "x".to_string())], relay: Some(link()) };
    let mut plan = Plan::from_meta(&announce, &meta).unwrap();
    plan.run.command = ["php", "-c", "/app/azrun.ini", "-S", "127.0.0.1:${PORT}", "/app/router.php"].map(str::to_string).to_vec();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.2102".to_string(), sha256: format!("sha256-{}", "ab".repeat(32)) };
    plan
}

fn argv(plan: &Plan, dir: &Path, command: &[String]) -> (String, Vec<(String, String)>) {
    let secrets = mounts::write_secrets(&dir.join("run"), plan).unwrap();
    let tools = dir.join("tools");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("ab".repeat(32)), "webc").unwrap();
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools, compiler: "cranelift".to_string(), cache: dir.join("cache") };
    let line = line(&engine, plan, &[], &secrets, &dir.join("run"), Some(20_001), command).unwrap();
    (line.argv.join(" "), line.env)
}

#[test]
fn wordpress_reads_its_database_from_the_relay_and_no_file_of_it_changes() {
    let scratch = Scratch::new("wp");
    let plan = plan_in(scratch.path(), true, "; settings\nopen_basedir = /app:/data\nauto_prepend_file = /app/old prepend.php\n");
    let (words, env) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("--entrypoint php -- -d auto_prepend_file=/run/secrets/azl-prepend.php -d open_basedir=/app:/data:/run/secrets -c /app/azrun.ini -S 127.0.0.1:20001"), "{words}");
    assert!(words.contains("--env AZL_DB_HOST=127.0.0.1:20009") && words.contains("--env AZL_DB_NAME=wp") && words.contains("--env AZL_DB_USER=azl") && words.contains("--env AZL_CLIENT_JS=/_azl/client.js"), "{words}");
    assert!(!words.contains("the-password-of-the-app"), "the password is no word of the line: {words}");
    assert!(env.iter().any(|(name, value)| name == "AZL_DB_PASSWORD" && value == "the-password-of-the-app"));
    let text = fs::read_to_string(scratch.path().join("run/secrets").join(PREPEND_FILE)).unwrap();
    assert!(text.contains("'DB_ENGINE' => 'mysql'") && text.ends_with("require '/app/old prepend.php';\n") && !text.contains("the-password"), "{text}");
    assert_eq!(fs::read_to_string(scratch.path().join("run/secrets/AZL_DB_PASSWORD")).unwrap(), "the-password-of-the-app");
    // A job of the version is PHP too; another program is not.
    let (job, _) = argv(&plan, scratch.path(), &["php".to_string(), "/app/wp-cron.php".to_string()]);
    assert!(job.contains("-- -d auto_prepend_file="), "{job}");
    let (other, _) = argv(&plan, scratch.path(), &["tool".to_string(), "x".to_string()]);
    assert!(!other.contains("auto_prepend_file") && other.contains("AZL_DB_HOST"), "{other}");
}

#[test]
fn another_app_gets_the_address_and_its_settings_stay() {
    let scratch = Scratch::new("app");
    let plan = plan_in(scratch.path(), false, "open_basedir = /app\n");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("auto_prepend_file") && !words.contains("open_basedir") && words.contains("AZL_DB_HOST=127.0.0.1:20009"), "{words}");
    let mut without = plan_in(scratch.path(), true, "");
    without.relay = None;
    let (words, env) = argv(&without, scratch.path(), &without.run.command.clone());
    assert!(!words.contains("AZL_") && !words.contains("auto_prepend_file") && !env.iter().any(|(name, _)| name.starts_with("AZL_")), "a site without a database is as it was: {words}");
}

#[test]
fn the_settings_of_php_are_read_as_php_reads_them() {
    let read = |text: &str| read_settings(text);
    assert_eq!(read("auto_prepend_file = \"/a/b.php\" ; why\nopen_basedir=/app\nopen_basedir = /data\n"), Settings { prepend: Some("/a/b.php".to_string()), basedir: Some("/data".to_string()) });
    assert_eq!(read("; auto_prepend_file = /x\nauto_prepend_file =\n"), Settings::default());
    assert_eq!(read("auto_prepend_file = none"), Settings::default());
}

#[test]
fn a_wordpress_is_found_in_the_root_and_one_folder_down() {
    let scratch = Scratch::new("find");
    let dir = scratch.path().join("public");
    fs::create_dir_all(dir.join("wp-includes")).unwrap();
    assert!(!is_wordpress(scratch.path()));
    fs::write(dir.join("wp-load.php"), "").unwrap();
    fs::write(dir.join("wp-includes/version.php"), "").unwrap();
    assert!(is_wordpress(scratch.path()) && is_wordpress(&dir));
}

/// Other software than WordPress is told its database by the variables of the version: with a relay they name the relay.
#[test]
fn the_usual_variables_of_a_database_name_the_relay_whatever_the_version_says() {
    let scratch = Scratch::new("usual");
    let mut plan = plan_in(scratch.path(), false, "");
    let set = |plan: &mut Plan, vars: &[(&str, &str)]| plan.run.env = vars.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect();
    set(&mut plan, &[("DB_HOST", "db.example.org"), ("DB_PORT", "3306"), ("DB_NAME", "site"), ("DB_USER", "site"), ("APP_MODE", "live")]);
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    for expected in ["DB_HOST=127.0.0.1 ", "DB_PORT=20009 ", "DB_NAME=wp ", "DB_USER=azl ", "APP_MODE=live "] {
        assert!(words.contains(&format!("--env {expected}")), "{expected}: {words}");
    }
    assert!(!words.contains("db.example.org"), "{words}");
    set(&mut plan, &[("DB_HOST", "localhost"), ("DB_CONNECTION", "sqlite"), ("DB_DATABASE", "/data/db.sqlite"), ("DB_USERNAME", "x"), ("DATABASE_URL", "mysql://site:pw@127.0.0.1:3306/site?serverVersion=8.0")]);
    let (words, env) = argv(&plan, scratch.path(), &plan.run.command.clone());
    for expected in ["DB_HOST=127.0.0.1:20009 ", "DB_CONNECTION=mysql ", "DB_DATABASE=wp ", "DB_USERNAME=azl "] {
        assert!(words.contains(&format!("--env {expected}")), "{expected}: {words}");
    }
    assert!(!words.contains("DATABASE_URL"), "it holds a password: {words}");
    assert!(env.contains(&("DATABASE_URL".to_string(), "mysql://azl:the-password-of-the-app@127.0.0.1:20009/wp?serverVersion=8.0".to_string())), "{env:?}");
    set(&mut plan, &[("APP_MODE", "live")]);
    assert!(!argv(&plan, scratch.path(), &plan.run.command.clone()).0.contains("--env DB_"), "a version that asks for none gets none");
}
