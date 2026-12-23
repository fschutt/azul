#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use std::{
    fs,
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use leave_out::{leave_out, Needs};

use super::*;
use crate::{
    mounts,
    phpwire::{prepend_for, tests::plan_in, with_prepend},
    testkit::Scratch,
};

fn words(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_string).collect()
}

/// An app that is not WordPress and has no database: the settings file of a packaged site, and this command.
fn app(dir: &Path, ini: &str, command: &str) -> Plan {
    let mut plan = plan_in(dir, false, ini);
    plan.relay = None;
    plan.run.command = words(command);
    plan
}

static PACKAGED: &str = "open_basedir = /app\nauto_prepend_file = /app/azrun-start.php\n";
static SERVER: &str = "php -c /app/azrun.ini -S 127.0.0.1:1 -t /app/public /app/public/azrun-router.php";

#[test]
fn the_router_is_the_first_word_that_is_no_option() {
    let at = |word: usize, path: &str| Router::Named { word, path: path.to_string() };
    for (line, router, end) in [
        ("php -c /app/azrun.ini -S 127.0.0.1:1 -t /app /app/azrun-router.php", at(7, "/app/azrun-router.php"), 7),
        ("php -n -q -da=b -S127.0.0.1:1 router.php x -S", at(5, "/work/router.php"), 5),
        ("php -S 127.0.0.1:1 -- -r.php", at(4, "/work/-r.php"), 3),
        ("php -S 127.0.0.1:1", Router::Absent, 3),
        ("php -S 127.0.0.1:1 -t", Router::Absent, 4),
        ("php /app/wp-cron.php -S x", Router::Absent, 1),
        ("php -r echo;", Router::Absent, 1),
        ("php", Router::Absent, 1),
        ("php -S 127.0.0.1:1 --docroot /app r.php", Router::Unread("--docroot".to_string()), 3),
        ("php -x --server=127.0.0.1:1 r.php", Router::Unread("-x".to_string()), 1),
        ("php -S 127.0.0.1:1 ${ROUTER}", Router::Unread("${ROUTER}".to_string()), 3),
    ] {
        assert_eq!(read(&words(line), "/work"), Read { router, end }, "{line}");
    }
}

#[test]
fn an_app_with_a_start_file_of_its_own_has_it_before_its_router() {
    let scratch = Scratch::new("router-app");
    let plan = app(scratch.path(), PACKAGED, SERVER);
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    let start = fs::read_to_string(secrets.join(PREPEND_FILE)).unwrap();
    assert!(start.starts_with("<?php\n") && start.ends_with("require '/app/azrun-start.php';\n") && !start.contains("DB_HOST"), "{start}");
    let router = fs::read_to_string(secrets.join(ROUTER_FILE)).unwrap();
    assert!(router.ends_with("\nrequire '/run/secrets/azl-prepend.php';\nreturn require '/app/public/azrun-router.php';\n"), "{router}");
    // Its list of folders gets the two files and not the secrets beside them.
    let line = |command: &str| with_prepend(words(command), &plan, &secrets).join(" ");
    let ours = "-d auto_prepend_file=/run/secrets/azl-prepend.php -d open_basedir=/app:/run/secrets/azl-prepend.php:/run/secrets/azl-router.php";
    assert_eq!(line(SERVER), format!("php -c /app/azrun.ini -S 127.0.0.1:1 -t /app/public {ours} /run/secrets/azl-router.php"));
    // A job with the same settings has the same start file, and one with other settings its own.
    assert_eq!(line("php -c /app/azrun.ini cron.php"), format!("php -c /app/azrun.ini {ours} cron.php"));
    for other in ["php cron.php", "php -d auto_prepend_file=/app/job.php cron.php", "php -c /etc/php.ini cron.php", "tool cron.php"] {
        assert_eq!(line(other), other);
    }
}

#[test]
fn an_app_without_a_router_or_a_start_file_stays_as_it_is() {
    let scratch = Scratch::new("router-none");
    for (ini, command) in [("open_basedir = /app\n", SERVER), (PACKAGED, "php -c /app/azrun.ini -S 127.0.0.1:1 -t /app/public"), (PACKAGED, "node /app/server.js")] {
        let plan = app(scratch.path(), ini, command);
        assert_eq!((front(&plan), router_for(&plan), prepend_for(&plan)), (Front::Unneeded, None, None), "{command}");
        let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
        assert_eq!(with_prepend(words(command), &plan, &secrets), words(command));
    }
}

