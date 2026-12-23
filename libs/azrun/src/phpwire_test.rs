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

pub(crate) fn plan_in(dir: &Path, wordpress: bool, ini: &str) -> Plan {
    let tree = dir.join("tree");
    fs::create_dir_all(tree.join("wp-includes")).unwrap();
    if wordpress {
        fs::write(tree.join("wp-load.php"), "<?php").unwrap();
        fs::write(tree.join("wp-includes/version.php"), "<?php").unwrap();
    }
    fs::write(tree.join("azrun.ini"), ini).unwrap();
    let text = author_toml("blog.test", "memory_mb = 64", "");
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &SdtLimits::default()).unwrap();
    let announce = Announce { site: "blog.test".to_string(), version: 1, dir: dir.to_path_buf(), mode: Mode::Live, secrets: vec![("APP_SECRET".to_string(), "x".to_string())], relay: Some(link()), outside: None, apart: false };
    let mut plan = Plan::from_meta(&announce, &meta).unwrap();
    plan.run.command = ["php", "-c", "/app/azrun.ini", "-S", "127.0.0.1:${PORT}", "/app/router.php"].map(str::to_string).to_vec();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.2102".to_string(), sha256: format!("sha256-{}", "ab".repeat(32)) };
    plan
}

/// The words of the line, and the file with the variables that hold a secret.
fn argv(plan: &Plan, dir: &Path, command: &[String]) -> (String, String) {
    let secrets = mounts::write_secrets(&dir.join("run"), plan).unwrap();
    let tools = dir.join("tools");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("ab".repeat(32)), "webc").unwrap();
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools, compiler: "cranelift".to_string(), cache: dir.join("cache") };
    let line = line(&engine, plan, &[], &secrets, &dir.join("run"), Some(20_001), command).unwrap();
    let file = line.argv.iter().position(|word| word == "--env-file").and_then(|at| line.argv.get(at + 1));
    (line.argv.join(" "), file.map(|file| fs::read_to_string(file).unwrap()).unwrap_or_default())
}

#[test]
fn wordpress_reads_its_database_from_the_relay_and_no_file_of_it_changes() {
    let scratch = Scratch::new("wp");
    let plan = plan_in(scratch.path(), true, "; settings\nopen_basedir = /app:/data\nauto_prepend_file = /app/old prepend.php\n");
    let (words, env) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("--entrypoint php -- -d opcache.memory_consumption=128 -d opcache.interned_strings_buffer=24 -d opcache.max_accelerated_files=20000 -c /app/azrun.ini -S 127.0.0.1:20001 -d auto_prepend_file=/run/secrets/azl-prepend.php -d open_basedir=/app:/data:/run/secrets /run/secrets/azl-router.php"), "{words}");
    assert!(words.contains("--env AZL_DB_HOST=127.0.0.1:20009") && words.contains("--env AZL_DB_NAME=wp") && words.contains("--env AZL_DB_USER=azl") && words.contains("--env AZL_CLIENT_JS=/_azl/client.js"), "{words}");
    assert!(!words.contains("the-password-of-the-app"), "the password is no word of the line: {words}");
    assert!(env.lines().any(|line| line == "AZL_DB_PASSWORD=\"the-password-of-the-app\""), "{env}");
    let text = fs::read_to_string(scratch.path().join("run/secrets").join(PREPEND_FILE)).unwrap();
    assert!(text.contains("'DB_ENGINE' => 'mysql'") && text.ends_with("require '/app/old prepend.php';\n") && !text.contains("the-password"), "{text}");
    assert!(text.contains("error_log(sprintf('the database cannot be reached: error %d, %s'"), "the log names what a visitor does not see: {text}");
    assert_eq!(fs::read_to_string(scratch.path().join("run/secrets/AZL_DB_PASSWORD")).unwrap(), "the-password-of-the-app");
    // A job of the version is PHP too; another program is not.
    let (job, _) = argv(&plan, scratch.path(), &["php".to_string(), "/app/wp-cron.php".to_string()]);
    assert!(job.contains(" -d auto_prepend_file="), "{job}");
    let (other, _) = argv(&plan, scratch.path(), &["tool".to_string(), "x".to_string()]);
    assert!(!other.contains("auto_prepend_file") && other.contains("AZL_DB_HOST"), "{other}");
}

