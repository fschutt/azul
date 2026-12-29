//! The router of a packaged site in the PHP server: the build of a small site is served by `php -S` and asked over a socket, with the
//! paths as they are written here. It needs PHP.

#[path = "../../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{
    fs,
    io::{Read, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use super::{prepare, report, sdtwrite::ROUTER_NAME, walk::tests::fixture, Outcome, Request, ScanLimits, SqlMode, WalkLimits};

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// Serves the folder `docroot` of the build with its router. `None` only where the run lets the tests that need PHP out.
    fn start(outcome: &Outcome, docroot: &str) -> Option<Server> {
        if Command::new("php").arg("-v").output().is_err() {
            leave_out(Needs::Php, "php does not start");
            return None;
        }
        let root = outcome.build_dir.join("app").join(docroot);
        Some(Server::with(&root, &root.join(ROUTER_NAME)))
    }

    /// Serves the folder with this router.
    fn with(root: &Path, router: &Path) -> Server {
        // Another test can be faster at the port: then PHP ends at once, and the next port is tried.
        azul_testroom::on_free_port(|port| Server::on_a_port(port, root, router))
    }

    fn on_a_port(port: u16, root: &Path, router: &Path) -> Result<Server, String> {
        // Without the settings of the build: they name /app, which is the folder in the app runner only.
        let child = Command::new("php")
            .args(["-n", "-d", "display_errors=1", "-S", &format!("127.0.0.1:{port}"), "-t"])
            .arg(root)
            .arg(router)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("php starts");
        let mut server = Server { child, port };
        let started = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if let Some(status) = server.child.try_wait().unwrap() {
                return Err(format!("php -S on port {port} ended: {status}"));
            }
            assert!(started.elapsed() < Duration::from_secs(20), "php -S does not answer");
            std::thread::sleep(Duration::from_millis(30));
        }
        // Who answers is this PHP and not the program that took the port.
        std::thread::sleep(Duration::from_millis(100));
        match server.child.try_wait().unwrap() {
            Some(status) => Err(format!("php -S on port {port} ended: {status}")),
            None => Ok(server),
        }
    }

    /// The status, the head and the body of the answer to `GET path`, sent as it is.
    fn get(&self, path: &str) -> (u16, String, String) {
        self.ask(&format!("GET {path} HTTP/1.1\r\nHost: old.example.test\r\nConnection: close\r\n\r\n"))
    }

    fn ask(&self, request: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        // In one piece: the PHP server does not read a head that comes in small ones, and the app runner sends it whole.
        stream.write_all(request.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        (head.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0), head.to_string(), body.to_string())
    }
}

fn request(repo: &Path) -> Request<'_> {
    Request {
        repo,
        host: "old.example.test",
        overlay: None,
        secret_ok: &[],
        sql: SqlMode::Text,
        engine: crate::relay::backend::BackendKind::MySql,
        site_key: b"the statement key of a test site",
        walk: WalkLimits::default(),
        scan: ScanLimits::default(),
        history: false,
        private_dir: None,
        filter_repo: false,
        allow: &[],
        lenient: false,
        fix_history: false,
    }
}

fn build(what: &str, files: &[(&str, &str)]) -> (Outcome, impl Sized) {
    let repo = fixture(what, files);
    let outcome = prepare(&request(repo.path())).unwrap();
    assert_eq!(outcome.refusals, [], "{}", report::text(&outcome));
    (outcome, repo)
}

/// A script that says who it is and what it was given.
const SAY: &str = "<?php echo 'RAN ', $_SERVER['SCRIPT_NAME'], ' rest=', $_SERVER['PATH_INFO'] ?? '', ' url=', $_GET['url'] ?? '', ' left=', implode(',', preg_grep('/^az/', array_keys(get_defined_vars())));";