/// What the runner cannot do for a router stands in the log of the site.
#[test]
fn a_router_that_runs_without_the_start_file_is_named() {
    let scratch = Scratch::new("router-missing");
    let relative = "auto_prepend_file = start.php\n";
    for (ini, command, why, said) in [
        (PACKAGED, "php -c /app/azrun.ini -S 127.0.0.1:1 --docroot /app r.php", Why::Word("--docroot".to_string()), "\"--docroot\""),
        (PACKAGED, "php -c /etc/php.ini -S 127.0.0.1:1 r.php", Why::Settings, "settings file"),
        (relative, SERVER, Why::Relative("start.php".to_string()), "\"start.php\""),
        ("auto_prepend_file = /app/${DIR}/start.php\n", SERVER, Why::Variable("/app/${DIR}/start.php".to_string()), "variable"),
    ] {
        let plan = app(scratch.path(), ini, command);
        assert!(why.text().contains(said), "{}", why.text());
        assert_eq!((front(&plan), router_for(&plan), prepend_for(&plan)), (Front::Missing(why), None, None), "{command}");
    }
    // An app behind the relay that has no start file of its own misses nothing that the log should name.
    let mut plan = plan_in(&scratch.path().join("name"), false, "");
    plan.run.command = words("php -c /app/azrun.ini -S 127.0.0.1:1 --docroot /app r.php");
    assert_eq!((front(&plan), router_for(&plan)), (Front::Unneeded, None));
    // With the database behind the relay the lines of the runner come first, whatever a settings file says that it cannot read.
    let mut plan = plan_in(scratch.path(), true, "");
    plan.run.command = words("php -c /etc/php.ini -S 127.0.0.1:1 r.php");
    assert_eq!(front(&plan), Front::Stands { path: "/app/r.php".to_string(), word: "r.php".to_string() });
}

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        // drop: it has ended by itself then
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// Starts these words, which have `PORT` where the port stands. A port that is free now can be taken by another test before PHP has it: then
    /// PHP ends at once, and the next one is tried.
    fn start(words: &[String]) -> Server {
        (0..10).find_map(|_| Server::on_a_port(words)).expect("php -S gets no port")
    }

    fn on_a_port(words: &[String]) -> Option<Server> {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let child = Command::new(&words[0]).args(words[1..].iter().map(|word| word.replace("PORT", &port.to_string()))).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("php starts");
        let mut server = Server { child, port };
        let started = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if server.child.try_wait().unwrap().is_some() {
                return None;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "php -S does not answer");
            std::thread::sleep(Duration::from_millis(30));
        }
        // Who answers is this PHP and not the program that took the port.
        std::thread::sleep(Duration::from_millis(100));
        server.child.try_wait().unwrap().is_none().then_some(server)
    }

    /// The status line and the body of the answer.
    fn get(&self, path: &str) -> (String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: site.test\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        (head.lines().next().unwrap_or_default().to_string(), body.to_string())
    }
}

/// With a real PHP, whichever is here: the start file runs once at each address that PHP answers, and the app sees all else as before.
#[test]
fn every_address_has_the_start_file_once_and_the_app_sees_nothing_else() {
    if Command::new("php").arg("-v").output().is_err() {
        leave_out(Needs::Php, "php does not start");
        return;
    }
    let scratch = Scratch::new("router-php");
    let mut plan = app(scratch.path(), "", "php -n -d open_basedir=/app -d auto_prepend_file=/app/start.php -S 127.0.0.1:PORT -t /app/public /app/public/router.php");
    let tree = plan.tree.clone();
    let put = |name: &str, text: &str| {
        let file = tree.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    // A file with a function in it: read twice for one request, PHP would stop with "cannot redeclare".
    put("start.php", "<?php\nfunction from_start(): string { return 'started'; }\n$times = ($times ?? 0) + 1;\n");
    put("public/note.txt", "a file\n");
    put("public/router.php", "<?php\n$top = 'global';\n$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);\nif ($path === '/gone/') { http_response_code(404); echo 'gone'; return true; }\nif (is_file(__DIR__ . $path)) { return false; }\nrequire 'page.php';\n");
    put("public/page.php", "<?php\nfunction top(): string { global $top; return (string) $top; }\n$server = array_intersect_key($_SERVER, array_flip(['SCRIPT_FILENAME', 'SCRIPT_NAME', 'PHP_SELF', 'PATH_INFO', 'QUERY_STRING', 'DOCUMENT_ROOT']));\necho json_encode([$server, __DIR__, getcwd(), top(), $_GET]), '|', function_exists('from_start') ? from_start() . $times : 'no start file';\n");
    // The folders of the guest are the ones of this machine here.
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    let here = |text: &str| text.replace("/run/secrets", "SECRETS").replace("/app", &tree.display().to_string()).replace("SECRETS", &secrets.display().to_string());
    for name in [PREPEND_FILE, ROUTER_FILE] {
        let text = here(&fs::read_to_string(secrets.join(name)).unwrap());
        fs::remove_file(secrets.join(name)).unwrap();
        fs::write(secrets.join(name), text).unwrap();
    }
    let ours: Vec<String> = with_prepend(plan.run.command.clone(), &plan, &secrets).iter().map(|word| here(word)).collect();
    assert!(ours.last().unwrap().ends_with(ROUTER_FILE), "{ours:?}");
    let with = Server::start(&ours);
    // A newer PHP reads the start file before the router by itself. Without the setting only the router of the runner can bring it, so this
    // server is right on no PHP when that router does not.
    let mut bare = ours.clone();
    while let Some(at) = bare.iter().position(|word| word.starts_with("auto_prepend_file=")) {
        bare.drain(at - 1..=at);
    }
    assert!(ours.len() > bare.len() && bare.last() == ours.last(), "{bare:?}");
    let by_the_router = Server::start(&bare);
    plan.run.command.drain(4..6);
    let without = Server::start(&plan.run.command.iter().map(|word| here(word)).collect::<Vec<_>>());
    for (path, status, runs) in [("/2026/12/a-post/?x=1", "200", true), ("/page.php?x=1", "200", true), ("/note.txt", "200", false), ("/gone/", "404", false)] {
        let (before, now) = (without.get(path), with.get(path));
        assert!(before.0.contains(status), "{path}: {before:?}");
        if runs {
            let page = before.1.strip_suffix("|no start file").unwrap_or_else(|| panic!("{path}: {before:?}"));
            assert_eq!(now, (before.0.clone(), format!("{page}|started1")), "{path}");
            assert_eq!(by_the_router.get(path), now, "{path}: the router of the runner brings the start file");
        } else {
            assert_eq!(now, before, "{path}");
            assert_eq!(by_the_router.get(path), now, "{path}");
        }
    }
}