#[test]
fn another_app_gets_the_address_and_its_settings_stay() {
    let scratch = Scratch::new("app");
    let plan = plan_in(scratch.path(), false, "open_basedir = /app\n");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("auto_prepend_file") && !words.contains("open_basedir") && words.contains("AZL_DB_HOST=127.0.0.1:20009"), "{words}");
    assert_eq!(prepend_for(&plan), None, "PHP may not read the folder of the file, and the list is there for a reason");
    let mut without = plan_in(scratch.path(), true, "");
    without.relay = None;
    let (words, env) = argv(&without, scratch.path(), &without.run.command.clone());
    assert!(!words.contains("AZL_") && !words.contains("auto_prepend_file") && !env.contains("AZL_"), "a site without a database is as it was: {words}");
}

#[test]
fn the_settings_of_php_are_read_as_php_reads_them() {
    let read = |text: &str| read_settings(text);
    assert_eq!(read("auto_prepend_file = \"/a/b.php\" ; why\nopen_basedir=/app\nopen_basedir = /data\n"), Settings { prepend: Some("/a/b.php".to_string()), basedir: Some("/data".to_string()), ..Settings::default() });
    assert_eq!(read("; auto_prepend_file = /x\nauto_prepend_file =\n"), Settings::default());
    assert_eq!(read("auto_prepend_file = none"), Settings::default());
}

/// The settings of a server come from the runner, whatever version of azproxy made the package, and a value of the version stays.
#[test]
fn php_gets_a_cache_that_grows_and_no_second_list_of_the_folders() {
    let scratch = Scratch::new("tuned");
    let run = scratch.path().join("run");
    fs::create_dir_all(&run).unwrap();
    let plan = |ini: &str, memory: u64| {
        let mut plan = plan_in(scratch.path(), true, ini);
        plan.run.limits.memory_mb = memory;
        plan
    };
    let words = |ini: &str, serves: bool| {
        let plan = plan(ini, 1024);
        tuned(plan.run.command.clone(), &plan, &run, serves).join(" ")
    };
    let all = words("open_basedir = /app:/data:/tmp:/run/secrets\nopcache.enable_cli = 1\n", true);
    assert!(all.starts_with("php -d open_basedir= -d session.save_path=/run/sessions -d opcache.memory_consumption=128 -d opcache.interned_strings_buffer=24 -d opcache.max_accelerated_files=20000 -c /app/azrun.ini -S "), "{all}");
    // A list that keeps PHP out of a folder of the app or of the secrets, or a folder that only begins with the same letters, is no repetition.
    for narrow in ["open_basedir = /app:/data\n", "open_basedir = /app/wp-includes:/data:/run\n", "open_basedir = /ap:/data:/run\n", "open_basedir = :\n"] {
        assert!(!words(narrow, true).contains("open_basedir"), "{narrow}");
    }
    let job = words("open_basedir = /app:/data:/run/secrets/\n", false);
    assert!(job.starts_with("php -d open_basedir= -c "), "a job runs each file once: {job}");
    assert_eq!(tuned(vec!["tool".to_string()], &plan("", 1024), &run, true), ["tool"]);
    // A size that the version says itself stays, and so does the one of an app that may hold no more. The strings lie inside the cache.
    let own = "opcache.memory_consumption = 16\n";
    assert_eq!(grow(&plan(own, 1024), &run, 128), None);
    assert!(words(own, true).starts_with("php -d session.save_path=/run/sessions -d opcache.max_accelerated_files=20000 -c "), "{}", words(own, true));
    assert_eq!(grow(&plan("", 512), &run, 128), None);
    // Each size is there for the next start, up to a quarter of what the app may hold; asked again before that start it is the same.
    assert_eq!((grow(&plan("", 1024), &run, 128), grow(&plan("", 1024), &run, 128)), (Some(256), Some(256)));
    assert!(words("", true).contains("memory_consumption=256 -d opcache.interned_strings_buffer=48"));
    assert_eq!((grow(&plan("", 1024), &run, 256), grow(&plan("", 1400), &run, 256), grow(&plan("", 8192), &run, 350)), (None, Some(350), Some(512)));
    assert!(words("", true).contains("memory_consumption=256"), "the version may hold less now");
    forget_size(&run);
    assert_eq!(cache_mb(&plan("", 1024), &run), 128);
}

