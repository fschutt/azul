use std::path::PathBuf;

use azlin_sdt::{
    limits::Limits as SdtLimits,
    sitemeta::{self, Mode as SdtMode, Options},
    sitemeta_run::{Job, Program, Setup, When},
    templates,
};

use super::*;
use crate::{
    engine::{line, Engine},
    mounts,
    plan::{Announce, Mode, RelayLink},
    testkit::{at, author_toml, Scratch},
};

pub(crate) fn link() -> RelayLink {
    RelayLink { socket: PathBuf::from("/var/lib/azproxy/relay/0123.sock"), user: "azl".to_string(), password: "the-password-of-the-app".to_string(), database: "wp".to_string(), port: Some(20_009), client: Some("/_azl/client.js".to_string()) }
}

/// An app of PHP that says this of its processes, with this settings file.
pub(crate) fn plan_in(dir: &Path, processes: Processes, ini: &str) -> Plan {
    let tree = dir.join("tree");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("azrun.ini"), ini).unwrap();
    let text = author_toml("blog.test", "memory_mb = 64", "");
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &SdtLimits::default()).unwrap();
    let announce = Announce { site: "blog.test".to_string(), version: 1, dir: dir.to_path_buf(), mode: Mode::Live, secrets: vec![("APP_SECRET".to_string(), "x".to_string())], relay: Some(link()), outside: None, apart: false };
    let mut plan = Plan::from_meta(&announce, &meta).unwrap();
    plan.run.processes = processes;
    plan.run.command = ["php", "-c", "/app/azrun.ini", "-S", "127.0.0.1:${PORT}", "/app/router.php"].map(str::to_string).to_vec();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.38".to_string(), sha256: format!("sha256-{}", "ab".repeat(32)) };
    plan
}

/// The words of the line, and the file with the variables that hold a secret.
fn argv(plan: &Plan, dir: &Path, command: &[String]) -> (String, String) {
    let secrets = mounts::write_secrets(&dir.join("run"), plan).unwrap();
    let tools = dir.join("tools");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("ab".repeat(32)), "webc").unwrap();
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools, compiler: "cranelift".to_string(), cache: dir.join("cache"), landlock: crate::engine::Landlock::Needed };
    let line = line(&engine, plan, &[], &secrets, &dir.join("run"), Some(&at(20_001)), command).unwrap();
    let file = line.argv.iter().position(|word| word == "--env-file").and_then(|at| line.argv.get(at + 1));
    (line.argv.join(" "), file.map(|file| fs::read_to_string(file).unwrap()).unwrap_or_default())
}

#[test]
fn an_app_of_php_reads_the_file_of_the_runner_and_then_its_own_first_file() {
    let scratch = Scratch::new("php");
    let plan = plan_in(scratch.path(), Processes::Several, "; settings\nopen_basedir = /app:/data\nauto_prepend_file = /app/old prepend.php\n");
    let (words, env) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("--entrypoint php -- -d opcache.memory_consumption=128 -d opcache.interned_strings_buffer=24 -d opcache.max_accelerated_files=20000 -c /app/azrun.ini -S 127.0.0.1:20001 -d display_errors=0 -d display_startup_errors=0 -d log_errors=1 -d auto_prepend_file=/run/secrets/azl-prepend.php -d azl.first=\"/app/old prepend.php\" -d open_basedir=\"/app:/data:/run/secrets/azl-prepend.php:/run/secrets/azl-router.php:/run/full\" /run/secrets/azl-router.php"), "the two files and the notes about full folders, and not the folder of the secrets: {words}");
    assert!(words.contains("--env AZL_DB_HOST=127.0.0.1:20009") && words.contains("--env AZL_DB_NAME=wp") && words.contains("--env AZL_DB_USER=azl") && words.contains("--env AZL_CLIENT_JS=/_azl/client.js"), "{words}");
    assert!(!words.contains("the-password-of-the-app") && !words.contains("disable_functions"), "the password is no word of the line, and mail stays as it is without a door: {words}");
    assert!(env.lines().any(|line| line == "AZL_DB_PASSWORD=\"the-password-of-the-app\""), "{env}");
    let text = fs::read_to_string(scratch.path().join("run/given/secrets").join(PREPEND_FILE)).unwrap();
    assert!(text.ends_with(THEN) && !text.contains("the-password") && !text.contains("function mail("), "{text}");
    assert!(text.starts_with(ONCE) && text.contains("error_log(sprintf('the database cannot be reached: error %d, %s'"), "the log names what a visitor does not see: {text}");
    assert_eq!(fs::read_to_string(scratch.path().join("run/given/secrets/AZL_DB_PASSWORD")).unwrap(), "the-password-of-the-app");
    // A job of the version is PHP too, and has the first file of its own settings; another program is not.
    let (job, _) = argv(&plan, scratch.path(), &["php", "/app/job.php", "-c", "x"].map(str::to_string));
    assert!(job.contains(" -d auto_prepend_file=/run/secrets/azl-prepend.php /app/job.php -c x") && !job.contains("azl.first"), "the words after the script are for the script: {job}");
    let (other, _) = argv(&plan, scratch.path(), &["tool".to_string(), "x".to_string()]);
    assert!(!other.contains("auto_prepend_file") && other.contains("AZL_DB_HOST"), "{other}");
    // A site without a database and without a way out is as it was.
    let mut without = plan_in(&scratch.path().join("alone"), Processes::One, "");
    without.relay = None;
    let (words, env) = argv(&without, scratch.path(), &without.run.command.clone());
    assert!(!words.contains("AZL_DB_") && !words.contains("auto_prepend_file") && !env.contains("AZL_"), "{words}");
}

