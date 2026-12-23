//! The router of a packaged site in the PHP server: the build of a small site is served by `php -S` and asked over a socket, with the
//! paths as they are written here. PHP has to be on the machine; `AZL_NO_PHP=1` says that it is not, and that the router goes untested.

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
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
    /// Serves the folder `docroot` of the build with its router. `None` only where the machine is said to have no PHP.
    fn start(outcome: &Outcome, docroot: &str) -> Option<Server> {
        if std::env::var_os("AZL_NO_PHP").is_some() {
            eprintln!("AZL_NO_PHP is set: the router was NOT run");
            return None;
        }
        let root = outcome.build_dir.join("app").join(docroot);
        // A port that is free now can be taken by another test before PHP has it: then PHP ends at once, and another one is tried.
        let server = (0..10).find_map(|_| Server::on_a_port(&root)).expect("php -S gets no port");
        Some(server)
    }

    fn on_a_port(root: &std::path::Path) -> Option<Server> {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        // Without the settings of the build: they name /app, which is the folder in the app runner only.
        let child = Command::new("php")
            .args(["-n", "-d", "display_errors=1", "-S", &format!("127.0.0.1:{port}"), "-t"])
            .arg(root)
            .arg(root.join(ROUTER_NAME))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("php is on the machine that tests the router (or AZL_NO_PHP=1 says it is not)");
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

    /// The status, the head and the body of the answer to `GET path`, sent as it is.
    fn get(&self, path: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        // In one piece: the PHP server does not read a head that comes in small ones, and the app runner sends it whole.
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: old.example.test\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        (head.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0), head.to_string(), body.to_string())
    }
}

fn build(what: &str, files: &[(&str, &str)]) -> (Outcome, impl Sized) {
    let repo = fixture(what, files);
    let request = Request {
        repo: repo.path(),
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
    };
    let outcome = prepare(&request).unwrap();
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