/// PHP reads more files than the runner does; what such a file says is not known, so nothing is laid over it.
#[test]
fn what_the_runner_cannot_read_stays_as_php_reads_it() {
    let scratch = Scratch::new("unread");
    let run = scratch.path().join("run");
    let wide = "open_basedir = /app:/data:/run\nopcache.memory_consumption = 200\n";
    let plan = plan_in(scratch.path(), true, wide);
    let with = |command: &[&str]| tuned(command.iter().map(|word| (*word).to_string()).collect(), &plan, &run, true).join(" ");
    let known = "php -d open_basedir= -d session.save_path=/run/sessions -d opcache.max_accelerated_files=20000 -c ";
    assert_eq!(with(&["php", "-c", "/app/azrun.ini"]), format!("{known}/app/azrun.ini"));
    assert_eq!(with(&["php", "-c", "azrun.ini"]), format!("{known}azrun.ini"), "a path from the working folder on");
    for unknown in [&["php", "-c", "/app", "x.php"][..], &["php", "-c", "/etc/php.ini"], &["php", "-c", "/app/../x.ini"], &["php", "-c/app/azrun.ini"], &["php", "-c"]] {
        assert_eq!(with(unknown), unknown.join(" "));
    }
    fs::write(plan.tree.join("own.ini"), "session.save_path = /data/sessions\n").unwrap();
    assert!(!with(&["php", "-c", "/app/own.ini"]).contains("session."), "the version has a folder for its sessions");
    fs::write(plan.tree.join("latin.ini"), b"; f\xfcr\nopcache.memory_consumption = 200\n").unwrap();
    assert!(!with(&["php", "-c", "/app/latin.ini"]).contains("memory_consumption"));
    for own in [&["php", "-d", "opcache.memory_consumption=16", "x.php"][..], &["php", "-dopcache.memory_consumption=16", "x.php"]] {
        assert!(!with(own).contains("=128") && !with(own).contains("interned"), "{}", with(own));
    }
    // A job reads its own settings file, and a list there that is narrower than the one of the app stays.
    fs::write(plan.tree.join("job.ini"), "open_basedir = /app/jobs\n").unwrap();
    let job = tuned(["php", "-c", "/app/job.ini", "job.php"].map(str::to_string).to_vec(), &plan, &run, false);
    assert_eq!(job.join(" "), "php -c /app/job.ini job.php");
    fs::write(plan.tree.join("parts.ini"), "open_basedir = /app/jobs\n[PATH=/app]\nopen_basedir = /app:/data:/run\n").unwrap();
    assert!(!with(&["php", "-c", "/app/parts.ini"]).contains("open_basedir"));
}

/// The words of the file that PHP reads and of the runner are the same.
#[test]
fn the_file_answers_the_question_of_the_health_check() {
    assert!(PROBE.contains(&format!("HTTP_{}", PROBE_HEADER.to_uppercase().replace('-', "_"))) && PROBE.contains(&format!("header('{FULL_HEADER}: full')")));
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
    assert!(env.lines().any(|line| line == "DATABASE_URL=\"mysql://azl:the-password-of-the-app@127.0.0.1:20009/wp?serverVersion=8.0\""), "{env}");
    set(&mut plan, &[("APP_MODE", "live")]);
    assert!(!argv(&plan, scratch.path(), &plan.run.command.clone()).0.contains("--env DB_"), "a version that asks for none gets none");
}