#[test]
fn the_settings_of_php_are_read_as_php_reads_them() {
    let text = |text: &str| Value::Text(text.to_string());
    let filled = |text: &str| Value::Filled(text.to_string());
    for (value, read) in [
        ("/a/b.php", text("/a/b.php")),
        (" \"/a/b.php\" ; why", text("/a/b.php")),
        ("'/a/b.php'", text("/a/b.php")),
        ("\"5;/data/x\" ; deep", text("5;/data/x")),
        ("5;/data/x", text("5")),
        ("", Value::Empty),
        (" ; nothing", Value::Empty),
        ("\"\"", Value::Empty),
        // PHP has words for "nothing" and for 1, and between quotes they are plain text.
        ("none", Value::Empty),
        ("Off", Value::Empty),
        ("NULL ; no list", Value::Empty),
        ("on", text("1")),
        ("'none'", text("none")),
        // A variable is filled in between double quotes and without quotes, and only in this form.
        ("\"exec ${MORE}\"", filled("exec ${MORE}")),
        ("${MORE}:/tmp ; two", filled("${MORE}:/tmp")),
        ("/a$b/c", text("/a$b/c")),
        ("\"/app$\"", text("/app$")),
        ("'${MORE}'", Value::Unread),
        ("/app/${MORE", Value::Unread),
        ("/a$${MORE}", Value::Unread),
        // It joins the parts of a line and counts with these signs; a text that does not end goes on in the next line, and so does a `$` at its end.
        ("/app$", Value::Unread),
        ("\"exec\",\"system\"", Value::Unread),
        ("exec,\"system\"", Value::Unread),
        ("\"/app\":\"/data\"", Value::Unread),
        ("\"exec,", Value::Unread),
        ("/caf\u{fffd}", Value::Unread),
        ("\"C:\\app\"", Value::Unread),
        ("1|2", Value::Unread),
    ] {
        assert_eq!(Value::in_a_file(value), read, "{value}");
    }
    // Around a word of the command that begins with another sign than a letter or a digit, PHP puts the quotes itself.
    for (value, read) in [("/app;b", text("/app;b")), (" /app", text(" /app")), ("/app$", text("/app$")), ("/${A}", filled("/${A}")), ("none", Value::Empty), ("'/app'", text("/app")), ("exec;x", text("exec")), ("", Value::Empty)] {
        assert_eq!(Value::in_a_command(value), read, "{value}");
    }
    let read_settings = |text: &str| Settings { known: Vec::new(), ..super::read_settings(text) };
    assert_eq!(read_settings("auto_prepend_file = '/a.php'\nopen_basedir=/app\nopen_basedir = /data\n; disable_functions = exec\n"), Settings { prepend: text("/a.php"), basedir: text("/data"), ..Settings::default() });
    // A part for a web server never ends, and one without a path or a name is a section like any other.
    for part in ["PATH=/app/old", "Host = old.test", "pathological", "\"PATH=/app/old\""] {
        assert_eq!(read_settings(&format!("[PHP]\nopen_basedir = /app\n[{part}]\nopen_basedir = /old\n[mail]\ndisable_functions = exec\n")), Settings { basedir: text("/app"), ..Settings::default() }, "{part}");
    }
    for part in ["PATH", "'PATH'", " PATH=/app/old"] {
        assert_eq!(read_settings(&format!("[{part}]\nopen_basedir = /app\n[mail]\ndisable_functions = exec\n")), Settings { basedir: text("/app"), disabled: text("exec"), ..Settings::default() }, "{part}");
    }
}

