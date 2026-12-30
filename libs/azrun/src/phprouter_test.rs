#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use std::{
    fs,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::sitemeta_run::Processes;
use leave_out::{leave_out, Needs};

use super::*;
use crate::{
    mounts,
    outside::{DoorLink, Hosts},
    phpwire::{
        left_out, prepend_for,
        tests::{link, plan_in, with_mail},
        with_prepend,
    },
    testkit::Scratch,
};

fn words(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_string).collect()
}

/// An app without a database and without a way out: the settings file of a packaged site, and this command.
fn app(dir: &Path, ini: &str, command: &str) -> Plan {
    let mut plan = plan_in(dir, Processes::One, ini);
    plan.relay = None;
    plan.run.command = words(command);
    plan
}

static PACKAGED: &str = "open_basedir = /app\nauto_prepend_file = /app/azrun-start.php\n";
static SERVER: &str = "php -c /app/azrun.ini -S 127.0.0.1:1 -t /app/public /app/public/azrun-router.php";

#[test]
fn the_router_is_the_first_word_that_is_no_option() {
    let at = |word: usize, path: &str| Router::Named { word, path: path.to_string() };
    for (line, router) in [
        ("php -c /app/azrun.ini -S 127.0.0.1:1 -t /app /app/azrun-router.php", at(7, "/app/azrun-router.php")),
        ("php -n -q -da=b -S127.0.0.1:1 router.php x -S", at(5, "/work/router.php")),
        ("php -S 127.0.0.1:1 -- -r.php", at(4, "/work/-r.php")),
        ("php -S 127.0.0.1:1 --docroot /app r.php", at(5, "/work/r.php")),
        ("php -S 127.0.0.1:1", Router::Absent),
        ("php /app/wp-cron.php -S x", Router::Absent),
        ("php -r echo;", Router::Absent),
        ("php -x a.php", Router::Absent),
        ("php", Router::Absent),
        ("php -S 127.0.0.1:1 -t", Router::Unread(Why::Word("-t".to_string()))),
        ("php -x --server=127.0.0.1:1 r.php", Router::Unread(Why::Word("-x".to_string()))),
        ("php -S 127.0.0.1:1 ${ROUTER}", Router::Unread(Why::Router("${ROUTER}".to_string()))),
    ] {
        assert_eq!(read(&words(line), "/work"), router, "{line}");
    }
}