/// An app that only has the ways out, and no database behind the relay.
fn with_mail(dir: &Path, wordpress: bool) -> Plan {
    let mut plan = plan_in(dir, wordpress, "");
    plan.relay = None;
    let mail = crate::outside::DoorLink { socket: PathBuf::from("/x/mail.sock"), user: "v1".to_string(), password: "password-of-the-door".to_string(), port: Some(20_010) };
    plan.outside = Some(crate::outside::Outside { mail, hosts: None });
    plan
}

#[test]
fn wordpress_sends_its_mail_through_the_door_without_a_database_too() {
    let scratch = Scratch::new("wp-mail");
    let plan = with_mail(scratch.path(), true);
    let (words, env) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("--env SMTP_HOST=127.0.0.1") && words.contains("--env SMTP_PORT=20010") && words.contains("--env SMTP_USER=v1") && words.contains("auto_prepend_file="), "{words}");
    assert!(!words.contains("password-of-the-door") && env.contains("SMTP_PASSWORD=\"password-of-the-door\""), "{words}");
    assert_eq!(fs::read_to_string(scratch.path().join("run/secrets/SMTP_PASSWORD")).unwrap(), "password-of-the-door");
    let text = prepend_for(&plan).unwrap();
    assert!(text.contains("phpmailer_init") && text.contains("'DISALLOW_FILE_MODS' => true") && !text.contains("'DB_ENGINE' => 'mysql'"), "{text}");
    assert_eq!(text.matches("<?php").count(), 1, "one file of PHP: {text}");
    assert!(!may_have_workers(&plan), "it has the file of the runner, and its database is a SQLite file");
    // Another app has the names and no file; it is nobody's business how it sends its mails.
    let other = with_mail(&scratch.path().join("other"), false);
    assert_eq!(prepend_for(&other), None);
}

/// PHP takes the last word for a setting: the ones of the runner stand behind the ones of the command, and the start file of the command runs.
#[test]
fn a_command_that_names_its_own_folders_or_start_file_has_ours_as_well() {
    let scratch = Scratch::new("wp-own");
    let mut plan = with_mail(scratch.path(), true);
    plan.run.command = ["php", "-d", "open_basedir=/app:/data", "-dauto_prepend_file=/app/first's.php", "-S", "127.0.0.1:1", "router.php"].map(str::to_string).to_vec();
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    let end = "-S 127.0.0.1:1 -d auto_prepend_file=/run/secrets/azl-prepend.php -d open_basedir=/app:/data:/run/secrets /run/secrets/azl-router.php";
    assert!(words.ends_with(end), "{words}");
    assert!(prepend_for(&plan).unwrap().ends_with("require '/app/first\\'s.php';\n"), "{:?}", prepend_for(&plan));
    // The word of a job for another start file stays the last one, and PHP may still read ours.
    let job = ["php", "-d", "auto_prepend_file=/app/job.php", "x.php"].map(str::to_string);
    let (words, _) = argv(&plan, scratch.path(), &job);
    assert!(words.find("azl-prepend.php").unwrap() < words.find("/app/job.php").unwrap() && words.ends_with(" x.php"), "{words}");
    let (words, _) = argv(&plan, scratch.path(), &["php", "-c", "/etc/php.ini", "x.php"].map(str::to_string));
    assert!(!words.contains("azl-prepend.php"), "nobody knows what that file says: {words}");
}