/// The settings of a server come from the runner, whatever version of azproxy made the package, and a value of the version stays.
#[test]
fn php_gets_a_cache_that_grows_and_no_second_list_of_the_folders() {
    let scratch = Scratch::new("tuned");
    let run = scratch.path().join("run");
    fs::create_dir_all(&run).unwrap();
    let plan = |ini: &str, memory: u64| {
        let mut plan = plan_in(scratch.path(), Processes::Several, ini);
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
    for narrow in ["open_basedir = /app:/data\n", "open_basedir = /app/lib:/data:/run\n", "open_basedir = /ap:/data:/run\n", "open_basedir = :\n"] {
        assert!(!words(narrow, true).contains("open_basedir"), "{narrow}");
    }
    // The errors go to the log, whatever the file or the command says.
    let mut loud = plan("display_errors = 1\n", 1024);
    loud.run.command = ["php", "-d", "display_errors=1", "-c", "/app/azrun.ini", "-S", "127.0.0.1:1", "r.php"].map(str::to_string).to_vec();
    assert!(tuned(loud.run.command.clone(), &loud, &run, true).join(" ").ends_with("-S 127.0.0.1:1 -d display_errors=0 -d display_startup_errors=0 -d log_errors=1 r.php"));
    let job = words("open_basedir = /app:/data:/run/secrets/\n", false);
    assert!(job.starts_with("php -d open_basedir= -c ") && !job.contains("display_errors"), "a job runs each file once: {job}");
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
    let plan = plan_in(scratch.path(), Processes::Several, wide);
    let with = |command: &[&str]| tuned(command.iter().map(|word| (*word).to_string()).collect(), &plan, &run, true).join(" ");
    let known = "php -d open_basedir= -d session.save_path=/run/sessions -d opcache.max_accelerated_files=20000 -c ";
    let quiet = "-d display_errors=0 -d display_startup_errors=0 -d log_errors=1";
    assert_eq!(with(&["php", "-c", "/app/azrun.ini"]), format!("{known}/app/azrun.ini {quiet}"));
    assert_eq!(with(&["php", "-c", "azrun.ini"]), format!("{known}azrun.ini {quiet}"), "a path from the working folder on");
    assert_eq!(with(&["php", "-c/app/azrun.ini"]), format!("{}/app/azrun.ini {quiet}", known.trim_end()));
    for unknown in [&["php", "-c", "/app", "x.php"][..], &["php", "-c", "/etc/php.ini"], &["php", "-c", "/app/../x.ini"], &["php", "-Z", "-c", "/app/azrun.ini"], &["php", "-c"]] {
        assert_eq!(with(unknown), format!("php {quiet} {}", unknown[1..].join(" ")), "only what no settings file may change");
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

/// The words of the file and of the runner are the same.
#[test]
fn the_file_answers_the_question_of_the_health_check() {
    assert!(HEAD.contains(&format!("HTTP_{}", PROBE_HEADER.to_uppercase().replace('-', "_"))) && HEAD.contains(&format!("header('{FULL_HEADER}: full')")));
}

/// Most apps are told their database by the variables of the version: with a relay they name the relay.
#[test]
fn the_usual_variables_of_a_database_name_the_relay_whatever_the_version_says() {
    let scratch = Scratch::new("usual");
    let mut plan = plan_in(scratch.path(), Processes::One, "");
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
pub(crate) fn with_mail(dir: &Path, ini: &str) -> Plan {
    let mut plan = plan_in(dir, Processes::Several, ini);
    plan.relay = None;
    let mail = crate::outside::DoorLink { socket: PathBuf::from("/x/mail.sock"), user: "v1".to_string(), password: "password-of-the-door".to_string(), port: Some(20_010) };
    plan.outside = Some(crate::outside::Outside { mail, hosts: None });
    plan
}

/// `mail()` of PHP is what every app has. The names are for the ones that speak SMTP themselves.
#[test]
fn every_php_app_sends_its_mail_through_the_door() {
    let scratch = Scratch::new("php-mail");
    let plan = with_mail(scratch.path(), "");
    let (words, env) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("--env SMTP_HOST=127.0.0.1") && words.contains("--env SMTP_PORT=20010") && words.contains("--env SMTP_USER=v1"), "{words}");
    assert!(words.contains("-c /app/azrun.ini -S 127.0.0.1:20001 -d display_errors=0 -d display_startup_errors=0 -d log_errors=1 -d auto_prepend_file=/run/secrets/azl-prepend.php -d disable_functions=\"mail,mb_send_mail\" -d azl.mail=1 -d azl.mb_send_mail=1 /run/secrets/azl-router.php"), "{words}");
    assert_eq!(left_out(&plan), Vec::<String>::new());
    assert!(!words.contains("password-of-the-door") && env.contains("SMTP_PASSWORD=\"password-of-the-door\""), "{words}");
    assert_eq!(fs::read_to_string(scratch.path().join("run/given/secrets/SMTP_PASSWORD")).unwrap(), "password-of-the-door");
    let text = prepend_for(&plan).unwrap();
    assert!(text.contains("function mail($to, $subject, $message") && text.contains(&format!("get_cfg_var('{OWN_MAIL}') === '1'")) && !text.contains("stream_context_set_default"), "{text}");
    assert_eq!(text.matches("<?php").count(), 1, "one file of PHP: {text}");
    assert!(!may_have_workers(&plan), "whatever it says of itself, its database is a file");
    // A job sends mail too.
    let (job, _) = argv(&plan, scratch.path(), &["php".to_string(), "/app/job.php".to_string()]);
    assert!(job.contains("-d disable_functions=\"mail,mb_send_mail\" -d azl.mail=1 -d azl.mb_send_mail=1 /app/job.php"), "{job}");
}

/// Nothing that a version takes out of PHP comes back, and one that takes `mail` out has none.
#[test]
fn the_functions_that_a_version_takes_out_stay_out() {
    let scratch = Scratch::new("php-functions");
    let words = |ini: &str, command: &[&str]| {
        let plan = with_mail(scratch.path(), ini);
        argv(&plan, scratch.path(), &command.iter().map(|word| (*word).to_string()).collect::<Vec<_>>()).0
    };
    let run = ["php", "-c", "/app/azrun.ini", "x.php"];
    let list = words("disable_functions = exec,system\n", &run);
    assert!(list.contains("-d disable_functions=\"exec,system,mail,mb_send_mail\" -d azl.mail=1 -d azl.mb_send_mail=1 x.php"), "{list}");
    for own in ["disable_functions = exec, mail\n", "disable_functions = Mail\n", "disable_functions = \"exec ${MORE}\"\n"] {
        let kept = words(own, &run);
        assert!(!kept.contains("disable_functions") && !kept.contains("azl.mail"), "{own}: {kept}");
    }
    // PHP takes the last word for a setting, so the list is the one of the command.
    let own = words("disable_functions = exec\n", &["php", "-c", "/app/azrun.ini", "-d", "disable_functions=system", "x.php"]);
    assert!(own.contains("-d disable_functions=system -d display_errors=0 -d display_startup_errors=0 -d log_errors=1 -d auto_prepend_file=/run/secrets/azl-prepend.php -d disable_functions=\"system,mail,mb_send_mail\" -d azl.mail=1 -d azl.mb_send_mail=1 x.php"), "{own}");
    let without = words("disable_functions = mb_send_mail\n", &run);
    assert!(without.contains("-d disable_functions=\"mb_send_mail,mail\" -d azl.mail=1 x.php"), "a version without the one has the other: {without}");
    let own = words("", &["php", "-ddisable_functions=mail", "x.php"]);
    let said = |ini: &str| left_out(&with_mail(scratch.path(), ini)).join("; ");
    assert!(said("disable_functions = mail\n").contains("has mail") && said("disable_functions = \"${MORE}\"\n").contains("disable_functions is not one plain text"), "the log says why there is no mail()");
    assert!(own.contains("-ddisable_functions=mail -d display_errors=0 -d display_startup_errors=0 -d log_errors=1 -d auto_prepend_file=/run/secrets/azl-prepend.php x.php") && !own.contains("azl.mail"), "{own}");
}

/// PHP takes the last word for a setting, so the ones of the runner stand after the ones of the command and hold what those say.
#[test]
fn a_command_keeps_its_own_folders_and_its_own_first_file() {
    let scratch = Scratch::new("php-own");
    let mut plan = with_mail(scratch.path(), "auto_prepend_file = /app/of the file.php\n");
    let owned = |command: &[&str]| command.iter().map(|word| (*word).to_string()).collect::<Vec<_>>();
    let words = |plan: &Plan, command: &[&str]| argv(plan, scratch.path(), &owned(command)).0;
    for own in [&["-d", "open_basedir=/app:/data"][..], &["-dopen_basedir =/app:/data"], &["--define", "open_basedir=/app:/data"], &["--define=open_basedir=/app:/data"], &["-qd", "open_basedir=/app:/data"]] {
        let command: Vec<&str> = ["php"].iter().chain(own).chain(&["-S", "127.0.0.1:1", "x.php"]).copied().collect();
        plan.run.command = owned(&command);
        let words = words(&plan, &command);
        assert!(words.contains(" -S 127.0.0.1:1 -d display_errors=0 -d display_startup_errors=0 -d log_errors=1 -d auto_prepend_file=/run/secrets/azl-prepend.php -d disable_functions=\"mail,mb_send_mail\" -d azl.mail=1 -d azl.mb_send_mail=1 -d open_basedir=\"/app:/data:/run/secrets/azl-prepend.php:/run/secrets/azl-router.php:/run/full\" /run/secrets/azl-router.php"), "{own:?}: {words}");
    }
    // The pages that also run in the browser have such a word from the packager, beside the settings file of the version.
    let both = words(&plan, &["php", "-d", "auto_prepend_file=/app/_azl/prepend.php", "-c", "/app/azrun.ini", "x.php"]);
    assert!(both.contains("-d azl.first=\"/app/_azl/prepend.php\"") && both.contains("-d azl.mail=1") && !both.contains("of the file"), "{both}");
    let one = words(&plan, &["php", "-c", "/app/azrun.ini", "x.php"]);
    assert!(one.contains("-d azl.first=\"/app/of the file.php\""), "{one}");
    // Nothing stands there for PHP, so there is no start file and no list of folders.
    let nothing = words(&plan, &["php", "-c", "/app/azrun.ini", "-d", "auto_prepend_file=none", "-d", "open_basedir=Off", "x.php"]);
    assert!(nothing.contains(" -d auto_prepend_file=/run/secrets/azl-prepend.php -d disable_functions=") && !nothing.contains("azl.first") && !nothing.contains("open_basedir=\""), "{nothing}");
    // PHP fills in a variable of the settings file in the word too.
    let filled = argv(&with_mail(&scratch.path().join("filled"), "open_basedir = ${BASE}:/tmp\n"), scratch.path(), &owned(&["php", "-c", "/app/azrun.ini", "x.php"])).0;
    assert!(filled.contains(" -d open_basedir=\"${BASE}:/tmp:/run/secrets/azl-prepend.php:/run/full\" x.php"), "{filled}");
    // Variables alone can be nothing, and that is no limit. With the files of the runner behind it, it would keep PHP out of the app.
    for alone in ["${BASE}", "\"${BASE}\"", "${A}${B:-}"] {
        let mut plan = with_mail(&scratch.path().join("alone"), &format!("open_basedir = {alone}\n"));
        plan.run.command = owned(&["php", "-c", "/app/azrun.ini", "x.php"]);
        assert!(!words(&plan, &["php", "-c", "/app/azrun.ini", "x.php"]).contains("azl-prepend.php"), "{alone}");
        assert_eq!(left_out(&plan), ["open_basedir is not one plain text: it runs without mail()"], "{alone}");
    }
    // What the version says of the variable is known, so the list is read as PHP reads it.
    for (base, list) in [("", None), ("/app", Some("open_basedir=\"/app:/run/secrets/azl-prepend.php:/run/full\""))] {
        let mut plan = with_mail(&scratch.path().join("known"), "open_basedir = ${BASE}\ndisable_functions = exec,${MORE}\nauto_prepend_file = /app/a.php\n");
        plan.run.env.extend([("BASE".to_string(), base.to_string()), ("MORE".to_string(), "passthru".to_string())]);
        let words = words(&plan, &["php", "-c", "/app/azrun.ini", "x.php"]);
        assert!(words.contains("-d disable_functions=\"exec,passthru,mail,mb_send_mail\"") && words.contains("open_basedir=\"") == list.is_some() && list.is_none_or(|list| words.contains(list)), "{base}: {words}");
    }
    // A variable that the file sets itself is not the one of the environment, and one that it sets again below has two values.
    let mut twice = with_mail(&scratch.path().join("twice"), "base = /app\nopen_basedir = ${base}:/tmp\nbase = /data\n");
    twice.run.command = owned(&["php", "-c", "/app/azrun.ini", "x.php"]);
    assert_eq!(left_out(&twice), ["open_basedir is not one plain text: it runs without mail()"]);
    fs::write(twice.tree.join("azrun.ini"), "base = /app\nopen_basedir = ${base}:/tmp\n").unwrap();
    twice.run.env.push(("base".to_string(), "/other".to_string()));
    assert!(words(&twice, &["php", "-c", "/app/azrun.ini", "x.php"]).contains("open_basedir=\"${base}:/tmp:/run/secrets/azl-prepend.php"));
    // Nobody knows what PHP reads here: the pages are there, and nothing is laid over what the version says.
    for (unknown, why) in [
        (&["php", "-c", "/etc/php.ini", "x.php"][..], "the settings file \"/etc/php.ini\""),
        (&["php", "--what", "x.php"], "the word \"--what\""),
        (&["php", "-d", "disable_functions=get_cfg_var", "x.php"], "disable_functions takes get_cfg_var out"),
        (&["php", "-c", "/app/azrun.ini", "-d", "disable_functions=\"exec\",\"mail\"", "x.php"], "disable_functions is not"),
        (&["php", "-d", "auto_prepend_file=/app/a\"b.php", "x.php"], "auto_prepend_file is not"),
        (&["php", "-d", "open_basedir=\"/app\":\"/data\"", "x.php"], "open_basedir is not"),
    ] {
        assert!(!words(&plan, unknown).contains("azl-prepend.php"), "{unknown:?}");
        plan.run.command = owned(unknown);
        let said = left_out(&plan);
        assert!(said.len() == 1 && said[0].starts_with(why) && said[0].ends_with(": it runs without mail()"), "{unknown:?}: {said:?}");
    }
    plan.run.command = owned(&["php", "x.php"]);
    plan.run.env.push(("PHPRC".to_string(), "/app/conf".to_string()));
    assert!(left_out(&plan)[0].starts_with("PHPRC names more settings files"));
    assert!(!words(&plan, &["php", "x.php"]).contains("azl-prepend.php") && words(&plan, &["php", "-n", "x.php"]).contains("azl-prepend.php"));
    plan.run.env.push(("PHP_INI_SCAN_DIR".to_string(), "/app/conf".to_string()));
    assert!(!words(&plan, &["php", "-c", "/app/azrun.ini", "x.php"]).contains("azl-prepend.php"), "the files of that folder win over it");
    for alone in [["php", "-n", "-c", "/app/azrun.ini", "x.php"], ["php", "-c", "/app/azrun.ini", "-n", "x.php"]] {
        assert!(words(&plan, &alone).contains("of the file.php"), "PHP reads the file that is named and no other: {alone:?}");
    }
    plan.run.env.iter_mut().for_each(|(_, value)| value.clear());
    assert!(words(&plan, &["php", "-c", "/app/azrun.ini", "x.php"]).contains("of the file.php") && words(&plan, &["php", "x.php"]).contains("azl-prepend.php"), "a name without a value is nothing");
}

/// Each command that has no `mail()` is named in the log, and code in the command itself (`php -r`) reads no first file.
#[test]
fn the_log_names_each_command_that_goes_without() {
    let scratch = Scratch::new("php-without");
    let mut plan = with_mail(scratch.path(), "");
    let command = |words: &[&str]| words.iter().map(|word| (*word).to_string()).collect::<Vec<_>>();
    let job = |name: &str, words: &[&str]| Job { name: name.to_string(), command: command(words), when: When::AfterStart, timeout_seconds: 60 };
    plan.run.jobs = vec![job("mails", &["php", "-r", "mail('a@example.net', 's', 't');"]), job("good", &["php", "job.php"]), job("tool", &["tool", "-r", "x"])];
    plan.run.setup = Some(Setup { command: command(&["php", "-c", "/etc/php.ini", "setup.php"]), timeout_seconds: 60, values: Vec::new(), secrets: Vec::new() });
    let said = left_out(&plan);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("the setup: the settings file \"/etc/php.ini\"") && said[1].starts_with("the job mails: the code stands in the command itself"), "{said:?}");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.jobs[0].command.clone());
    assert!(!words.contains("azl-prepend.php"), "{words}");
    // Only the server has answers that are asked ahead, so a job without a way out misses nothing.
    let mut alone = plan_in(&scratch.path().join("relay"), Processes::One, "");
    alone.run.jobs = vec![job("cleans", &["php", "-c", "/etc/php.ini", "job.php"])];
    assert_eq!(left_out(&alone), Vec::<String>::new());
    alone.run.command = command(&["php", "-c", "/etc/php.ini", "server.php"]);
    assert!(left_out(&alone).len() == 1 && left_out(&alone)[0].ends_with(": it runs without the answers that are asked ahead"));
    // It reaches its hosts all the same: the authorities are words of the command.
    let door = plan.outside.as_ref().unwrap().mail.clone();
    plan.outside.as_mut().unwrap().hosts = Some(crate::outside::Hosts { door, names: vec!["api.example.net".to_string()] });
    let named = tuned(command(&["php", "-r", "x();"]), &plan, &scratch.path().join("run"), false);
    assert_eq!(named.join(" "), format!("php -d curl.cainfo={GUEST_SECRETS}/{AUTHORITIES_FILE} -d openssl.cafile={GUEST_SECRETS}/{AUTHORITIES_FILE} -r x();"));
    // Over settings that nobody can read here the runner lays nothing, and these words are missing too.
    let unread = left_out(&plan);
    assert!(unread[0].ends_with("it runs without mail(), the proxy of file_get_contents(), the certificate authorities of curl"), "{unread:?}");
}

#[test]
fn the_words_of_a_command_are_read_as_php_reads_them() {
    let read = |words: &[&str]| super::options(&words.iter().map(|word| (*word).to_string()).collect::<Vec<_>>());
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    let all = read(&["php", "-qn", "-c", "a.ini", "-t", "-d", "-da=1", "-d=b=2", "-d", "c", "script.php", "-d", "e=5"]).unwrap();
    assert_eq!(all, super::Options { file: File::OnlyAt("a.ini".to_string()), settings: vec![pair("a", "1"), pair("b", "2"), pair("c", "1")], runs: Runs::AFile, end: 10 }, "-d is the folder of -t here, and what follows the script is for the script");
    assert_eq!(read(&["php", "--php-ini=/app/x.ini", "--", "-d", "a=1"]).unwrap(), super::Options { file: File::At("/app/x.ini".to_string()), end: 2, ..super::Options::default() });
    assert_eq!(read(&["php"]).unwrap(), super::Options { end: 1, ..super::Options::default() });
    assert_eq!(read(&["php", "-n"]).unwrap().file, File::Ignored);
    assert_eq!(read(&["php", "-r", "echo 1;", "x"]).unwrap(), super::Options { runs: Runs::CodeOfTheCommand, end: 3, ..super::Options::default() });
    for unknown in [&["php", "-x"][..], &["php", "-r"], &["php", "-d"], &["php", "--server"], &["php", "--rf", "mail"]] {
        assert_eq!(read(unknown), Err(Why::Word(unknown[1].to_string())), "{unknown:?}");
    }
}

/// What a WordPress needs besides is a file of its template. It takes the values from the names that every app has, and knows the folders that stay.
#[test]
fn the_file_of_a_template_reads_the_names_that_the_runner_gives() {
    let template = templates::find("wordpress").unwrap();
    let text = |path: &str| template.files.iter().find(|file| file.path == path).unwrap().text;
    let own = text("app/azrun-wordpress.php");
    let names = [crate::engine::DB_HOST_ENV, crate::engine::DB_NAME_ENV, DB_USER_ENV, crate::engine::DB_PASSWORD_ENV, crate::engine::KEPT_FOLDERS_ENV, "SMTP_PORT", "SMTP_USER", "SMTP_PASSWORD", "HTTPS_PROXY", "AZL_HOSTS"];
    for name in names {
        assert!(own.contains(&format!("getenv('{name}')")), "{name}");
    }
    let scratch = Scratch::new("template");
    let plan = with_mail(scratch.path(), text("app/azrun.ini"));
    assert!(prepend_for(&plan).unwrap().ends_with(THEN));
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("--env AZL_KEPT_FOLDERS=") && words.contains("-d azl.first=\"/app/azrun-wordpress.php\"") && words.contains(",dl,mail\" -d azl.mail=1 "), "{words}");
}