#[test]
fn an_app_with_a_start_file_of_its_own_has_it_before_its_router() {
    let scratch = Scratch::new("router-app");
    let plan = app(scratch.path(), PACKAGED, SERVER);
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    let start = fs::read_to_string(secrets.join(PREPEND_FILE)).unwrap();
    assert!(start.starts_with("<?php\n") && start.ends_with("    require get_cfg_var('azl.first');\n}\n") && !start.contains("DB_USER") && !start.contains("function mail("), "{start}");
    let router = fs::read_to_string(secrets.join(ROUTER_FILE)).unwrap();
    assert!(router.ends_with("\n    require '/run/secrets/azl-prepend.php';\n}\nreturn require '/app/public/azrun-router.php';\n"), "{router}");
    // Its list of folders gets the two files and not the secrets beside them, and the folder that says what is full.
    let line = |command: &str| with_prepend(words(command), &plan, &secrets).join(" ");
    let ours = "-d auto_prepend_file=/run/secrets/azl-prepend.php -d azl.first=\"/app/azrun-start.php\" -d open_basedir=\"/app:/run/secrets/azl-prepend.php:/run/secrets/azl-router.php:/run/full\"";
    assert_eq!(line(SERVER), format!("php -c /app/azrun.ini -S 127.0.0.1:1 -t /app/public {ours} /run/secrets/azl-router.php"));
    // PHP reads the start file of a job by itself, so its command stays.
    for other in ["php -c /app/azrun.ini cron.php", "php cron.php", "php -d auto_prepend_file=/app/job.php cron.php", "php -c /etc/php.ini cron.php", "tool cron.php"] {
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
    let parts = "auto_prepend_file = \"/app/a\" \"b.php\"\n";
    for (ini, command, why, said) in [
        (PACKAGED, "php -c /app/azrun.ini -S 127.0.0.1:1 --what /app r.php", Why::Word("--what".to_string()), "\"--what\""),
        (PACKAGED, "php -c /etc/php.ini -S 127.0.0.1:1 r.php", Why::File("/etc/php.ini".to_string()), "\"/etc/php.ini\""),
        (parts, SERVER, Why::StartFile, "auto_prepend_file"),
    ] {
        let plan = app(scratch.path(), ini, command);
        assert!(why.text().contains(said), "{}", why.text());
        let nobody_knows = matches!(why, Why::Word(_) | Why::File(_));
        let file = if nobody_knows { "a start file (auto_prepend_file), if it has one," } else { "its start file (auto_prepend_file)" };
        assert_eq!(left_out(&plan), [format!("{}: the app runs without {file} at the addresses that its router answers", why.text())], "{command}");
        assert_eq!((front(&plan), router_for(&plan), prepend_for(&plan)), (Front::Missing(why), None, None), "{command}");
    }
    // PHP fills in the variable in what it is handed, so the path goes on as it stands.
    let plan = app(scratch.path(), "auto_prepend_file = /app/${DIR}/start.php\n", SERVER);
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    assert_eq!((left_out(&plan), front(&plan)), (Vec::new(), Front::Stands { path: "/app/public/azrun-router.php".to_string(), word: "/app/public/azrun-router.php".to_string() }));
    assert!(with_prepend(words(SERVER), &plan, &secrets).contains(&"azl.first=\"/app/${DIR}/start.php\"".to_string()));
    // An app without a start file of its own is told only what it misses.
    let mut plan = plan_in(scratch.path(), Processes::One, "");
    plan.run.command = words("php -c /app/azrun.ini -S 127.0.0.1:1 --what /app r.php");
    assert!(left_out(&plan)[0].ends_with("the answers that are asked ahead, a start file (auto_prepend_file), if it has one, at the addresses that its router answers"));
    plan.run.command = words("php -c /app/azrun.ini -S 127.0.0.1:1 ${PORT}.php");
    assert_eq!(left_out(&plan), ["the router \"${PORT}.php\" of the command is known only when it starts: the app runs without the answers that are asked ahead"]);
    // An app that also misses its mail for this reason hears it in one line, and mail() is not taken out of PHP where nothing stands in for it.
    let mut plan = with_mail(scratch.path(), parts);
    plan.run.command = words(SERVER);
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    assert_eq!(with_prepend(words(SERVER), &plan, &secrets), words(SERVER));
    let said = left_out(&plan);
    assert!(said.len() == 1 && said[0].contains("is not one plain text: the app runs without mail(), its start file"), "{said:?}");
}

/// `auto_prepend_file = start.php`: PHP finds the file from the folder of each script. The app has its mail and its start file at every address.
#[test]
fn a_start_file_without_a_whole_path_costs_the_app_nothing() {
    let scratch = Scratch::new("router-folder");
    let mut plan = with_mail(scratch.path(), "auto_prepend_file = start.php\n");
    plan.run.command = words(SERVER);
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    assert_eq!(left_out(&plan), Vec::<String>::new());
    let line = with_prepend(words(SERVER), &plan, &secrets).join(" ");
    assert!(line.contains("-d azl.first=\"start.php\" -d disable_functions=\"mail,mb_send_mail\" -d azl.mail=1 -d azl.mb_send_mail=1") && line.ends_with(" /run/secrets/azl-router.php"), "{line}");
    let start = fs::read_to_string(secrets.join(PREPEND_FILE)).unwrap();
    assert!(start.contains("is_file('/app/public/' . get_cfg_var('azl.first'))") && start.contains("function mail("), "{start}");
    // The value of a variable of the version is known, so this one has a whole path.
    fs::write(plan.tree.join("azrun.ini"), "auto_prepend_file = ${APP_DIR}/start.php\n").unwrap();
    plan.run.env.push(("APP_DIR".to_string(), "/app".to_string()));
    let secrets = mounts::write_secrets(&scratch.path().join("run"), &plan).unwrap();
    assert!(with_prepend(words(SERVER), &plan, &secrets).contains(&"azl.first=\"/app/start.php\"".to_string()));
    assert!(!fs::read_to_string(secrets.join(PREPEND_FILE)).unwrap().contains("is_file("));
    // A job of the same app has no router: PHP finds its start file by itself, and so does the one of the runner.
    fs::write(plan.tree.join("azrun.ini"), "auto_prepend_file = start.php\n").unwrap();
    let job = with_prepend(words("php -c /app/azrun.ini job.php"), &plan, &secrets).join(" ");
    assert!(job.contains("-d azl.first=\"start.php\" -d disable_functions=\"mail,mb_send_mail\" -d azl.mail=1 -d azl.mb_send_mail=1 job.php"), "{job}");
}

/// With a real PHP: the start file beside the router runs once, the one of a folder below it runs for the scripts of that folder, and one that a
/// visitor has put beside other files runs for nothing but a script there.
#[test]
fn php_finds_a_start_file_from_the_folder_of_the_script_with_the_runner_too() {
    if !has_php() {
        return;
    }
    let scratch = Scratch::new("router-folder-php");
    let plan = app(scratch.path(), "", "php -n -d auto_prepend_file=${START}/start.php -S 127.0.0.1:PORT -t /app/public /app/public/router.php");
    let here = Here::new(&scratch.path().join("run"), &plan);
    here.put("public/router.php", "<?php\nif (is_file(__DIR__ . parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH))) { return false; }\necho 'router ', $seen ?? 'nothing';\n");
    here.put("public/start.php", "<?php\nfunction from_start() {}\n$seen = ($seen ?? '') . 'root ';\n");
    here.put("public/below/start.php", "<?php\n$seen = ($seen ?? '') . 'below ';\n");
    for name in ["public/page.php", "public/below/page.php", "public/bare/page.php"] {
        here.put(name, "<?php echo 'page ', $seen ?? 'nothing';");
    }
    here.put("public/bare/note.txt", "a file\n");
    let server = Server::start(&here.words(&with_prepend(plan.run.command.clone(), &plan, &here.secrets)), &[("START", ".")]);
    for (path, body) in [("/a-post/", "router root "), ("/below/a-post/", "router root "), ("/page.php", "page root "), ("/below/page.php", "page root below "), ("/bare/note.txt", "a file\n")] {
        assert_eq!(server.get(path).1, body, "{path}");
    }
    assert!(!server.get("/bare/page.php").1.contains("page root"), "without its start file PHP runs no script");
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
    fn start(words: &[String], env: &[(&str, &str)]) -> Server {
        (0..10).find_map(|_| Server::on_a_port(words, env, Stdio::null())).expect("php -S gets no port")
    }

    /// With what PHP says in this file.
    fn logged(words: &[String], log: &fs::File) -> Server {
        (0..10).find_map(|_| Server::on_a_port(words, &[], log.try_clone().unwrap().into())).expect("php -S gets no port")
    }

    fn on_a_port(words: &[String], env: &[(&str, &str)], log: Stdio) -> Option<Server> {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let child = Command::new(&words[0]).args(words[1..].iter().map(|word| word.replace("PORT", &port.to_string()))).envs(env.iter().copied()).stdout(Stdio::null()).stderr(log).spawn().expect("php starts");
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
        self.ask(path, "")
    }

    /// With more lines for the head, each with its end.
    fn ask(&self, path: &str, head: &str) -> (String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: site.test\r\n{head}Connection: close\r\n\r\n").as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        (head.lines().next().unwrap_or_default().to_string(), body.to_string())
    }
}

/// The files of an app and of the runner. The folders of the guest are the ones of this machine here.
struct Here {
    tree: PathBuf,
    secrets: PathBuf,
}

impl Here {
    fn new(run: &Path, plan: &Plan) -> Here {
        let here = Here { tree: plan.tree.clone(), secrets: mounts::write_secrets(run, plan).unwrap() };
        for name in [PREPEND_FILE, ROUTER_FILE] {
            let file = here.secrets.join(name);
            let text = here.text(&fs::read_to_string(&file).unwrap());
            fs::remove_file(&file).unwrap();
            fs::write(file, text).unwrap();
        }
        here
    }

    fn text(&self, text: &str) -> String {
        text.replace("/run/secrets", "SECRETS").replace("/app", &self.tree.display().to_string()).replace("SECRETS", &self.secrets.display().to_string())
    }

    fn words(&self, words: &[String]) -> Vec<String> {
        words.iter().map(|word| self.text(word)).collect()
    }

    fn put(&self, name: &str, text: &str) {
        let file = self.tree.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
}

fn has_php() -> bool {
    let has = Command::new("php").arg("-v").output().is_ok();
    if !has {
        leave_out(Needs::Php, "php does not start");
    }
    has
}

/// With a real PHP, whichever is here: the start file runs once at each address that PHP answers, and the app sees all else as before.
#[test]
fn every_address_has_the_start_file_once_and_the_app_sees_nothing_else() {
    if !has_php() {
        return;
    }
    let scratch = Scratch::new("router-php");
    let mut plan = app(scratch.path(), "", "php -n -d open_basedir=/app -d auto_prepend_file=/app/start.php -S 127.0.0.1:PORT -t /app/public /app/public/router.php");
    let here = Here::new(&scratch.path().join("run"), &plan);
    // A file with a function in it: read twice for one request, PHP would stop with "cannot redeclare".
    here.put("start.php", "<?php\nfunction from_start(): string { return 'started'; }\n$times = ($times ?? 0) + 1;\n");
    here.put("public/note.txt", "a file\n");
    here.put("public/router.php", "<?php\n$top = 'global';\n$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);\nif ($path === '/gone/') { http_response_code(404); echo 'gone'; return true; }\nif (is_file(__DIR__ . $path)) { return false; }\nrequire 'page.php';\n");
    here.put("public/page.php", "<?php\nfunction top(): string { global $top; return (string) $top; }\n$server = array_intersect_key($_SERVER, array_flip(['SCRIPT_FILENAME', 'SCRIPT_NAME', 'PHP_SELF', 'PATH_INFO', 'QUERY_STRING', 'DOCUMENT_ROOT']));\necho json_encode([$server, __DIR__, getcwd(), top(), $_GET]), '|', function_exists('from_start') ? from_start() . $times : 'no start file';\n");
    let ours = here.words(&with_prepend(plan.run.command.clone(), &plan, &here.secrets));
    assert!(ours.last().unwrap().ends_with(ROUTER_FILE), "{ours:?}");
    let with = Server::start(&ours, &[]);
    // A newer PHP reads the start file before the router by itself. Without the setting only the router of the runner can bring it, so this
    // server is right on no PHP when that router does not.
    let mut bare = ours.clone();
    while let Some(at) = bare.iter().position(|word| word.starts_with("auto_prepend_file=")) {
        bare.drain(at - 1..=at);
    }
    assert!(ours.len() > bare.len() && bare.last() == ours.last(), "{bare:?}");
    let by_the_router = Server::start(&bare, &[]);
    plan.run.command.drain(4..6);
    let without = Server::start(&here.words(&plan.run.command), &[]);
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

/// Takes one mail, whatever it is, and gives back what it was told.
fn one_mail(door: &TcpListener) -> Vec<String> {
    let (mut stream, _) = door.accept().unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
    let mut told: Vec<String> = Vec::new();
    stream.write_all(b"220 test\r\n").unwrap();
    while told.last().is_none_or(|line| line != ".") {
        let line = lines.next().unwrap().unwrap();
        let is_text = told.iter().any(|line| line == "DATA");
        let answer = if is_text && line != "." { "" } else if line == "DATA" { "354 go on\r\n" } else { "250 yes\r\n" };
        stream.write_all(answer.as_bytes()).unwrap();
        told.push(line);
    }
    told
}

/// With a real PHP: an address that only the router of the app answers has the mail, the proxy and the name of its request, as a file has them.
#[test]
fn a_readable_address_has_the_mail_the_proxy_and_the_name_of_its_request() {
    if !has_php() {
        return;
    }
    let scratch = Scratch::new("router-mail");
    let mut plan = with_mail(scratch.path(), "");
    plan.relay = Some(link());
    let door = DoorLink { socket: PathBuf::from("/x/hosts.sock"), user: "v1".to_string(), password: "the-other-password".to_string(), port: Some(20_011) };
    plan.outside.as_mut().unwrap().hosts = Some(Hosts { door, names: vec!["api.example.net".to_string()] });
    // The router stands after the end of the options.
    plan.run.command = words("php -n -d auto_prepend_file=/app/start.php -S 127.0.0.1:PORT -t /app/public -- /app/public/router.php");
    let here = Here::new(&scratch.path().join("run"), &plan);
    here.put("start.php", "<?php\n$asked = basename($_SERVER['SCRIPT_FILENAME']);\n");
    here.put("public/router.php", "<?php\nif (is_file(__DIR__ . parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH))) { return false; }\nrequire 'page.php';\n");
    here.put("public/page.php", "<?php\n$proxy = stream_context_get_options(stream_context_get_default())['http']['proxy'] ?? 'no proxy';\n$sent = isset($_GET['mail']) ? (mail('Ada <a@example.net>', 'Hello', \"a\\n.b\") ? 'sent' : 'not sent') : 'no mail';\necho json_encode([$asked, getenv('DB_USER'), $proxy, $sent], JSON_UNESCAPED_SLASHES);\n");
    let mails = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = mails.local_addr().unwrap().port().to_string();
    let env = [("DB_USER", "azl"), ("HTTPS_PROXY", "http://v1:the-other-password@127.0.0.1:20011"), ("SMTP_PORT", port.as_str()), ("SMTP_USER", "v1"), ("SMTP_PASSWORD", "password-of-the-door")];
    let server = Server::start(&here.words(&with_prepend(plan.run.command.clone(), &plan, &here.secrets)), &env);
    let mail_server = thread::spawn(move || [one_mail(&mails), one_mail(&mails)]);
    let name = "0123456789abcdef0123";
    for (path, file) in [("/contact/", "router.php"), ("/page.php", "page.php")] {
        let answer = |user: &str, sent: &str| format!("[\"{file}\",\"{user}\",\"tcp://127.0.0.1:20011\",\"{sent}\"]");
        assert_eq!(server.ask(&format!("{path}?mail"), &format!("X-Azproxy-Ahead: {name}\r\n")).1, answer(&format!("azl.{name}"), "sent"), "{path}");
        // The next request in the same process has not the name of the one before.
        assert_eq!(server.get(path).1, answer("azl", "no mail"), "{path}");
    }
    for told in mail_server.join().unwrap() {
        assert!(["AUTH PLAIN AHYxAHBhc3N3b3JkLW9mLXRoZS1kb29y", "RCPT TO:<a@example.net>", "To: Ada <a@example.net>", "Subject: Hello", "a", "..b"].iter().all(|line| told.iter().any(|said| said == line)), "{told:?}");
    }
}

/// With a real PHP that has the functions `mb_`: a mail with umlauts goes through the same door, written as PHP writes it.
#[test]
fn a_mail_in_other_letters_goes_through_the_door_too() {
    if !has_php() {
        return;
    }
    if !Command::new("php").args(["-n", "-r", "exit(function_exists('mb_get_info') ? 0 : 1);"]).status().unwrap().success() {
        return leave_out(Needs::Php, "this php has no mbstring");
    }
    let scratch = Scratch::new("router-mb-mail");
    let plan = with_mail(scratch.path(), "");
    let here = Here::new(&scratch.path().join("run"), &plan);
    here.put("job.php", "<?php\nexit(mb_send_mail('a@example.net', 'Gr\u{fc}\u{df}e', 'Tsch\u{fc}ss', 'From: b@example.net') ? 0 : 3);\n");
    let mails = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = mails.local_addr().unwrap().port().to_string();
    let command = here.words(&with_prepend(words("php -n /app/job.php"), &plan, &here.secrets));
    let mail_server = thread::spawn(move || one_mail(&mails));
    let status = Command::new(&command[0]).args(&command[1..]).envs([("SMTP_PORT", port.as_str()), ("SMTP_USER", "v1"), ("SMTP_PASSWORD", "password-of-the-door")]).status().unwrap();
    assert!(status.success(), "{status}: {command:?}");
    let told = mail_server.join().unwrap();
    let wanted = ["RCPT TO:<a@example.net>", "Subject: =?UTF-8?B?R3LDvMOfZQ==?=", "From: b@example.net", "MIME-Version: 1.0", "Content-Type: text/plain; charset=UTF-8", "Content-Transfer-Encoding: base64", "VHNjaMO8c3M="];
    assert!(wanted.iter().all(|line| told.iter().any(|said| said == line)), "{told:?}");
}

/// The site that `azproxy init` writes for PHP, with a real PHP: a source file, a copy of one and a settings file are never sent, however the address is
/// written, while pages, pictures and the index are.
#[test]
fn the_php_template_never_sends_a_source_file_as_text() {
    if !has_php() {
        return;
    }
    for template in ["php", "wordpress"] {
        let scratch = Scratch::new("router-template");
        let tree = scratch.path().join("app");
        let put = |name: &str, text: &str| {
            let file = tree.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text.replace("/app", &tree.display().to_string())).unwrap();
        };
        for (path, text) in azlin_sdt::templates::render(azlin_sdt::templates::find(template).unwrap(), "x", None) {
            if let Some(name) = path.strip_prefix("app/").filter(|name| name.ends_with("router.php")) {
                put(name, &text);
            }
        }
        put("index.php", "<?php echo 'front';");
        put("page.php", "<?php echo 'page';");
        put("a.css", "body{}");
        let mut secret = vec!["config.inc", "lib/config.INC", "page.phps", "page.phtml", "page.php5", "index.php.bak", "index.php~", "index.php.old"];
        if template == "php" {
            secret.extend([".env", ".env.production", ".git/config", ".htpasswd", "php.ini", "dump.sql", "page.php_old"]);
        }
        if template == "wordpress" {
            // What a visitor put into the uploads does not run.
            secret.push("wp-content/uploads/run.php");
        }
        for name in &secret {
            put(name, "planted");
        }
        let command = format!("php -n -S 127.0.0.1:PORT -t {0} {0}/azrun-router.php", tree.display());
        let server = Server::start(&words(&command), &[]);
        for name in &secret {
            for path in [format!("/{name}"), format!("//{name}?a=1"), format!("/./{name}"), format!("/x/../{name}"), format!("/{}", name.replace('.', "%2E")), format!("/{name}/")] {
                let (head, body) = server.get(&path);
                assert!(!body.contains("planted"), "{template}: {path}: {head}");
            }
        }
        assert_eq!((server.get("/a.css").1, server.get("/page.php").1, server.get("/").1), ("body{}".to_string(), "page".to_string(), "front".to_string()), "{template}");
    }
}

/// An error names files, statements and what stands in variables. With a real PHP: the visitor gets a 500 without a word of it, and it stands in what PHP
/// writes to the log, even when the version asks for the opposite.
#[test]
fn an_error_of_php_is_in_the_log_and_never_in_the_page() {
    if !has_php() {
        return;
    }
    let scratch = Scratch::new("router-errors");
    let mut plan = plan_in(scratch.path(), Processes::One, "display_errors = 1\nlog_errors = 0\n");
    plan.relay = None;
    let page = plan.tree.join("index.php");
    fs::write(&page, "<?php\necho $planted_name;\nthrow new Exception('planted secret');\n").unwrap();
    let tree = plan.tree.display().to_string();
    for own in ["-n", "-c /app/azrun.ini", "-d display_errors=1 -c /app/azrun.ini"] {
        plan.run.command = words(&format!("php {own} -S 127.0.0.1:PORT -t /app"));
        let run = scratch.path().join("run");
        fs::create_dir_all(&run).unwrap();
        let ours: Vec<String> = crate::phpwire::tuned(plan.run.command.clone(), &plan, &run, true).iter().map(|word| word.replace("/app", &tree)).collect();
        let log = scratch.path().join("log");
        let server = Server::logged(&ours, &fs::File::create(&log).unwrap());
        let (head, body) = server.get("/");
        assert!(head.contains(" 500 ") && !body.contains("planted") && !body.contains(&tree), "{own}: {head}\n{body}");
        drop(server);
        let said = fs::read_to_string(&log).unwrap();
        assert!(said.contains("planted secret") && said.contains("planted_name"), "{own}: {said}");
    }
}