/// Where the site keeps its plugins, WordPress may write them.
#[test]
fn a_site_that_keeps_its_plugins_goes_on_changing_them() {
    let scratch = Scratch::new("wp-kept");
    let mut plan = with_mail(scratch.path(), true);
    let mut mount = plan.run.mounts.iter().find(|mount| matches!(mount.source, MountSource::Persist { .. })).cloned().unwrap();
    mount.guest = "/app/wp-content/plugins".to_string();
    plan.run.mounts.push(mount);
    let text = prepend_for(&plan).unwrap();
    assert!(text.contains("phpmailer_init") && !text.contains("'DISALLOW_FILE_MODS' => true"), "{text}");
}

/// The hosts that a version names: WordPress asks its proxy for them, and PHP knows the authorities that sign for them.
#[test]
fn an_app_with_hosts_finds_the_proxy_and_the_authorities() {
    let scratch = Scratch::new("wp-hosts");
    let mut plan = with_mail(scratch.path(), true);
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("curl.cainfo") && !words.contains("AZL_HOSTS") && !words.contains("SSL_CERT_FILE") && !prepend_for(&plan).unwrap().contains("WP_PROXY_HOST'"), "{words}");
    let door = crate::outside::DoorLink { socket: PathBuf::from("/x/hosts.sock"), user: "v1".to_string(), password: "the-other-password".to_string(), port: Some(20_011) };
    plan.outside.as_mut().unwrap().hosts = Some(crate::outside::Hosts { door, names: vec!["api.stripe.com".to_string()] });
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    for expected in ["-d curl.cainfo=/run/secrets/azl-authorities.pem ", "-d openssl.cafile=/run/secrets/azl-authorities.pem ", "--env AZL_HOSTS=api.stripe.com ", "--env NO_PROXY=127.0.0.1,localhost ", "--env SSL_CERT_FILE=/run/secrets/azl-authorities.pem "] {
        assert!(words.contains(expected), "{expected}: {words}");
    }
    assert!(!words.contains("the-other-password"), "{words}");
    assert!(prepend_for(&plan).unwrap().contains("'WP_PROXY_HOST'"));
    assert!(fs::read_to_string(scratch.path().join("run/secrets/azl-authorities.pem")).unwrap().contains("BEGIN CERTIFICATE"));
    // A version that names a list of its own keeps it.
    plan.run.command.splice(1..1, ["-d".to_string(), "curl.cainfo=/app/own.pem".to_string()]);
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("curl.cainfo=/run/secrets") && words.contains("openssl.cafile=/run/secrets/azl-authorities.pem"), "{words}");
}

/// Several processes write the same file only where the file has locks, and in the engine none has.
#[test]
fn only_wordpress_on_the_database_of_the_relay_may_have_workers() {
    let scratch = Scratch::new("many");
    let mut plan = plan_in(scratch.path(), true, "open_basedir = /app:/data:/run/secrets\n");
    assert!(may_have_workers(&plan));
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("/sessions:/run/sessions") && words.contains("-d session.save_path=/run/sessions"), "{words}");
    plan.relay = None;
    assert!(!may_have_workers(&plan), "its database is a SQLite file");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("sessions"), "{words}");
    // PHP cannot reach the folder that all processes share, and the version names none of its own.
    let scratch = Scratch::new("many-sessions");
    assert!(!may_have_workers(&plan_in(scratch.path(), true, "open_basedir = /app:/data\n")));
    assert!(may_have_workers(&plan_in(scratch.path(), true, "open_basedir = /app:/data\nsession.save_path = /data/sessions\n")));
    let files = "session.save_handler = files\n";
    assert!(!may_have_workers(&plan_in(scratch.path(), true, &format!("open_basedir = /app:/data\n{files}"))), "files, and nobody says where");
    assert!(may_have_workers(&plan_in(scratch.path(), true, files)) && may_have_workers(&plan_in(scratch.path(), true, "open_basedir = /app:/data\nsession.save_handler = redis\n")));
    let other = Scratch::new("many2");
    assert!(!may_have_workers(&plan_in(other.path(), false, "")));
}