/// The hosts that a version names: PHP asks the proxy for them, and it knows the authorities that sign for them.
#[test]
fn an_app_with_hosts_finds_the_proxy_and_the_authorities() {
    let scratch = Scratch::new("php-hosts");
    let mut plan = with_mail(scratch.path(), "");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("curl.cainfo") && !words.contains("AZL_HOSTS") && !words.contains("SSL_CERT_FILE") && !prepend_for(&plan).unwrap().contains("stream_context_set_default"), "{words}");
    let door = crate::outside::DoorLink { socket: PathBuf::from("/x/hosts.sock"), user: "v1".to_string(), password: "the-other-password".to_string(), port: Some(20_011) };
    plan.outside.as_mut().unwrap().hosts = Some(crate::outside::Hosts { door, names: vec!["api.stripe.com".to_string()] });
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    for expected in ["-d curl.cainfo=/run/secrets/azl-authorities.pem ", "-d openssl.cafile=/run/secrets/azl-authorities.pem ", "--env AZL_HOSTS=api.stripe.com ", "--env NO_PROXY=127.0.0.1,localhost ", "--env SSL_CERT_FILE=/run/secrets/azl-authorities.pem "] {
        assert!(words.contains(expected), "{expected}: {words}");
    }
    assert!(!words.contains("the-other-password"), "{words}");
    let text = prepend_for(&plan).unwrap();
    assert!(text.contains("stream_context_set_default") && text.contains("function mail(") && !text.contains("the-other-password"), "{text}");
    assert!(fs::read_to_string(scratch.path().join("run/given/secrets/azl-authorities.pem")).unwrap().contains("BEGIN CERTIFICATE"));
    // A version that names a list of its own keeps it.
    plan.run.command.splice(1..1, ["-d".to_string(), "curl.cainfo=/app/own.pem".to_string()]);
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("curl.cainfo=/run/secrets") && words.contains("openssl.cafile=/run/secrets/azl-authorities.pem"), "{words}");
}