fn check(server: &Server, rows: &[(&str, u16, &str)]) {
    let mut wrong = Vec::new();
    for (path, status, body) in rows {
        let (code, head, text) = server.get(path);
        // A page that ran says so; nothing that is refused shows a source or a text of the site.
        let good = code == *status && if *status == 301 { head.contains(&format!("Location: {body}\r\n")) || head.ends_with(&format!("Location: {body}")) } else { text.starts_with(body) && (*status == 200 || !text.contains("SECRET")) };
        if !good {
            wrong.push(format!("{path}: {code} {text:.60?}, not {status} {body:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_site_of_plain_php_is_served_as_its_htaccess_files_say() {
    let secret = "SECRET <?php echo 1;";
    let (outcome, _repo) = build(
        "router-raw",
        &[
            ("index.php", SAY),
            ("secret.php", SAY),
            ("xmlrpc.php", SAY),
            ("old.phtml", SAY),
            (".htaccess", "<Files secret.php>\nDeny from all\n</Files>\n<Files \"xmlrpc.php\">\nOrder allow,deny\nDeny from all\n</Files>\n<FilesMatch \"\\.(ini|cfg|tar\\.gz)$\">\nDeny from all\n</FilesMatch>\n<Files ~ \"\\.(log|csv)$\">\nDeny from all\n</Files>\n<FilesMatch \"^(a\\~b|x#y|p/q)\\.txt$\">\nDeny from all\n</FilesMatch>\nRewriteEngine On\nRewriteRule ^cfg/ - [F]\nRewriteRule ^about/?$ about.php [L]\n"),
            ("about.php", SAY),
            ("app.ini", secret),
            ("site.tar.gz", secret),
            ("img/a.png", "PNG"),
            ("lib/a~b.txt", secret),
            ("lib/ab.txt", "OPEN"),
            ("img/list.csv", secret),
            ("img/.htpasswd2", secret),
            ("cfg/x.txt", secret),
            ("lib/db.inc", secret),
            ("lib/run.php", SAY),
            ("private/.htaccess", "Require all denied\n"),
            ("private/report.txt", secret),
            ("private/deep/x.php", SAY),
            ("a/private/.htaccess", "Order allow,deny\nAllow from 10.0.0.1\n"),
            ("a/private/deep.txt", secret),
            ("up/.htaccess", "Order Deny,Allow\nDeny from all\n<FilesMatch \"\\.(jpe?g|png)$\">\nAllow from all\n</FilesMatch>\n"),
            ("up/photo.jpg", "JPG"),
            ("up/orders.txt", secret),
            ("up/a.php", SAY),
            ("files/.htaccess", "php_flag engine off\n"),
            ("files/note.txt", "NOTE"),
            ("files/shell.php", SAY),
            ("pics/.htaccess", "<FilesMatch \"\\.(php|phtml)$\">\nSetHandler none\n</FilesMatch>\n"),
            ("pics/a.php", SAY),
            ("pics/b.txt", "TEXT"),
            ("sub/index.php", SAY),
            ("sub/über uns.php", SAY),
        ],
    );
    let Some(server) = Server::start(&outcome, "") else { return };
    check(
        &server,
        &[
            ("/", 200, "RAN /index.php rest= url= left="),
            ("/index.php/news/1?x=1", 200, "RAN /index.php rest=/news/1 url= left="),
            ("/about", 200, "RAN /about.php rest= url= left="),
            ("/about/", 200, "RAN /about.php"),
            ("/old.phtml", 200, "RAN /old.phtml"),
            ("/sub", 301, "/sub/"),
            ("/sub?a=b", 301, "/sub/?a=b"),
            ("/sub/", 200, "RAN /sub/index.php"),
            ("/sub/%C3%BCber%20uns.php", 200, "RAN /sub/"),
            ("/lib/run.php", 200, "RAN /lib/run.php"),
            ("/lib/ab.txt", 200, "OPEN"),
            ("/img/a.png", 200, "PNG"),
            ("/up/photo.jpg", 200, "JPG"),
            ("/files/note.txt", 200, "NOTE"),
            ("/pics/b.txt", 200, "TEXT"),
            ("/gone.html", 404, ""),
            ("/lib/", 403, ""),
        ],
    );
    // Every way to write a path that is closed.
    let mut closed: Vec<(String, u16)> = Vec::new();
    for path in ["/secret.php", "/xmlrpc.php", "/app.ini", "/site.tar.gz", "/img/list.csv", "/cfg/x.txt", "/lib/db.inc", "/lib/a~b.txt", "/private/report.txt", "/private/deep/x.php", "/a/private/deep.txt", "/up/orders.txt", "/up/a.php", "/files/shell.php", "/pics/a.php", "/azrun.ini", "/azrun-route.php", "/azrun-router.php"] {
        let (dir, name) = path.rsplit_once('/').unwrap();
        for twisted in [path.to_string(), format!("/.{path}"), format!("/{path}"), format!("/x/..{path}"), format!("/%2e{path}"), format!("{dir}//{name}"), format!("{dir}/./{name}"), format!("{path}?a=1"), format!("{path}/"), format!("{path}/x"), format!("{path}/x.css"), path.replace("p", "%70")] {
            closed.push((twisted, 403));
        }
    }
    let wrong: Vec<String> = closed.iter().filter_map(|(path, _)| { let (code, _, text) = server.get(path); (![403, 404].contains(&code) || text.contains("RAN") || text.contains("SECRET")).then(|| format!("{path}: {code} {text:.40?}")) }).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for path in ["/img/.htpasswd2", "/up/.htaccess", "/.htaccess", "/img//.htpasswd2", "/%2ehtaccess"] {
        assert_eq!(server.get(path).0, 404, "{path}");
    }
    assert_eq!(server.get("/a%00b").0, 400);
    // The server ends the path at `#`: what comes after it must not make a closed path look like an open one.
    let open = "img/a.png";
    for path in ["/files/shell.php", "/pics/a.php", "/up/orders.txt", "/lib/db.inc", "/./secret.php"] {
        for twisted in [format!("{path}#/../../{open}"), format!("{path}?a#/../../{open}"), format!("{path}#")] {
            let (code, _, text) = server.get(&twisted);
            assert!(code == 400 && !text.contains("RAN") && !text.contains("SECRET"), "{twisted}: {code} {text:.40?}");
        }
    }
    assert_eq!(server.get(&format!("/{}", "a/".repeat(5_000))).0, 400);
}

/// The rules that only forbid, asked for the whole path and for the file that answers.
#[test]
fn what_a_rule_closes_is_closed_under_every_address() {
    let (outcome, _repo) = build(
        "router-forbid",
        &[
            (
                ".htaccess",
                "<Files app.php>\nDeny from all\n</Files>\nRewriteEngine On\nRewriteCond %{REQUEST_URI} /wp-content/uploads/.*\\.php$ [NC]\nRewriteRule .* - [F]\nRewriteCond %{REQUEST_URI} ^/private/\nRewriteRule .* - [F]\nRewriteRule ^(admin|tool)\\.php$ - [F]\nRewriteRule ^verwaltung/?$ admin.php [L]\nRewriteRule ^wir/?$ about.php [L]\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteRule ^ app.php [L]\n",
            ),
            ("index.php", SAY),
            ("app.php", SAY),
            ("about.php", SAY),
            ("admin.php", SAY),
            ("wp-content/uploads/a.php", SAY),
            ("wp-content/uploads/a.txt", "TEXT"),
            ("private/x.txt", "SECRET"),
            ("private/a.php", SAY),
            ("sub/private/y.txt", "OPEN"),
            ("files/.htaccess", "RewriteEngine On\nRewriteCond %{REQUEST_URI} files/.*\\.(php|csv)$\nRewriteRule .* - [F]\n"),
            ("files/a.php", SAY),
            ("files/l.csv", "SECRET"),
            ("files/d/index.php", SAY),
            ("files/n.txt", "NOTE"),
        ],
    );
    let Some(server) = Server::start(&outcome, "") else { return };
    check(
        &server,
        &[
            ("/", 200, "RAN /index.php"),
            ("/wir", 200, "RAN /about.php"),
            ("/wp-content/uploads/a.txt", 200, "TEXT"),
            ("/wp-content/uploads/a.php", 403, ""),
            ("/wp-content//uploads/a.php", 403, ""),
            ("/private/x.txt", 403, ""),
            ("/private/a.php", 403, ""),
            ("/sub/private/y.txt", 200, "OPEN"),
            ("/files/a.php", 403, ""),
            ("/files/l.csv", 403, ""),
            ("/files/n.txt", 200, "NOTE"),
            ("/files/d/index.php", 403, ""),
            ("/files/d/", 403, ""),
            ("/admin.php", 403, ""),
            ("/verwaltung", 403, ""),
            ("/app.php", 403, ""),
            ("/no/such/page", 403, ""),
        ],
    );
}

#[test]
fn a_front_controller_a_list_of_scripts_and_the_pages_for_a_preview() {
    let stock = "RewriteEngine on\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteRule ^ index.php [L]\n";
    let (outcome, _repo) = build(
        "router-drupal",
        &[
            ("index.php", SAY),
            ("update.php", SAY),
            ("core/install.php", SAY),
            ("core/rebuild.php", SAY),
            ("core/lib/Drupal.php", "<?php\nclass Drupal {\n  const VERSION = '11.5.1';\n}\necho 'RAN';\n"),
            ("core/lib/x.php", SAY),
            ("sites/default/files/.htaccess", "SetHandler Drupal_Security_Do_Not_Remove_See_SA_2006_006\n"),
            ("sites/default/files/a.txt", "TEXT"),
            ("sites/default/files/x.php", SAY),
            ("modules/shop/shop.module", "SECRET"),
            (".htaccess", stock),
        ],
    );
    let Some(server) = Server::start(&outcome, "") else { return };
    check(
        &server,
        &[
            ("/", 200, "RAN /index.php"),
            ("/node/1", 200, "RAN /index.php"),
            ("/node//1", 200, "RAN /index.php"),
            ("/sites/default/files/a.txt", 200, "TEXT"),
            // The proxy lets the holder of a preview link through; the router sees the plain path only then.
            ("/core/install.php", 200, "RAN /core/install.php"),
            ("/update.php/selection", 200, "RAN /update.php rest=/selection"),
            ("//core/install.php", 403, ""),
            ("/core/./install.php", 403, ""),
            ("/core/install.php/x", 403, ""),
            ("/core//rebuild.php", 403, ""),
            ("//update.php/selection", 403, ""),
            ("/core/lib/x.php", 403, ""),
            ("/core/lib/x.php/y", 403, ""),
            ("/core/lib/Drupal.php", 403, ""),
            ("/sites/default/files/x.php", 403, ""),
            ("/sites//default/files/x.php", 403, ""),
            ("/modules/shop/shop.module", 403, ""),
            ("/modules/shop/shop.module/", 404, ""),
            ("/sites/default/settings.php", 403, ""),
        ],
    );
}

#[test]
fn a_laravel_with_a_router_of_its_own_gets_the_one_of_the_build() {
    let (outcome, _repo) = build(
        "router-laravel",
        &[
            ("artisan", "x"),
            ("composer.json", r#"{"require": {"laravel/framework": "5.4.*"}}"#),
            ("vendor/autoload.php", "<?php\n"),
            ("bootstrap/app.php", "<?php\nreturn $app;\n"),
            ("server.php", "<?php echo 'THEIRS';"),
            ("public/index.php", SAY),
            ("public/other.php", SAY),
            ("public/css/a.css", "CSS"),
            ("public/uploads/.htaccess", "php_flag engine off\n"),
            ("public/uploads/a.php", SAY),
        ],
    );
    assert!(fs::read_to_string(outcome.build_dir.join("azproxy.json")).unwrap().contains("\"/app/public/azrun-router.php\""));
    let Some(server) = Server::start(&outcome, "public") else { return };
    check(&server, &[("/", 200, "RAN /index.php"), ("/shop/1", 200, "RAN /index.php"), ("/css/a.css", 200, "CSS"), ("/other.php", 403, ""), ("/uploads/a.php", 403, ""), ("/uploads//a.php/x", 403, "")]);
    assert!(Path::new(&outcome.build_dir).join("app/azrun-route.php").is_file());
}

/// A site from the days of `magic_quotes_gpc` puts a visitor's text into its SQL as it comes. It arrives escaped once, wherever it stands, and
/// no script runs in a request that the start file did not see.
#[test]
fn a_site_that_counts_on_magic_quotes_runs_no_script_without_them() {
    let say = "<?php echo json_encode([$_GET, $_POST, $_COOKIE, $_REQUEST, array_map(static fn ($file) => $file['name'], $_FILES)]);";
    let rules = "php_flag magic_quotes_gpc on\nRewriteEngine on\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteRule ^(.*)$ index.php?url=$1 [QSA,L]\n";
    let (outcome, _repo) = build("router-quotes", &[("index.php", say), ("plain.php", say), ("note.txt", "TEXT"), (".htaccess", rules)]);
    let app = outcome.build_dir.join("app");
    let Some(without) = Server::start(&outcome, "") else { return };
    check(&without, &[("/note.txt", 200, "TEXT"), ("/", 500, "500\n"), ("/a/b", 500, "500\n"), ("/plain.php", 500, "500\n"), ("/plain.php/x", 500, "500\n")]);
    // As the app runner starts it: the start file, then the router, both at the top.
    let front = app.join("front.php");
    fs::write(&front, format!("<?php\nrequire '{0}/azrun-start.php';\nreturn require '{0}/{ROUTER_NAME}';\n", app.display())).unwrap();
    let with = Server::with(&app, &front);
    let body = "--b\r\nContent-Disposition: form-data; name=\"p[k'k]\"\r\n\r\np'p\r\n--b\r\nContent-Disposition: form-data; name=\"f\"; filename=\"f'f.txt\"\r\n\r\nx\r\n--b--\r\n";
    let post = |path: &str| format!("POST {path}?g=g%27g HTTP/1.1\r\nHost: old.example.test\r\nCookie: c=c%27c\r\nContent-Type: multipart/form-data; boundary=b\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let json = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap_or_else(|error| panic!("{error}: {text}"));
    let seen = |url: Option<&str>| {
        let mut get = json(r#"{"g": "g\\'g"}"#);
        let mut all = json(r#"{"g": "g\\'g", "p": {"k\\'k": "p\\'p"}, "c": "c\\'c"}"#);
        if let Some(url) = url {
            get["url"] = url.into();
            all["url"] = url.into();
        }
        serde_json::json!([get, { "p": { "k\\'k": "p\\'p" } }, { "c": "c\\'c" }, all, { "f": "f\\'f.txt" }])
    };
    for (path, url) in [("/it%27s/here", Some("it\\'s/here")), ("/plain.php", None)] {
        let (code, _, text) = with.ask(&post(path));
        assert_eq!((code, json(&text)), (200, seen(url)), "{path}");
    }
    check(&with, &[("/note.txt", 200, "TEXT")]);
    // A site that never asked for it gets the text as it came.
    let (outcome, _repo) = build("router-no-quotes", &[("index.php", SAY), (".htaccess", rules.split_once('\n').unwrap().1)]);
    if let Some(server) = Server::start(&outcome, "") {
        check(&server, &[("/it%27s", 200, "RAN /index.php rest= url=it's left=")]);
    }
}

/// The router of the build behind its start file, as the app runner puts them; `None` only where the run lets the tests that need PHP out.
fn behind_the_start_file(outcome: &Outcome) -> Option<Server> {
    if Command::new("php").arg("-v").output().is_err() {
        leave_out(Needs::Php, "php does not start");
        return None;
    }
    let app = outcome.build_dir.join("app");
    // The folder of the guest is the one of this machine here.
    let start = fs::read_to_string(app.join("azrun-start.php")).unwrap().replace("'/app/", &format!("'{}/", app.display()));
    fs::write(app.join("azrun-start.php"), start).unwrap();
    let front = app.join("front.php");
    fs::write(&front, format!("<?php\nrequire '{0}/azrun-start.php';\nreturn require '{0}/{ROUTER_NAME}';\n", app.display())).unwrap();
    Some(Server::with(&app, &front))
}

/// Wherever the old server was told to escape, the build does it, and the review names the line that counts and each one that says otherwise.
#[test]
fn a_site_escapes_whichever_file_asked_for_it() {
    let say = "<?php parse_str($_SERVER['QUERY_STRING'], $all); parse_str($_SERVER['QUERY_STRING']); echo $_GET['g'], ' ', $all['g'], ' ', $g, defined('BEFORE') ? ' BEFORE' : '';";
    let (on, off) = ("php_flag magic_quotes_gpc on\n", "php_flag magic_quotes_gpc off\n");
    let pages = [("index.php", say), ("forum/index.php", say)];
    for (name, files, why, said) in [
        ("quotes-off-below", vec![(".htaccess", on), ("forum/.htaccess", off)], ".htaccess:1 magic_quotes_gpc on", vec!["- .htaccess:1 `", "- forum/.htaccess:1 `"]),
        ("quotes-on-below", vec![(".htaccess", off), ("forum/.htaccess", on)], "forum/.htaccess:1 magic_quotes_gpc on", vec!["- .htaccess:1 `", "- forum/.htaccess:1 `"]),
        ("quotes-off-in-files", vec![(".htaccess", "php_flag magic_quotes_gpc on\n<Files \"api.php\">\nphp_flag magic_quotes_gpc off\n</Files>\n")], ".htaccess:1 magic_quotes_gpc on", vec!["- .htaccess:3 `"]),
        ("quotes-user-ini", vec![(".user.ini", "; the host\nmagic_quotes_gpc = On\nauto_prepend_file = /app/lib/before.php\nextension = mysql.so\n"), ("lib/before.php", "<?php define('BEFORE', 1);")], ".user.ini:2 magic_quotes_gpc on", vec!["## old-settings (1)", "- .user.ini:4 `extension`"]),
        ("quotes-php5-ini", vec![("forum/php5.ini", "[PHP]\nmagic_quotes_gpc=1\n")], "forum/php5.ini:2 magic_quotes_gpc on", vec!["## magic-quotes (1)"]),
        ("quotes-php-8", vec![(".htaccess", on), ("composer.json", "{\"require\": {\"php\": \">=8.1\"}}"), ("vendor/autoload.php", "<?php\n")], ".htaccess:1 magic_quotes_gpc on", vec!["## magic-quotes (1)"]),
    ] {
        let before = if name == "quotes-user-ini" { " BEFORE" } else { "" };
        let files: Vec<(&str, &str)> = pages.iter().copied().chain(files).collect();
        let (outcome, _repo) = build(name, &files);
        let router = fs::read_to_string(outcome.build_dir.join("app").join(ROUTER_NAME)).unwrap();
        assert!(router.contains(&format!("'escapes' => '{why}'")), "{name}: {router}");
        let review = fs::read_to_string(outcome.out_dir.join("php-review.md")).unwrap();
        assert!(said.iter().all(|line| review.contains(line)), "{name}: {review}");
        let Some(server) = behind_the_start_file(&outcome) else { return };
        let page = format!("g\\'g g\\'g g\\'g{before}");
        check(&server, &[("/?g=g%27g", 200, &page), ("/forum/?g=g%27g", 200, &page)]);
    }
    // Above the served folder, where Apache looked as well.
    let (outcome, _repo) = build("quotes-above", &[(".htaccess", on), ("composer.json", r#"{"require": {"slim/slim": "2.*"}}"#), ("vendor/autoload.php", "<?php\n"), ("public/index.php", say)]);
    assert_eq!(outcome.old_php.escaping.why().as_deref(), Some(".htaccess:1 magic_quotes_gpc on"));
    assert!(outcome.warnings.iter().any(|line| line == ".htaccess: outside the served folder, only what it says of who may read, of magic_quotes and of a start file counts"), "{:?}", outcome.warnings);
}

/// A router file that does not say whether its site needs the escaping, or says nothing that can be read, runs no script without the start file.
#[test]
fn rules_that_do_not_speak_of_the_escaping_are_closed() {
    let (outcome, _repo) = build("quotes-unsaid", &[("index.php", SAY), ("plain.php", SAY), ("note.txt", "TEXT")]);
    let router = outcome.build_dir.join("app").join(ROUTER_NAME);
    let text = fs::read_to_string(&router).unwrap();
    let field = "    'escapes' => false,\n";
    assert!(text.contains(field), "{text}");
    for damaged in ["", "    'escapes' => null,\n", "    'escapes' => 0,\n"] {
        fs::write(&router, text.replace(field, damaged)).unwrap();
        let Some(server) = Server::start(&outcome, "") else { return };
        check(&server, &[("/", 500, "500\n"), ("/plain.php", 500, "500\n"), ("/note.txt", 200, "TEXT")]);
    }
    fs::write(&router, text).unwrap();
    if let Some(server) = Server::start(&outcome, "") {
        check(&server, &[("/", 200, "RAN /index.php"), ("/plain.php", 200, "RAN /plain.php")]);
    }
}

/// `none` switches the file of the host off, and one that is named by its place in the package runs for the whole site.
#[test]
fn a_start_file_is_one_of_the_site_or_none() {
    let ini = |outcome: &Outcome| fs::read_to_string(outcome.build_dir.join("app/azrun.ini")).unwrap();
    let on = "php_flag magic_quotes_gpc on\n";
    let (outcome, _repo) = build("start-none", &[("index.php", SAY), (".htaccess", &format!("{on}php_value auto_prepend_file none\nphp_value auto_append_file None\n"))]);
    assert!(!ini(&outcome).contains("auto_append_file") && !fs::read_to_string(outcome.build_dir.join("app/azrun-start.php")).unwrap().contains("none"));
    if let Some(server) = behind_the_start_file(&outcome) {
        check(&server, &[("/", 200, "RAN /index.php")]);
    }
    let (outcome, _repo) = build("start-place", &[("index.php", SAY), ("inc/end.php", "<?php\n"), (".htaccess", "php_value auto_append_file /app/inc/end.php\n")]);
    assert!(ini(&outcome).contains("\nauto_append_file = /app/inc/end.php\n"), "{}", ini(&outcome));
}

/// A guard of the old site that is not certain stops the package: nothing is built, and each file that names one is in the message.
#[test]
fn a_guard_that_is_not_certain_makes_no_package() {
    let guard = "<?php if (empty($_COOKIE['in'])) { exit('SIGN IN'); }";
    let asks = |path: &str| format!("php_value auto_prepend_file {path}\n");
    let (admin, members) = (asks("/home/shop/htdocs/admin/auth.php"), asks("/home/shop/htdocs/members/auth.php"));
    for (name, files, code, words) in [
        ("guard-two-folders", vec![("admin/.htaccess", admin.as_str()), ("members/.htaccess", &members)], "pkg-start-file", vec!["admin/.htaccess:1", "members/.htaccess:1"]),
        ("guard-one-folder", vec![("admin/.user.ini", "auto_prepend_file = /app/admin/auth.php\n")], "pkg-start-file", vec!["admin/.user.ini:1 says /app/admin/auth.php, for a part of the site"]),
        ("guard-one-file", vec![(".htaccess", "<Files admin.php>\nphp_value auto_prepend_file /app/login.php\n</Files>\n")], "pkg-start-file", vec![".htaccess:2 says /app/login.php, for a part of the site"]),
        ("guard-outside", vec![(".htaccess", "php_value auto_prepend_file /home/shop/private/login.php\n")], "pkg-start-file", vec!["/home/shop/private/login.php", "if login.php is that file, write /app/login.php in a copy of this settings file"]),
        ("guard-relative", vec![(".user.ini", "auto_prepend_file = ../auth.php\n")], "pkg-start-file", vec![".user.ini:1: auto_prepend_file is ../auth.php"]),
        ("guard-unread", vec![("php.ini", "auto_prepend_file = \"/app/login.php\n")], "pkg-start-file", vec!["php.ini:1 says something of auto_prepend_file that cannot be read"]),
    ] {
        let files: Vec<(&str, &str)> = [("index.php", SAY), ("login.php", guard), ("auth.php", guard), ("admin/auth.php", guard), ("members/auth.php", guard)].into_iter().chain(files).collect();
        let repo = fixture(name, &files);
        let outcome = prepare(&request(repo.path())).unwrap();
        assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), [code], "{name}: {:?}", outcome.refusals);
        let said = format!("{} {}", outcome.refusals[0].text, outcome.refusals[0].fix);
        assert!(words.iter().all(|word| said.contains(word)), "{name}: {said}");
        assert!(!outcome.build_dir.join("app").exists(), "{name}: nothing is built");
    }
}

/// A file above the served folder guards what is below it: a password and a closed site make no package, a rule for files by name goes with the
/// site, and the usual pair (the top folder closed, the served one open) is packaged as before.
#[test]
fn a_guard_above_the_served_folder_is_kept_or_makes_no_package() {
    let site = [("composer.json", r#"{"require": {"slim/slim": "2.*"}}"#), ("vendor/autoload.php", "<?php\n"), ("public/index.php", SAY), ("public/keys.txt", "SECRET"), ("public/a.txt", "TEXT")];
    let with = |more: &[(&'static str, &'static str)]| site.iter().copied().chain(more.iter().copied()).collect::<Vec<_>>();
    for (name, more, code, said) in [
        ("above-closed", vec![(".htaccess", "Order allow,deny\nDeny from all\n"), ("public/.htaccess", "Options -Indexes\n")], "pkg-closed", vec![".htaccess closes the whole site"]),
        ("above-closed-2", vec![(".htaccess", "Require all denied\n")], "pkg-closed", vec![".htaccess closes the whole site"]),
    ] {
        let repo = fixture(name, &with(&more));
        let outcome = prepare(&request(repo.path())).unwrap();
        assert!(!outcome.refusals.is_empty() && outcome.refusals.iter().all(|refusal| refusal.code == code), "{name}: {:?}", outcome.refusals);
        assert!(said.iter().all(|words| outcome.refusals.iter().any(|refusal| refusal.text.starts_with(words))), "{name}: {:?}", outcome.refusals);
        assert!(!outcome.build_dir.join("app").exists(), "{name}: nothing is built");
    }
    // A password above it closes the whole site: only who has signed in at the proxy gets it.
    let repo = fixture("above-password", &with(&[(".htaccess", "AuthType Basic\nAuthUserFile /home/shop/.htpasswd\nRequire valid-user\n")]));
    let outcome = prepare(&request(repo.path())).unwrap();
    assert_eq!((outcome.refusals.as_slice(), outcome.rules.require.as_slice()), (&[][..], &["/*".to_string()][..]));
    for (name, more, keys) in [
        ("above-none", vec![], 200),
        ("above-usual", vec![(".htaccess", "Order deny,allow\nDeny from all\n"), ("public/.htaccess", "Order allow,deny\nAllow from all\n")], 200),
        ("above-rewrites", vec![(".htaccess", "RewriteEngine On\nRewriteRule ^(.*)$ public/$1 [L]\n")], 200),
        ("above-files", vec![(".htaccess", "<Files keys.txt>\nRequire all denied\n</Files>\n")], 403),
    ] {
        let (outcome, _repo) = build(name, &with(&more));
        if let Some(server) = Server::start(&outcome, "public") {
            check(&server, &[("/", 200, "RAN /index.php"), ("/a.txt", 200, "TEXT"), ("/keys.txt", keys, if keys == 200 { "SECRET" } else { "403" })]);
        }
    }
}

/// A settings file that is a link was not read, so nobody knows what it closed.
#[cfg(unix)]
#[test]
fn a_settings_file_that_is_a_link_makes_no_package() {
    for name in [".htaccess", "admin/.user.ini", "php5.ini"] {
        let repo = fixture("settings-link", &[("index.php", SAY), ("admin/index.php", SAY)]);
        std::os::unix::fs::symlink("/home/shop/settings", repo.path().join(name)).unwrap();
        let outcome = prepare(&request(repo.path())).unwrap();
        assert_eq!(outcome.refusals.iter().map(|refusal| (refusal.code, refusal.text.starts_with(name))).collect::<Vec<_>>(), [("pkg-settings-unread", true)], "{:?}", outcome.refusals);
    }
}

/// Settings files have passwords in them, and the old server had them outside its pages or closed.
#[test]
fn no_settings_file_is_sent() {
    let secret = "; SECRET\nprecision = 14\n";
    let (outcome, _repo) = build(
        "settings-closed",
        &[("index.php", SAY), ("php.ini", secret), ("php5.ini", secret), (".user.ini", secret), ("img/a.png", "PNG"), ("img/Old.INI", secret), ("lib/db.ini", secret), ("lib/.htaccess", "# SECRET\n"), ("lib/.htpasswd", "SECRET:x\n"), ("lib/a.txt", "TEXT")],
    );
    let rules = fs::read_to_string(outcome.build_dir.join("azproxy.json")).unwrap();
    assert!(rules.contains("\"*.ini\"") && !rules.contains("\"/img/\""), "the proxy closes them, and sends no folder by itself that has one: {rules}");
    let Some(server) = Server::start(&outcome, "") else { return };
    for path in ["/php.ini", "/php5.ini", "/.user.ini", "/azrun.ini", "/img/Old.INI", "/lib/db.ini", "/lib/db.ini/x", "/lib//db%2eini", "/.htaccess", "/lib/.htaccess", "/lib/.htpasswd"] {
        let (code, _, text) = server.get(path);
        assert!([403, 404].contains(&code) && !text.contains("SECRET") && !text.contains("precision"), "{path}: {code} {text:.60?}");
    }
    check(&server, &[("/lib/a.txt", 200, "TEXT"), ("/img/a.png", 200, "PNG"), ("/", 200, "RAN /index.php")]);
}

#[test]
fn a_rule_that_forbids_all_but_a_few_paths() {
    let (outcome, _repo) = build(
        "router-all-but",
        &[
            (".htaccess", "RewriteEngine On\nRewriteRule !^(index\\.php|ok\\.txt|img/.*)$ - [F]\n"),
            ("index.php", SAY),
            ("tool.php", SAY),
            ("ok.txt", "OK"),
            ("hidden.txt", "SECRET"),
            ("img/a.png", "PNG"),
        ],
    );
    let Some(server) = Server::start(&outcome, "") else { return };
    check(&server, &[("/index.php", 200, "RAN /index.php"), ("/ok.txt", 200, "OK"), ("/img/a.png", 200, "PNG"), ("/hidden.txt", 403, ""), ("/tool.php", 403, ""), ("/./tool.php", 403, ""), ("/index.php/../tool.php", 403, "")]);
}

#[test]
fn addresses_that_are_no_files_reach_the_site_without_a_htaccess() {
    let wordpress = [("wp-load.php", "<?php\n"), ("wp-includes/version.php", "<?php\n"), ("index.php", SAY), ("wp-content/a.css", "CSS")];
    let (outcome, _repo) = build("router-wordpress", &wordpress);
    if let Some(server) = Server::start(&outcome, "") {
        check(&server, &[("/", 200, "RAN /index.php"), ("/hallo-welt/", 200, "RAN /index.php"), ("/2026/12/hallo", 200, "RAN /index.php"), ("/wp-content/a.css", 200, "CSS"), ("/wp-content/", 403, "")]);
    }
    let (outcome, _repo) = build("router-slim", &[("composer.json", r#"{"require": {"slim/slim": "4.*"}}"#), ("vendor/autoload.php", "<?php\n"), ("public/index.php", SAY)]);
    if let Some(server) = Server::start(&outcome, "public") {
        check(&server, &[("/", 200, "RAN /index.php"), ("/users/7", 200, "RAN /index.php")]);
    }
    // A blog in a folder of a site of plain PHP: its addresses are its own, and a missing page of the site is missing.
    let mut files = vec![("index.php".to_string(), SAY), ("kontakt.php".to_string(), SAY)];
    files.extend(wordpress.iter().map(|(path, text)| (format!("blog/{path}"), *text)));
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), *text)).collect();
    let (outcome, _repo) = build("router-blog", &files);
    if let Some(server) = Server::start(&outcome, "") {
        check(&server, &[("/kontakt.php", 200, "RAN /kontakt.php"), ("/blog/2026/12/hallo", 200, "RAN /blog/index.php"), ("/blog/", 200, "RAN /blog/index.php"), ("/gone", 404, "")]);
    }
}

#[test]
fn a_page_with_another_address_is_asked_for_its_script_and_endings_are_one_list() {
    let (outcome, _repo) = build(
        "router-page-map",
        &[
            (".htaccess", "<Files admin.php>\nDeny from all\n</Files>\n<Files \"*.[Tt][Ss][Vv]\">\nDeny from all\n</Files>\n<FilesMatch \"^(a\\~b|x)\\.txt$\">\nDeny from all\n</FilesMatch>\nRewriteEngine On\nRewriteRule ^verwaltung/?$ admin.php [L]\nRewriteRule ^wir/?$ about.php [L]\n"),
            ("index.php", SAY),
            ("admin.php", SAY),
            ("about.php", SAY),
            ("a.tsv", "SECRET"),
            ("lib/a~b.txt", "SECRET"),
            ("lib/ab.txt", "OPEN"),
            ("old/a.php8", SAY),
            ("old/b.pht", SAY),
            ("src/a.phps", "SECRET <?php"),
        ],
    );
    assert!(outcome.rules.refused.is_empty() && !fs::read_to_string(outcome.build_dir.join("azproxy.json")).unwrap().contains("\"/old/\""));
    let Some(server) = Server::start(&outcome, "") else { return };
    check(
        &server,
        &[
            ("/admin.php", 403, ""),
            ("/verwaltung", 403, ""),
            ("/verwaltung/", 403, ""),
            ("/wir", 200, "RAN /about.php"),
            ("/a.tsv", 403, ""),
            ("/lib/a~b.txt", 403, ""),
            ("/lib/ab.txt", 200, "OPEN"),
            ("/old/a.php8", 200, "RAN /old/a.php8"),
            ("/old/b.pht", 200, "RAN /old/b.pht"),
            ("/src/a.phps", 403, ""),
        ],
    );
}