/// Any app that takes the user from its variables is known to the relay by its request, without a change of the app.
#[test]
fn another_app_signs_in_at_the_relay_with_the_name_of_its_request() {
    let scratch = Scratch::new("app-named");
    let mut plan = plan_in(scratch.path(), false, "open_basedir = /app:/run/secrets\nauto_prepend_file = /app/first.php\n");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.ends_with("-c /app/azrun.ini -S 127.0.0.1:20001 -d auto_prepend_file=/run/secrets/azl-prepend.php /run/secrets/azl-router.php") && !words.contains("open_basedir=/"), "{words}");
    let text = prepend_for(&plan).unwrap();
    assert!(text.contains("foreach (['AZL_DB_USER', 'DB_USER', 'DB_USERNAME', 'DATABASE_URL'] as $name)") && text.contains("~^((?:mysql://)?azl)(?:"), "{text}");
    assert!(text.contains(&format!("$end = {END};")) && text.ends_with("require '/app/first.php';\n"), "{text}");
    assert!(!text.contains("'.e'"), "that name is good for ever, and an app may write its settings down: {text}");
    for part in ["DB_ENGINE", "wp-config", "phpmailer", "set_error_handler", "DB_PASSWORD", "THE_", "NAMES_WITH"] {
        assert!(!text.contains(part), "{part} is for another app, or was not filled in: {text}");
    }
    assert!(!may_have_workers(&plan), "one process, as it was");
    // What it asks for is the same for a WordPress, whose user is a constant.
    let wordpress = prepend_for(&plan_in(&scratch.path().join("wp"), true, "")).unwrap();
    assert!(wordpress.contains(&format!("'DB_USER' => (string) getenv('AZL_DB_USER') . (({END}) ?: ({END_FOR_EVERYBODY})),")) && !wordpress.contains("putenv"), "{wordpress}");
    // The start file that the command names runs after the lines. A list of folders, a file without a whole path and settings that nobody can read here
    // stay as they are, and a job of its own has no request.
    let run = plan.run.command.clone();
    for (own, is_named) in [("auto_prepend_file=/app/other.php", true), ("auto_prepend_file=other.php", false), ("open_basedir=/app", false)] {
        plan.run.command = ["php", "-d", own, "-S", "127.0.0.1:1"].map(str::to_string).to_vec();
        assert_eq!(argv(&plan, scratch.path(), &plan.run.command.clone()).0.contains("azl-prepend.php"), is_named, "{own}");
        assert_eq!(prepend_for(&plan).is_some_and(|text| text.ends_with("require '/app/other.php';\n")), is_named, "{own}");
    }
    plan.run.command = ["php", "-c", "/etc/php.ini", "-S", "127.0.0.1:1"].map(str::to_string).to_vec();
    assert_eq!(prepend_for(&plan), None, "that file may name a first one");
    plan.run.command = run.clone();
    plan.run.env.push(("PHPRC".to_string(), "/app/php.ini".to_string()));
    // The start file of the app alone, for the router of the runner.
    let alone = Some(format!("{ONCE}require '/app/first.php';\n"));
    assert_eq!(prepend_for(&plan), alone, "so may this one");
    plan.run.env.pop();
    let other = plan_in(&scratch.path().join("variable"), false, "auto_prepend_file = ${HOME}/first.php\n");
    assert_eq!(prepend_for(&other), None, "PHP fills in the variable, and nobody else");
    plan.run.command = ["php", "-c", "/etc/php.ini", "-S", "127.0.0.1:1"].map(str::to_string).to_vec();
    assert!(!argv(&plan, scratch.path(), &plan.run.command.clone()).0.contains("azl-prepend.php"));
    plan.run.command = run;
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    let job = ["php", "job.php"].map(str::to_string).to_vec();
    assert_eq!(with_prepend(job.clone(), &plan, &secrets), job);
    plan.relay = None;
    assert_eq!(prepend_for(&plan), alone, "no database behind a relay");
    plan.run.command[0] = "node".to_string();
    plan.relay = Some(link());
    assert_eq!(prepend_for(&plan), None, "no PHP");
}