/// Several processes write the same file only where the file has locks, and in the engine none has. The version says that it has no such file, and
/// what the runner can see it looks at.
#[test]
fn only_an_app_that_says_so_and_is_on_the_database_of_the_relay_may_have_workers() {
    let scratch = Scratch::new("many");
    let wide = "open_basedir = /app:/data:/run/secrets\n";
    let mut plan = plan_in(scratch.path(), Processes::Several, wide);
    assert!(may_have_workers(&plan));
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("/sessions:/run/sessions") && words.contains("-d session.save_path=/run/sessions"), "{words}");
    let silent = plan_in(scratch.path(), Processes::One, wide);
    assert!(!may_have_workers(&silent), "it says nothing, so it may have files with locks");
    assert!(!argv(&silent, scratch.path(), &silent.run.command.clone()).0.contains("sessions"));
    plan.relay = None;
    assert!(!may_have_workers(&plan), "its database is a SQLite file");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(!words.contains("sessions"), "{words}");
    plan.relay = Some(link());
    plan.run.command[0] = "node".to_string();
    assert!(!may_have_workers(&plan), "nobody knows where another program has its sessions");
    // PHP cannot reach the folder that all processes share, and the version names none of its own.
    let may = |ini: &str| may_have_workers(&plan_in(&scratch.path().join("sessions"), Processes::Several, ini));
    assert!(!may("open_basedir = /app:/data\n"));
    assert!(may("open_basedir = /app:/data\nsession.save_path = /data/db/sessions\n"));
    assert!(may("session.save_path = \"5;/data/db/sessions\" ; deep\n"));
    let mut empty = plan_in(&scratch.path().join("sessions"), Processes::Several, "");
    assert!(may_have_workers(&empty));
    empty.run.command.splice(1..1, ["-d", "session.save_path="].map(str::to_string));
    assert!(!may_have_workers(&empty), "an empty word of the command is the last one: each process has its own sessions");
    assert!(!may("session.save_path = /tmp\n") && !may("session.save_path = /data/dbs\n"), "a folder that each process has for itself");
    let files = "session.save_handler = files\n";
    assert!(!may(&format!("open_basedir = /app:/data\n{files}")), "files, and nobody says where");
    assert!(may(files) && may("open_basedir = /app:/data\nsession.save_handler = redis\n"));
}

/// Any app that takes the user from its variables is known to the relay by its request, without a change of the app.
#[test]
fn an_app_signs_in_at_the_relay_with_the_name_of_its_request() {
    let scratch = Scratch::new("app-named");
    // The version lets its app into both folders of the runner, so its list stays as it is.
    let mut plan = plan_in(scratch.path(), Processes::One, "open_basedir = /app:/run/secrets:/run/full\nauto_prepend_file = /app/first.php\n");
    let (words, _) = argv(&plan, scratch.path(), &plan.run.command.clone());
    assert!(words.contains("-d auto_prepend_file=/run/secrets/azl-prepend.php -d azl.first=\"/app/first.php\" /run/secrets/azl-router.php") && !words.contains("-d open_basedir="), "{words}");
    let text = prepend_for(&plan).unwrap();
    assert!(text.contains("foreach (['AZL_DB_USER', 'DB_USER', 'DB_USERNAME', 'DATABASE_URL'] as $name)") && text.contains("~^((?:mysql://)?azl)(?:"), "{text}");
    assert!(text.contains(&format!("$end = {END};")) && text.ends_with(THEN), "{text}");
    assert!(!text.contains("'.e'"), "that name is good for ever, and an app may write its settings down: {text}");
    for part in ["DB_ENGINE", "wp-config", "phpmailer", "set_error_handler", "DB_PASSWORD", "THE_", "NAMES_WITH"] {
        assert!(!text.contains(part), "{part} is for another app, or was not filled in: {text}");
    }
    assert_eq!(left_out(&plan), Vec::<String>::new());
    plan.relay = None;
    assert!(prepend_for(&plan).is_some_and(|text| !text.contains("DB_USER")), "no database behind a relay, and no way out: only its own start file before its router");
    plan.run.command[0] = "node".to_string();
    plan.relay = Some(link());
    assert_eq!(prepend_for(&plan), None, "no PHP");
}
