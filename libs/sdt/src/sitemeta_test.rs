use super::*;
use crate::sitemeta_run::Processes;

fn options() -> Options {
    Options { mode: Mode::Author, program_version: "0.2.0".to_string() }
}

fn read(text: &str) -> Result<SiteMeta> {
    parse(text, &options(), &Limits::default())
}

fn ok(text: &str) -> SiteMeta {
    read(text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

const HEAD: &str = "format = 2\nmin_azproxy = \"0.2.0\"\n";
const SITE: &str = "[site]\nname = \"Example Docs\"\nhosts = [\"docs.example.org\"]\nkind = \"static\"\n";

/// A static site whose file holds `root` before the tables and `tables` after the site table.
fn site(root: &str, tables: &str) -> String {
    format!("{HEAD}{root}{SITE}{tables}")
}

fn refused(text: &str, code: &str, part: &str) {
    let error = read(text).unwrap_err();
    assert_eq!(error.code, code, "{error}\n{text}");
    assert!(error.detail.contains(part), "{part:?} is not in {:?}\n{text}", error.detail);
    assert!(error.detail.starts_with("sdt.toml"), "{}", error.detail);
    refused_as_json(text, code);
}

/// The same site as an `azproxy.json` is refused with the same code, by the same checks, and in the words of that file.
fn refused_as_json(text: &str, code: &str) {
    // The syntax, the format number, the tables of the packager and the kind php are no part of what the two forms have in common.
    let own = ["sdt-toml-syntax", "sdt-toml-table"].contains(&code) || !text.lines().any(|line| line == "format = 2") || text.contains("[build]") || text.contains("kind = \"php\"");
    if own {
        return;
    }
    let json = crate::sitefile::json_of_signed(text).unwrap();
    let error = crate::sitefile::parse(&json, if code == "sdt-toml-version" { "0.2.0" } else { crate::pack::AZPROXY_VERSION }).expect_err(&json);
    assert_eq!(error.code, code, "{error}\n{json}");
    for word in ["sdt.toml", "[[", "] table", " = \""] {
        assert!(!error.detail.contains(word), "{word:?} is a word of the old form: {error}\n{json}");
    }
}

const STATIC_EXAMPLE: &str = r#"format = 2
min_azproxy = "0.2.0"

[site]
name = "Example Docs"
hosts = ["docs.example.org"]
kind = "static"

[package]
root = "."
exclude = ["*.map"]

[routes]
index = ["index.html"]
not_found = "/404.html"

[[redirect]]
from = "/guide/*"
to = "/docs/*"
status = 301

[[header]]
match = "/*"
set = { X-Content-Type-Options = "nosniff", Referrer-Policy = "same-origin" }

[[cache]]
match = "/assets/*"
ttl = "1y"
immutable = true

[[cache]]
match = "*.html"
ttl = "0"
revalidate = true

[[cache]]
match = "/*"
ttl = "1h"
stale_while_revalidate = "1d"

[optimize]
variants = ["br", "gzip"]
hashed_names = "detect"

[health]
path = "/"
expect = [200]

[deploy]
percent = 100
preview = false
"#;

const WORDPRESS_EXAMPLE: &str = r#"format = 2
min_azproxy = "0.2.0"
header = [
  { match = "/*", set = { Referrer-Policy = "strict-origin-when-cross-origin", Permissions-Policy = "camera=(), microphone=(), geolocation=()" } },
  { match = "/wp-admin/*", set = { X-Robots-Tag = "noindex" } },
  { match = "/wp-login.php", set = { X-Robots-Tag = "noindex" } },
]
cache = [
  { match = "/wp-includes/*", ttl = "7d" }, { match = "/wp-content/themes/*", ttl = "7d" },
  { match = "/wp-content/plugins/*", ttl = "7d" }, { match = "/wp-content/uploads/*", ttl = "30d" },
]
limit = [
  { match = "/wp-login.php", method = "POST", per_address = "5/min", per_site = "60/min" },
  { match = "/wp-comments-post.php", method = "POST", per_address = "6/min" },
  { match = "/wp-json/*", method = "POST", per_address = "30/min" },
  { match = "/*", scope = "app", per_address = "60/min" },
]
[site]
name = "Example Blog"
hosts = ["blog.example.org"]   # the first host is ${HOST}; WordPress redirects the others to it
kind = "wasix"
[package]
root = "app"
exclude = ["wp-content/uploads/*", "wp-content/database/*", "wp-content/cache/*", "*.log", "*.sqlite", "*.sqlite-journal"]
[optimize]
variants = ["gzip"]
[run]
runtime = { tool = "php", version = "8.3.2102", sha256 = "sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407" }
command = ["php", "-c", "/app/azrun.ini", "-S", "127.0.0.1:${PORT}", "-t", "/app", "/app/azrun-router.php"]
port = "auto"
workdir = "/app"
network = "loopback"
overlap = false
secrets = ["WP_SECRET"]
limits = { memory_mb = 512, request_seconds = 60, body_mb = 64, concurrency = 1, queue = 32, queue_seconds = 10, start_seconds = 120, drain_seconds = 30 }
mount = [
  { guest = "/app", from = "tree" },
  { guest = "/data/db", persist = "db", quota_mb = 512, exclusive = true, preview = "copy" },
  { guest = "/data/uploads", persist = "uploads", quota_mb = 2048, preview = "ro" },
  { guest = "/data/backup", persist = "backup", quota_mb = 2048, preview = "empty" },
  { guest = "/data/cache", persist = "cache", quota_mb = 256, preview = "empty" },
]
job = [
  { name = "wp-cron", command = ["php", "-c", "/app/azrun.ini", "/app/wp-cron.php"], every = "5m", timeout_seconds = 60 },
  { name = "db-backup", command = ["php", "-c", "/app/azrun.ini", "/app/azrun-backup.php", "keep=14"], every = "6h", timeout_seconds = 300 },
  { name = "db-snapshot", command = ["php", "-c", "/app/azrun.ini", "/app/azrun-backup.php", "snapshot", "keep=3"], when = "before-switch", timeout_seconds = 300 },
]
[run.env]
WP_HOME = "https://${HOST}"
WP_ENVIRONMENT_TYPE = "production"
WP_DB_DIR = "/data/db"
WP_UPLOADS_DIR = "/data/uploads"
WP_SECRET = "${secret:WP_SECRET}"
TZ = "UTC"
[routes]
# no [[rewrite]]: azrun-router.php maps every path that is no file to /index.php, with REQUEST_URI untouched
error_503 = "/azrun-503.html"
deny = ["/wp-config.php", "/wp-cron.php", "/xmlrpc.php", "/readme.html", "/license.txt", "/azrun-*", "/wp-admin/includes/*", "/wp-content/database/*", "/.git*", "/.ht*", "/.env*", "*.sqlite"]
static = [
  { prefix = "/wp-includes/", from = "tree" }, { prefix = "/wp-content/themes/", from = "tree" },
  { prefix = "/wp-content/plugins/", from = "tree" }, { prefix = "/wp-content/uploads/", from = "mount:uploads" },
]
[app_cache]
ttl = "60s"
stale_while_revalidate = "10m"
stale_if_error = "1h"
max_entry_kb = 512
max_mb = 8
max_variants_per_path = 8
ignore_query = ["utm_*", "fbclid", "gclid", "msclkid", "mc_*", "_ga"]
bypass = ["/wp-admin/*", "/wp-login.php", "/wp-comments-post.php", "/wp-json/*"]
bypass_query = ["s", "preview", "preview_id", "preview_nonce", "replytocom", "customize_changeset_uuid"]
allow_cookies = ["azp-bucket", "_ga*", "_gid", "_gat*", "_fbp", "_gcl_*"]
warm = ["/", "/?p=1"]
[health]
path = "/azrun-health.php"
expect = [200]
wait_seconds = 120
interval_seconds = 30
fail_after = 3
[deploy]
percent = 100
first = "staged"
preview = true
"#;

const CLIENT_EXAMPLE: &str = r#"format = 2
[site]
name = "Meet"
hosts = ["meet.example.org"]
kind = "client-run"
[client]
requires = ["opfs"]
[client.app]
shell = "/index.html"
state = { persist = "opfs", quota_mb = 100 }
network = ["api.example.org"]
[[client.runtimes]]
id = "engine"
src = "/az/engine.wasm"
load = "eager"
requires = ["wasm"]
"#;

#[test]
fn the_static_example_of_the_design_is_read() {
    let meta = ok(STATIC_EXAMPLE);
    assert_eq!(meta.site.kind, Kind::Static);
    assert_eq!(meta.site.hosts, ["docs.example.org"]);
    assert_eq!(meta.package, Package { root: ".".to_string(), exclude: vec!["*.map".to_string()], allow: Vec::new(), browser_check: true, browser_baseline: None, busy_banner: true });
    assert_eq!(meta.redirects, [Redirect { from: "/guide/*".to_string(), to: "/docs/*".to_string(), status: 301 }]);
    assert_eq!(meta.headers[0].set, [("X-Content-Type-Options".to_string(), "nosniff".to_string()), ("Referrer-Policy".to_string(), "same-origin".to_string())]);
    assert_eq!(meta.caches.iter().map(|rule| rule.ttl).collect::<Vec<_>>(), [YEAR_SECONDS, 0, 3600]);
    assert!(meta.caches[0].immutable && meta.caches[1].revalidate);
    assert_eq!(meta.caches[2].stale_while_revalidate, Some(86_400));
    assert_eq!(meta.optimize.variants, [Variant::Br, Variant::Gzip]);
    assert_eq!(meta.deploy, Deploy { percent: Some(100), preview: false, first: First::Live, go_back: GoBack::default() });
    assert_eq!(meta.health.as_ref().map(|health| health.path.as_str()), Some("/"));
    assert!(meta.run.is_none() && meta.generated.is_none());
}

#[test]
fn the_wordpress_example_of_the_design_is_read_in_full() {
    // C1 to C12 of the WordPress design of 2026-12-17, as one file.
    let meta = ok(WORDPRESS_EXAMPLE);
    assert_eq!(meta.site.kind, Kind::Wasix);
    assert_eq!(meta.package.root, "app", "C1");
    let run = meta.run.as_ref().unwrap();
    assert!(matches!(&run.program, run::Program::Package { tool, version, .. } if tool == "php" && version == "8.3.2102"), "C9");
    assert_eq!(run.command[0], "php");
    assert_eq!((run.command[3].as_str(), run.command[4].as_str()), ("-S", "127.0.0.1:${PORT}"));
    assert_eq!(run.port, run::Port::Auto);
    assert_eq!(run.secrets, ["WP_SECRET"], "C3: one secret");
    assert!(!run.overlap, "C5");
    assert_eq!((run.limits.memory_mb, run.limits.site_memory_mb), (512, None));
    assert_eq!(run.limits.start_seconds, 120);
    assert_eq!(run.mounts.len(), 5);
    assert!(matches!(&run.mounts[1].source, run::MountSource::Persist { name, exclusive: true, preview: run::PreviewMode::Copy, .. } if name == "db"));
    assert_eq!(run.jobs.len(), 3);
    assert_eq!(run.jobs[0].when, run::When::Every(300));
    assert_eq!(run.jobs[2].when, run::When::BeforeSwitch);
    assert_eq!(run.env.iter().find(|(name, _)| name == "WP_HOME").map(|(_, value)| value.as_str()), Some("https://${HOST}"));
    assert_eq!(meta.routes.error_503.as_deref(), Some("/azrun-503.html"));
    assert_eq!(meta.routes.deny.len(), 12);
    assert_eq!(meta.routes.statics.len(), 4);
    assert_eq!(meta.routes.statics[3], StaticRoute { prefix: "/wp-content/uploads/".to_string(), from: Source::Mount("uploads".to_string()) }, "C6");
    assert_eq!(meta.limits.len(), 4, "C12");
    assert!(meta.limits[3].app_only);
    assert_eq!(meta.limits[0].per_address, Some(run::Rate { count: 5, per_seconds: 60 }));
    let cache = meta.app_cache.as_ref().unwrap();
    assert_eq!((cache.ttl, cache.stale_while_revalidate, cache.stale_if_error), (60, 600, 3600), "C8");
    assert_eq!(cache.allow_cookies.len(), 6);
    assert_eq!(cache.warm, ["/", "/?p=1"]);
    assert_eq!(meta.health.as_ref().unwrap().path, "/azrun-health.php", "C7");
    assert_eq!(meta.deploy, Deploy { percent: Some(100), preview: true, first: First::Staged, go_back: GoBack::default() }, "C5 and C11");
    assert_eq!(meta.optimize.variants, [Variant::Gzip], "C13");
    assert_eq!(meta.headers.len(), 3);
    assert_eq!(meta.caches.len(), 4);
}

#[test]
fn the_client_run_example_uses_the_checks_of_the_app_declaration() {
    let meta = ok(CLIENT_EXAMPLE);
    let client = meta.client.as_ref().unwrap();
    assert_eq!(client.app.as_ref().map(|app| (app.shell.as_str(), app.quota_mb)), Some(("/index.html", 100)));
    assert_eq!(client.runtimes[0].id, "engine");
    assert_eq!(client.requires, ["opfs"]);
    refused(&CLIENT_EXAMPLE.replace("requires = [\"opfs\"]\n[client.app]", "[client.app]"), "sdt-toml-value", "so the requires of the site must list");
    refused(&CLIENT_EXAMPLE.replace("persist = \"opfs\"", "persist = \"disk\""), "sdt-toml-value", "persist");
    refused(&CLIENT_EXAMPLE.replace("[client.app]\n", "[client.app]\nspeed = 1\n"), "sdt-toml-key", "speed");
    refused(&CLIENT_EXAMPLE.replace("kind = \"client-run\"", "kind = \"static\""), "sdt-toml-kind", "has no [client] table");
    refused(&CLIENT_EXAMPLE.replace("[client.app]", "[client.old]"), "sdt-toml-key", "old");
}

#[test]
fn an_unknown_key_names_its_table_the_line_and_the_nearest_key() {
    refused(&site("", "[[cache]]\nmatch = \"/*\"\nttl_s = \"1h\"\n"), "sdt-toml-key", "[[cache]] 1 line 9: the key ttl_s is not known here; the nearest is ttl (example: ttl = \"1h\")");
    refused(&site("", "[site2]\n"), "sdt-toml-key", "site2");
    refused(&site("hostz = 1\n", ""), "sdt-toml-key", "line 3");
    let far = read(&site("", "[deploy]\nzzzzzzzz = 1\n")).unwrap_err();
    assert!(far.detail.contains("the keys are percent, preview, first, go_back, go_back_requests, go_back_percent"), "{far}");
}

#[test]
fn the_way_back_is_a_setting_of_the_site() {
    let text = site("", "[deploy]\ngo_back = false\ngo_back_requests = 200\ngo_back_percent = 5\n");
    refused(&text, "sdt-toml-version", "go_back needs min_azproxy = \"0.3.0\"");
    let newer = Options { program_version: "0.3.0".to_string(), ..options() };
    let meta = parse(&text.replace("0.2.0", "0.3.0"), &newer, &Limits::default()).unwrap();
    assert_eq!(meta.deploy.go_back, GoBack { on: false, requests: 200, percent: 5 });
    refused(&site("", "[deploy]\ngo_back_percent = 101\n"), "sdt-toml-value", "from 0 to 100");
}

#[test]
fn the_generated_tables_are_refused_in_the_author_part() {
    for table in ["[build]\nversion = 1\n", "[sign]\nfile = \"sdt.sig\"\n", "[files]\n"] {
        let name = &table[1..table.find(']').unwrap()];
        refused(&site("", table), "sdt-toml-table", &format!("[{name}] is written by azproxy package: remove it"));
    }
}

#[test]
fn format_and_min_azproxy_are_checked() {
    refused("[site]\n", "sdt-toml-missing", "format is missing");
    refused(&site("", "").replace("format = 2", "format = 3"), "sdt-toml-version", "this program reads format 2");
    refused(&site("", "").replace("0.2.0", "0.3.0"), "sdt-toml-version", "min_azproxy = \"0.3.0\" asks for a newer azproxy than 0.2.0: azproxy update");
    refused(&site("", "").replace("\"0.2.0\"", "\"0.2\""), "sdt-toml-value", "of the form 0.2.0");
    refused(&site("", "").replace("format = 2", "format = \"2\""), "sdt-toml-type", "format is text");
    let older = parse(&site("", "").replace("0.2.0", "0.1.9"), &options(), &Limits::default());
    assert!(older.is_ok());
}

#[test]
fn the_site_table_is_checked() {
    refused("format = 2\n", "sdt-toml-missing", "[site] is missing");
    refused(&site("", "").replace("docs.example.org", "Docs.Example.org"), "sdt-toml-value", "\"Docs.Example.org\" is written docs.example.org (lower case)");
    refused(&site("", "").replace("docs.example.org", "https://docs.example.org"), "sdt-toml-value", "is no host name");
    refused(&site("", "").replace("[\"docs.example.org\"]", "[]"), "sdt-toml-missing", "hosts holds 1 to 8");
    refused(&site("", "").replace("[\"docs.example.org\"]", "[\"a.example.org\", \"a.example.org\"]"), "sdt-toml-value", "written twice");
    refused(&site("", "").replace("[\"docs.example.org\"]", &format!("[{}]", vec!["\"a.example.org\""; 9].join(", "))), "sdt-toml-value", "the most is 8");
    refused(&site("", "").replace("name = \"Example Docs\"", "name = \"\""), "sdt-toml-value", "1 to 256 bytes");
    refused(&site("", "").replace("\"static\"", "\"handler\""), "sdt-toml-value", "reserved");
    refused(&site("", "").replace("\"static\"", "\"php\""), "sdt-toml-value", "none of static, wasix and client-run");
}

#[test]
fn the_tables_of_the_kind_are_there_and_no_other() {
    refused(&site("", "").replace("\"static\"", "\"wasix\""), "sdt-toml-kind", "needs a [run] table with a command");
    refused(&site("", "[run]\nmodule = \"files/a.wasm\"\ncommand = [\"a\"]\n"), "sdt-toml-kind", "kind = \"static\" has no [run] table: remove it, or set kind = \"wasix\"");
    refused(&site("", "[app_cache]\nttl = \"1m\"\n"), "sdt-toml-kind", "has no [app_cache] table");
    refused(&site("", "[[limit]]\nmatch = \"/*\"\nscope = \"app\"\nper_address = \"1/s\"\n"), "sdt-toml-kind", "has no app");
    refused(&site("", "[routes]\ndeny = [\"/x\"]\n"), "sdt-toml-kind", "deny is for kind = \"wasix\"");
    refused(&site("", "[routes]\npreview_only = [\"/x\"]\n"), "sdt-toml-kind", "preview_only is for kind = \"wasix\"");
    refused(&site("", "").replace("\"static\"", "\"client-run\""), "sdt-toml-kind", "needs a [client.app] table");
    let wasix = WORDPRESS_EXAMPLE.replace("[health]\n", "[client]\nrequires = []\n[health]\n");
    refused(&wasix, "sdt-toml-kind", "has no [client] table");
}

#[test]
fn routes_are_read_and_their_patterns_are_checked() {
    let meta = ok(&site("", "[routes]\nindex = [\"index.html\", \"default.htm\"]\nnot_found = \"/gone.html\"\nerror_403 = \"/403.html\"\nerror_500 = \"/500.html\"\n[[rewrite]]\nfrom = \"/*\"\nto = \"/index.html\"\n[[rewrite]]\nfrom = \"/blog/:slug\"\nto = \"/posts/:slug.html\"\nonly_if_missing = false\n"));
    assert_eq!(meta.routes.index, ["index.html", "default.htm"]);
    assert_eq!(meta.routes.not_found, "/gone.html");
    assert_eq!(meta.routes.error_403.as_deref(), Some("/403.html"));
    assert!(meta.rewrites[0].only_if_missing, "a rewrite that takes a file away has to be asked for");
    assert!(!meta.rewrites[1].only_if_missing);
    refused(&site("", "[routes]\nindex = [\"a/b\"]\n"), "sdt-toml-value", "plain file name");
    refused(&site("", "[routes]\nindex = [\"a\\tb\"]\n"), "sdt-toml-value", "control character");
    refused(&site("", "[routes]\nnot_found = \"404.html\"\n"), "sdt-toml-value", "starts with /");
    refused(&site("", "[[redirect]]\nfrom = \"/a/*/b\"\nto = \"/c\"\n"), "sdt-toml-value", "star in the middle");
    refused(&site("", "[[redirect]]\nfrom = \"/a\"\nto = \"/c/*\"\n"), "sdt-toml-value", "from has none");
    refused(&site("", "[[redirect]]\nfrom = \"/a/:x\"\nto = \"/c/:y\"\n"), "sdt-toml-value", ":y");
    refused(&site("", "[[redirect]]\nfrom = \"/a\"\nto = \"/c\"\nstatus = 200\n"), "sdt-toml-value", "300");
    refused(&site("", "[[redirect]]\nfrom = \"/a\"\nto = \"/c\"\nstatus = 304\n"), "sdt-toml-value", "one of 301");
    refused(&site("", "[[redirect]]\nfrom = \"/a\"\nto = \"c\"\n"), "sdt-toml-value", "starts with /");
    refused(&site("", "[[rewrite]]\nfrom = \"/a\"\nto = \"https://example.org/\"\n"), "sdt-toml-value", "starts with /");
    assert!(read(&site("", "[[redirect]]\nfrom = \"/a\"\nto = \"https://example.org/x\"\n")).is_ok());
}

#[test]
fn a_loop_of_redirects_and_a_chain_of_more_than_eight_are_refused() {
    refused(&site("", "[[redirect]]\nfrom = \"/old\"\nto = \"/new\"\n[[redirect]]\nfrom = \"/new\"\nto = \"/old\"\n"), "sdt-toml-route", "/new and /old send visitors to each other (a loop of 2): change one target");
    refused(&site("", "[[redirect]]\nfrom = \"/a/*\"\nto = \"/a/x/*\"\n"), "sdt-toml-route", "redirects follow each other from /a/x, and the most is 8");
    let chain: String = (0..10).map(|n| format!("[[redirect]]\nfrom = \"/s{n}\"\nto = \"/s{}\"\n", n + 1)).collect();
    refused(&site("", &chain), "sdt-toml-route", "9 redirects follow each other from /s0, and the most is 8");
    let short: String = (0..4).map(|n| format!("[[redirect]]\nfrom = \"/s{n}\"\nto = \"/s{}\"\n", n + 1)).collect();
    assert!(read(&site("", &short)).is_ok());
    let many: String = (0..1025).map(|n| format!("[[rewrite]]\nfrom = \"/r{n}\"\nto = \"/index.html\"\n")).collect();
    refused(&site("", &many), "sdt-toml-value", "the most is 1024");
}

#[test]
fn headers_are_on_the_allow_list() {
    refused(&site("", "[[header]]\nmatch = \"/*\"\nset = { Set-Cookie = \"a=b\" }\n"), "sdt-toml-value", "Set-Cookie is set by the app, not by sdt.toml: the headers you can set are Cache-Control");
    for header in ["ETag", "Vary", "Content-Encoding", "Strict-Transport-Security", "Content-Length"] {
        refused(&site("", &format!("[[header]]\nmatch = \"/*\"\nset = {{ {header} = \"x\" }}\n")), "sdt-toml-value", "is computed by the proxy or set by the app");
    }
    refused(&site("", "[[header]]\nmatch = \"/*\"\nset = { Referrer-Policy = \"a\\nb\" }\n"), "sdt-toml-value", "without line breaks");
    refused(&site("", "[[header]]\nmatch = \"/*\"\n"), "sdt-toml-missing", "set is missing");
    refused(&site("", "[[header]]\nmatch = \"/*\"\nset = { referrer-policy = \"a\", Referrer-Policy = \"b\" }\n"), "sdt-toml-value", "set twice");
    assert_eq!(ok(&site("", "[[header]]\nmatch = \"/*\"\nset = { referrer-policy = \"a\" }\n")).headers[0].set[0].0, "Referrer-Policy");
}

#[test]
fn cache_rules_have_their_forms() {
    for ttl in ["1h", "30s", "10m", "1d", "1y", "0"] {
        ok(&site("", &format!("[[cache]]\nmatch = \"/*\"\nttl = \"{ttl}\"\n")));
    }
    for ttl in ["2y", "366d", "1w", "h", "-1h", "01h", "1.5h", "forever"] {
        refused(&site("", &format!("[[cache]]\nmatch = \"/*\"\nttl = \"{ttl}\"\n")), "sdt-toml-value", "is a time of the form 30s, 10m, 1h, 1d or 1y, at most 1y");
    }
    refused(&site("", "[[cache]]\nmatch = \"/*\"\n"), "sdt-toml-missing", "ttl is missing");
    refused(&site("", "[[cache]]\nmatch = \"/*\"\nttl = \"1h\"\nimmutable = true\nrevalidate = true\n"), "sdt-toml-value", "both true");
    refused(&site("", "[[cache]]\nmatch = \"/*\"\nttl = 3600\n"), "sdt-toml-type", "ttl is a whole number and must be text");
}

#[test]
fn optimize_package_types_and_deploy_are_checked() {
    refused(&site("", "[optimize]\nvariants = [\"lz4\"]\n"), "sdt-toml-value", "br, gzip or zstd");
    refused(&site("", "[optimize]\nvariants = [\"br\", \"br\"]\n"), "sdt-toml-value", "listed twice");
    refused(&site("", "[optimize]\nhashed_names = \"maybe\"\n"), "sdt-toml-value", "\"detect\", \"off\" or a list");
    assert_eq!(ok(&site("", "[optimize]\nhashed_names = [\"/static/*\"]\n")).optimize.hashed_names, Hashed::Patterns(vec!["/static/*".to_string()]));
    refused(&site("", "[package]\nroot = \"/etc\"\n"), "sdt-toml-value", "folder inside FOLDER");
    refused(&site("", "[package]\nroot = \"../x\"\n"), "sdt-toml-value", "folder inside FOLDER");
    refused(&site("", "[package]\nallow = [\"x\"]\n"), "sdt-toml-value", "starts with /");
    assert_eq!(ok(&site("", "[package]\nroot = \"dist/\"\n")).package.root, "dist");
    let types = ok(&site("", "[types]\nWebManifest = \"application/manifest+json\"\n"));
    assert_eq!(types.types, [("webmanifest".to_string(), "application/manifest+json".to_string())]);
    refused(&site("", "[types]\nhtml = \"nonsense\"\n"), "sdt-toml-value", "no media type");
    refused(&site("", "[deploy]\npercent = 101\n"), "sdt-toml-value", "from 0 to 100");
    refused(&site("", "[deploy]\nfirst = \"never\"\n"), "sdt-toml-value", "live or staged");
}

#[test]
fn the_syntax_error_of_the_file_names_the_line() {
    refused(&site("", "[deploy]\npercent = 1.5\n"), "sdt-toml-syntax", "line 8: 1.5 is a number with a fraction or an exponent");
    refused(&site("", "[deploy]\npercent = 1\npercent = 2\n"), "sdt-toml-syntax", "the key percent is written twice (first on line 8)");
    refused(&site("", "[deploy]\npreview = yes\n"), "sdt-toml-syntax", "yes is no value: text is written in quotes");
}

#[test]
fn a_meta_over_meta_bytes_names_the_setting() {
    let limits = Limits { meta_bytes: 100, ..Limits::default() };
    let error = parse(STATIC_EXAMPLE, &options(), &limits).unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("--limit meta-bytes="), "{error}");
}

#[test]
fn a_run_table_has_its_ranges_and_its_shapes() {
    let wp = |from: &str, to: &str| WORDPRESS_EXAMPLE.replace(from, to);
    for (from, to, part) in [
        ("memory_mb = 512", "memory_mb = 8", "memory_mb = 8 is outside its range: memory_mb is from 16 to 65536"),
        ("memory_mb = 512", "memory_mb = 70000", "from 16 to 65536"),
        ("memory_mb = 512", "memory_mb = 512, site_memory_mb = 500", "is less than memory_mb = 512"),
        ("request_seconds = 60,", "request_seconds = 3601,", "from 1 to 3600"),
        ("body_mb = 64,", "body_mb = 5000,", "from 1 to 4096"),
        ("concurrency = 1,", "concurrency = 0,", "from 1 to 256"),
        ("queue = 32,", "queue = 2000,", "from 0 to 1024"),
        ("queue_seconds = 10,", "queue_seconds = 121,", "from 1 to 120"),
        ("start_seconds = 120,", "start_seconds = 601,", "from 1 to 600"),
        ("drain_seconds = 30 }", "drain_seconds = 601 }", "from 0 to 600"),
        ("quota_mb = 512", "quota_mb = 0", "from 1 to 1048576"),
        ("timeout_seconds = 60 }", "timeout_seconds = 4000 }", "from 1 to 3600"),
        ("every = \"5m\"", "every = \"10s\"", "from 30s to 7d"),
        ("every = \"6h\"", "every = \"8d\"", "from 30s to 7d"),
        ("when = \"before-switch\"", "when = \"later\"", "after-start or before-switch"),
        ("when = \"before-switch\"", "when = \"before-switch\", every = \"1h\"", "not both"),
        ("preview = \"copy\"", "preview = \"keep\"", "copy, ro or empty"),
        ("network = \"loopback\"", "network = \"egress\"", "the value of version 1 is \"loopback\""),
        ("first = \"staged\"", "first = \"sometimes\"", "live or staged"),
        ("fail_after = 3", "fail_after = 21", "from 1 to 20"),
        ("wait_seconds = 120", "wait_seconds = 601", "from 1 to 600"),
        ("interval_seconds = 30", "interval_seconds = 4", "from 5 to 3600"),
        ("ttl = \"60s\"", "ttl = \"2h\"", "up to 1h"),
        ("stale_while_revalidate = \"10m\"", "stale_while_revalidate = \"2d\"", "up to 1d"),
        ("stale_if_error = \"1h\"", "stale_if_error = \"8d\"", "up to 7d"),
        ("max_entry_kb = 512", "max_entry_kb = 9000", "from 1 to 8192"),
        ("max_mb = 8", "max_mb = 2000", "from 1 to 1024"),
        ("max_variants_per_path = 8", "max_variants_per_path = 65", "from 1 to 64"),
        ("per_address = \"5/min\"", "per_address = \"5/day\"", "N/s, N/min or N/h"),
        ("per_address = \"6/min\"", "per_address = \"0/min\"", "from 1 to 100000"),
        ("method = \"POST\", per_address = \"6/min\"", "method = \"post\", per_address = \"6/min\"", "capital letters"),
        ("expect = [200]", "expect = [99]", "from 100 to 599"),
    ] {
        let error = read(&wp(from, to)).unwrap_err();
        assert!(error.detail.contains(part), "{from} -> {to}: {error}");
        assert!(["sdt-toml-value", "sdt-toml-syntax"].contains(&error.code), "{error}");
    }
}

#[test]
fn the_database_is_asked_ahead_when_the_site_does_not_say_no() {
    let of = |more: &str| read(&WORDPRESS_EXAMPLE.replace("workdir = \"/app\"", &format!("workdir = \"/app\"{more}"))).unwrap().run.unwrap().ask_ahead;
    assert_eq!((of(""), of("\nask_ahead = true"), of("\nask_ahead = false")), (true, true, false));
}

#[test]
fn an_app_has_one_process_when_it_does_not_say_that_several_may_work() {
    let of = |more: &str| read(&WORDPRESS_EXAMPLE.replace("workdir = \"/app\"", &format!("workdir = \"/app\"{more}"))).map(|meta| meta.run.unwrap().processes);
    assert_eq!((of("").unwrap(), of("\nprocesses = \"one\"").unwrap(), of("\nprocesses = \"several\"").unwrap()), (Processes::One, Processes::One, Processes::Several));
    let error = of("\nprocesses = \"8\"").unwrap_err();
    assert!(error.detail.contains("is one or several") && of("\nprocesses = true").is_err(), "{error}");
}

#[test]
fn the_cookie_of_a_sign_in_is_never_one_of_a_visitor() {
    let with = |cookies: &str| read(&WORDPRESS_EXAMPLE.replace("workdir = \"/app\"", &format!("workdir = \"/app\"\ncookies = {{ {cookies} }}")));
    let cookies = read(WORDPRESS_EXAMPLE).unwrap().run.unwrap().cookies;
    assert!(cookies.person.is_empty() && cookies.visitor.is_empty(), "every cookie that is not known may be a sign-in");
    let cookies = with("person = [\"sid\"], visitor = [\"cart_*\", \"comment_author_*\"]").unwrap().run.unwrap().cookies;
    assert_eq!((cookies.person, cookies.visitor), (vec!["sid".to_string()], vec!["cart_*".to_string(), "comment_author_*".to_string()]));
    for wrong in ["visitor = [\"wordpress_*\"]", "visitor = [\"PHPSESSID\"]", "visitor = [\"*\"]", "person = [\"*\"]", "person = [\"\"]", "visitor = [\"a*b\"]", "others = [\"x\"]"] {
        assert!(with(wrong).is_err(), "{wrong}");
    }
    // The example has `_ga*` in `allow_cookies`.
    for both in ["_ga_member", "_ga*", "_g*", "*_ga_"] {
        let error = with(&format!("person = [\"{both}\"]")).unwrap_err();
        assert!(error.detail.contains("remove one of the two"), "{both}: {error}");
    }
}

#[test]
fn an_app_reaches_named_hosts_by_https_and_nothing_else() {
    let with = |reach: &str| read(&WORDPRESS_EXAMPLE.replace("workdir = \"/app\"", &format!("workdir = \"/app\"\nreach = [{reach}]")));
    assert!(read(WORDPRESS_EXAMPLE).unwrap().run.unwrap().reach.is_empty());
    assert_eq!(with("\"https://api.stripe.com\", \"https://hooks.example.org:443\"").unwrap().run.unwrap().reach, ["api.stripe.com", "hooks.example.org"]);
    for (reach, part) in [
        ("\"https://api.stripe.com\", \"https://api.stripe.com:443\"", "twice"),
        ("\"tcp://db.example.org:3307\"", "HTTPS at port 443"),
        ("\"https://api.example.org:8443\"", "HTTPS at port 443"),
        ("\"https://93.184.216.34\"", "is an address"),
        ("\"https://169.254.169.254\"", "metadata"),
        ("\"https://127.1\"", "is a host and a port"),
        ("\"https://printer.local\"", "private network"),
        ("\"https://API.example.org\"", "is a host and a port"),
        ("\"https://*\"", "is a host and a port"),
        ("\"https://*.example.org\"", "is a host and a port"),
        ("\"https://api.example.org/v1\"", "without a path"),
        ("\"http://api.example.org\"", "starts with https://"),
    ] {
        let error = with(reach).unwrap_err();
        assert!(error.detail.contains(part), "{reach}: {error}");
        assert_eq!(error.code, "sdt-toml-value", "{reach}");
    }
}

#[test]
fn the_mounts_have_their_shapes() {
    let wp = |from: &str, to: &str| WORDPRESS_EXAMPLE.replace(from, to);
    let uploads = "quota_mb = 2048, preview = \"ro\"";
    let everywhere = |more: &str| wp(uploads, &format!("{uploads}, on_every_server = true{more}"));
    let run = read(&everywhere("")).unwrap().run.unwrap();
    assert_eq!(run.mounts.iter().map(|mount| matches!(mount.source, run::MountSource::Persist { everywhere: true, .. })).collect::<Vec<_>>(), [false, false, true, false, false]);
    refused(&everywhere(", exclusive = true"), "sdt-toml-value", "on_every_server is for files that are added");
    refused(&everywhere(", scope = \"version\""), "sdt-toml-value", "on_every_server is for files that are added");
    refused(&wp("{ guest = \"/app\", from = \"tree\" }", "{ guest = \"/app\", from = \"tree\", on_every_server = true }"), "sdt-toml-value", "is for a persistent folder");
    refused(&wp("guest = \"/data/db\"", "guest = \"/data/../db\""), "sdt-toml-value", "absolute path inside the app, without ..");
    refused(&wp("guest = \"/data/db\"", "guest = \"/data/uploads\""), "sdt-toml-value", "mounted twice");
    refused(&wp("guest = \"/data/db\"", "guest = \"/app/wp-content/db\""), "sdt-toml-value", "lies inside the tree mount /app");
    refused(&wp("persist = \"db\", quota_mb = 512", "persist = \"db\""), "sdt-toml-missing", "needs a size limit");
    refused(&wp("persist = \"db\"", "persist = \"uploads\""), "sdt-toml-value", "named twice");
    refused(&wp("persist = \"db\"", "persist = \"DB\""), "sdt-toml-value", "a-z, 0-9 or -");
    refused(&wp("{ guest = \"/app\", from = \"tree\" }", "{ guest = \"/app\", from = \"tree\", quota_mb = 5 }"), "sdt-toml-value", "is for a persistent folder");
    refused(&wp("guest = \"/data/db\", persist = \"db\"", "guest = \"/data/db\", from = \"tree\", persist = \"db\""), "sdt-toml-value", "both written");
    refused(&wp("{ guest = \"/data/db\", persist = \"db\"", "{ guest = \"/data/db\", from = \"elsewhere\""), "sdt-toml-value", "from = \"elsewhere\" is not read");
    refused(&wp("{ guest = \"/data/db\", persist = \"db\", quota_mb = 512, exclusive = true, preview = \"copy\" }", "{ guest = \"/data/db\" }"), "sdt-toml-missing", "needs from = \"tree\" or persist = NAME");
    refused(&wp("workdir = \"/app\"", "workdir = \"/elsewhere\""), "sdt-toml-value", "lies in no mount");
    refused(&wp("mount:uploads", "mount:photos"), "sdt-toml-route", "has no persist = \"photos\"");
    let folder = read(&wp("mount:uploads", "folder:build/client/")).unwrap();
    assert_eq!(folder.routes.statics[3].from, Source::Folder("build/client".to_string()));
    for bad in ["folder:", "folder:.", "folder:/x", "folder:a/../b", "folder:a//b", "files:x", "public"] {
        refused(&wp("mount:uploads", bad), "sdt-toml-value", "is \"tree\", \"folder:NAME\" or \"mount:NAME\"");
    }
    let two = |one: &str, other: &str| wp("from = \"mount:uploads\" }", &format!("from = \"folder:{one}\" }}, {{ prefix = \"/m/\", from = \"folder:{other}\" }}"));
    for (one, other) in [("build", "build/members"), ("build/members", "build"), ("build", "build/")] {
        refused(&two(one, other), "sdt-toml-value", "a file has one address");
    }
    assert!(read(&two("build", "builds")).is_ok());
    refused(&wp("  { guest = \"/app\", from = \"tree\" },\n", "").replace("workdir = \"/app\"", "workdir = \"/data/db\""), "sdt-toml-route", "no from = \"tree\"");
    refused(&wp("  { guest = \"/data/cache\", persist = \"cache\"", "  { guest = \"/app2\", from = \"tree\" },\n  { guest = \"/data/cache\", persist = \"cache\""), "sdt-toml-value", "mounted twice");
}

#[test]
fn a_secret_is_a_placeholder_and_is_listed() {
    let wp = |from: &str, to: &str| WORDPRESS_EXAMPLE.replace(from, to);
    refused(&wp("WP_SECRET = \"${secret:WP_SECRET}\"", "WP_SECRET = \"hunter2hunter2\""), "sdt-toml-secret", "write \"${secret:WP_SECRET}\" and set the value on the servers: azproxy set --site HOST --secret WP_SECRET");
    refused(&wp("TZ = \"UTC\"", "AUTH_KEY = \"x\""), "sdt-toml-secret", "AUTH_KEY");
    refused(&wp("TZ = \"UTC\"", "SESSION_TOKEN = \"abc\""), "sdt-toml-secret", "SESSION_TOKEN");
    refused(&wp("TZ = \"UTC\"", "SALT = \"9f2c41d8aa07e5b1c3d94f6e20b8a7155d3c9e04\""), "sdt-toml-secret", "SALT: write");
    refused(&wp("TZ = \"UTC\"", "NONCE_KEY = \"${secret:NONCE_KEY}\""), "sdt-toml-secret", "NONCE_KEY is used as ${secret:NONCE_KEY} in [run.env] and is not listed");
    refused(&wp("secrets = [\"WP_SECRET\"]", "secrets = [\"WP_SECRET\", \"NONCE_KEY\"]"), "sdt-toml-secret", "NONCE_KEY is listed and no variable of [run.env] uses it");
    refused(&wp("secrets = [\"WP_SECRET\"]", "secrets = [\"WP_SECRET\", \"WP_SECRET\"]"), "sdt-toml-value", "listed twice");
    refused(&wp("TZ = \"UTC\"", "TZ = \"${NOPE}\""), "sdt-toml-value", "the placeholders are ${HOST}, ${PORT} and ${secret:NAME}");
    refused(&wp("\"-S\", \"127.0.0.1:${PORT}\"", "\"-S\", \"${secret:WP_SECRET}\""), "sdt-toml-value", "a secret goes into [run.env] only");
    refused(&wp("TZ = \"UTC\"", "lower = \"x\""), "sdt-toml-value", "A-Z, 0-9 and _");
    assert!(read(&wp("TZ = \"UTC\"", "ABC = \"/data/0123456789abcdef0123456789abcdef0123\"")).is_ok(), "a path is no key");
}

#[test]
fn the_run_table_needs_a_program_a_command_and_a_known_runtime() {
    let wp = |from: &str, to: &str| WORDPRESS_EXAMPLE.replace(from, to);
    refused(&wp("sha256 = \"sha256-f201cfa8", "sha256 = \"md5-f201cfa8"), "sdt-toml-value", "sha256- and 64 lower-case");
    refused(&wp("version = \"8.3.2102\"", "version = \"\""), "sdt-toml-value", "1 to 32 characters");
    refused(&wp("tool = \"php\"", "tool = \"PHP!\""), "sdt-toml-value", "a-z, 0-9, - or _");
    refused(&wp("runtime = { tool", "module = \"files/php.wasm\"\nruntime = { tool"), "sdt-toml-value", "both written");
    refused(&wp("command = [\"php\", \"-c\", \"/app/azrun.ini\", \"-S\"", "command_x = [\"php\", \"-c\", \"/app/azrun.ini\", \"-S\""), "sdt-toml-key", "the nearest is command");
    refused(&site("", "[run]\nmodule = \"files/a.wasm\"\ncommand = []\n").replace("\"static\"", "\"wasix\""), "sdt-toml-missing", "needs a command with at least the program");
    refused(&wp("port = \"auto\"", "port = 70000"), "sdt-toml-value", "from 1 to 65535");
    refused(&wp("port = \"auto\"", "port = \"here\""), "sdt-toml-value", "\"auto\" or a number");
    refused(&wp("port = \"auto\"", "port = \"auto\"\nserver = false"), "sdt-toml-value", "server = false starts a program that listens on no port: remove port");
    assert!(read(&wp("port = \"auto\"", "port = 8080")).is_ok());
    let module = wp("runtime = { tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407\" }", "module = \"files/app.wasm\"");
    assert!(matches!(ok(&module).run.unwrap().program, run::Program::Module(path) if path == "files/app.wasm"));
    refused(&module.replace("files/app.wasm", "app.wasm"), "sdt-toml-value", "written files/PATH");
    refused(&wp("runtime = { tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407\" }\n", ""), "sdt-toml-missing", "needs runtime");
}

#[test]
fn the_app_cache_never_shows_a_login_to_another_visitor() {
    let wp = |from: &str, to: &str| WORDPRESS_EXAMPLE.replace(from, to);
    for cookie in ["wordpress_logged_in_*", "wordpress_*", "PHPSESSID", "wp-postpass_*", "*session", "*"] {
        let error = read(&wp("allow_cookies = [\"azp-bucket\"", &format!("allow_cookies = [\"{cookie}\", \"azp-bucket\""))).unwrap_err();
        assert!(error.detail.contains("show one visitor's page to others: remove it"), "{cookie}: {error}");
    }
    refused(&wp("\"_ga\"]", "\"_g*a\"]"), "sdt-toml-value", "prefix (name*) or a suffix (*name)");
    refused(&wp("bypass = [\"/wp-admin/*\"", "bypass = [\"/wp-*/admin\""), "sdt-toml-value", "star in the middle");
}

#[test]
fn the_warm_paths_are_paths_and_at_most_32() {
    let wp = |to: &str| WORDPRESS_EXAMPLE.replace("warm = [\"/\", \"/?p=1\"]", to);
    assert!(ok(&wp("")).app_cache.unwrap().warm.is_empty(), "warm is optional");
    for bad in ["warm = [\"about\"]", "warm = [\"/a b\"]", "warm = [\"/#top\"]", "warm = [\"https://x.example/\"]", "warm = [\"/\u{e4}\"]"] {
        refused(&wp(bad), "sdt-toml-value", "a path that starts with /");
    }
    let most: Vec<String> = (0..32).map(|n| format!("\"/{n}\"")).collect();
    assert_eq!(ok(&wp(&format!("warm = [{}]", most.join(", ")))).app_cache.unwrap().warm.len(), 32);
    let over: Vec<String> = (0..33).map(|n| format!("\"/{n}\"")).collect();
    refused(&wp(&format!("warm = [{}]", over.join(", "))), "sdt-toml-value", "33 items and the most is 32");
}

#[test]
fn a_built_file_has_the_marker_and_the_generated_tables() {
    let publisher = "9f2c41d8aa07e5b1c3d94f6e20b8a7155d3c9e04b6f1a2c87d5e3b90a41f6c28";
    let digest = "sha256-7d1a09c2e3b4f5a6c4e8a1f07b2d9e537d1a09c2e3b4f5a6c4e8a1f07b2d9e53";
    let built = format!("{STATIC_EXAMPLE}\n{MARKER}\n[build]\nversion = 3\nbuilt_at = 1797400000\ngenerator = \"azproxy 0.2.0\"\nsite_id = \"4f1c0a9e7b2d4c18a3e65d90b1f7c2aa\"\n\n[sign]\nfile = \"sdt.sig\"\nsuite = 3\npublisher = \"{publisher}\"\n\n[files]\n\"files/index.html\" = \"{digest}\"\n\"files/a b.html\" = \"{digest}\"\n");
    let meta = parse(&built, &Options { mode: Mode::Built, program_version: "0.2.0".to_string() }, &Limits::default()).unwrap();
    let generated = meta.generated.unwrap();
    assert_eq!((generated.version, generated.built_at, generated.suite), (3, 1_797_400_000, 3));
    assert_eq!(generated.files.len(), 2);
    assert_eq!(generated.files[1].0, "files/a b.html");
    assert_eq!(generated.publisher, publisher);
    let built_options = Options { mode: Mode::Built, program_version: "0.2.0".to_string() };
    let without_marker = built.replace(MARKER, "# nothing");
    assert!(parse(&without_marker, &built_options, &Limits::default()).unwrap_err().detail.contains("marker line"));
    assert_eq!(parse(STATIC_EXAMPLE, &built_options, &Limits::default()).unwrap_err().code, "sdt-toml-table");
    let short_digest = built.replace(digest, "sha256-abc");
    assert!(parse(&short_digest, &built_options, &Limits::default()).unwrap_err().detail.contains("64 lower-case hexadecimal digits"));
    let above = format!("{STATIC_EXAMPLE}\n[build]\nversion = 3\nbuilt_at = 1\ngenerator = \"azproxy 0.2.0\"\nsite_id = \"4f1c0a9e7b2d4c18a3e65d90b1f7c2aa\"\n\n{MARKER}\n[sign]\nfile = \"sdt.sig\"\nsuite = 3\npublisher = \"{publisher}\"\n\n[files]\n");
    let error = parse(&above, &built_options, &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-toml-table");
    assert!(error.detail.contains("[build] lies above the marker line"), "{error}");
}

#[test]
fn the_end_of_a_build_is_a_number_after_the_time_of_the_build() {
    let publisher = "9f2c41d8aa07e5b1c3d94f6e20b8a7155d3c9e04b6f1a2c87d5e3b90a41f6c28";
    let digest = "sha256-7d1a09c2e3b4f5a6c4e8a1f07b2d9e537d1a09c2e3b4f5a6c4e8a1f07b2d9e53";
    let built = |line: &str| format!("{STATIC_EXAMPLE}\n{MARKER}\n[build]\nversion = 3\nbuilt_at = 1797400000\n{line}generator = \"azproxy 0.2.0\"\nsite_id = \"4f1c0a9e7b2d4c18a3e65d90b1f7c2aa\"\n\n[sign]\nfile = \"sdt.sig\"\nsuite = 3\npublisher = \"{publisher}\"\n\n[files]\n\"files/index.html\" = \"{digest}\"\n");
    let options = Options { mode: Mode::Built, program_version: "0.2.0".to_string() };
    assert_eq!(parse(&built(""), &options, &Limits::default()).unwrap().generated.unwrap().valid_until, None);
    assert_eq!(parse(&built("until = 1799992000\n"), &options, &Limits::default()).unwrap().generated.unwrap().valid_until, Some(1_799_992_000));
    assert_eq!(parse(&built("until = 1797400001\n"), &options, &Limits::default()).unwrap().generated.unwrap().valid_until, Some(1_797_400_001), "one second after the build is an end");
    for (line, word) in [("until = 1797400000\n", "after built_at"), ("until = 5\n", "after built_at"), ("until = 0\n", "until"), ("until = \"soon\"\n", "until"), ("until = -1\n", "until")] {
        let error = parse(&built(line), &options, &Limits::default()).unwrap_err();
        assert!(error.detail.contains(word), "{line}: {error}");
    }
}

#[test]
fn the_duration_and_the_rate_have_their_forms() {
    assert_eq!(duration("30s"), Some(30));
    assert_eq!(duration("10m"), Some(600));
    assert_eq!(duration("1h"), Some(3600));
    assert_eq!(duration("1d"), Some(86_400));
    assert_eq!(duration("1y"), Some(YEAR_SECONDS));
    assert_eq!(duration("0"), Some(0));
    assert_eq!(duration("0s"), Some(0));
    assert_eq!(duration("2y"), None);
    assert_eq!(duration(""), None);
    assert_eq!(rate("5/min"), Some(run::Rate { count: 5, per_seconds: 60 }));
    assert_eq!(rate("100000/h"), Some(run::Rate { count: 100_000, per_seconds: 3600 }));
    assert_eq!(rate("100001/h"), None);
    assert_eq!(rate("5/m"), None);
    assert_eq!(version_of("0.2.0"), Some((0, 2, 0)));
    assert_eq!(version_of("0.2"), None);
    assert_eq!(version_of("0.2.0.1"), None);
}

#[test]
fn the_browser_check_keys_are_read_in_the_folder_and_refused_in_a_built_file() {
    let on = ok(&site("", "[package]\nroot = \".\"\n"));
    assert!(on.package.browser_check);
    assert_eq!(on.package.browser_baseline, None);
    assert!(on.package.busy_banner);
    let off = ok(&site("", "[package]\nbrowser_check = false\nbrowser_baseline = [\"es2020\", \"wasm-simd\"]\nbusy_banner = false\n"));
    assert!(!off.package.browser_check && !off.package.busy_banner);
    assert_eq!(off.package.browser_baseline, Some(vec!["es2020".to_string(), "wasm-simd".to_string()]));
    refused(&site("", "[package]\nbrowser_check = \"no\"\n"), "sdt-toml-type", "browser_check");
    refused(&site("", "[package]\nbrowser_baseline = [\"webgpu\"]\n"), "sdt-toml-value", "none of es2020");
    // A built file never holds them: the packager takes them out. A reader of a .sdt refuses them like any unknown key, as an
    // older reader without the browser check does.
    let publisher = "9f2c41d8aa07e5b1c3d94f6e20b8a7155d3c9e04b6f1a2c87d5e3b90a41f6c28";
    let digest = "sha256-7d1a09c2e3b4f5a6c4e8a1f07b2d9e537d1a09c2e3b4f5a6c4e8a1f07b2d9e53";
    let tail = format!("\n{MARKER}\n[build]\nversion = 3\nbuilt_at = 1797400000\ngenerator = \"azproxy 0.2.0\"\nsite_id = \"4f1c0a9e7b2d4c18a3e65d90b1f7c2aa\"\n\n[sign]\nfile = \"sdt.sig\"\nsuite = 3\npublisher = \"{publisher}\"\n\n[files]\n\"files/index.html\" = \"{digest}\"\n");
    let built_options = Options { mode: Mode::Built, program_version: "0.2.0".to_string() };
    let authored = STATIC_EXAMPLE.replace("exclude = [\"*.map\"]\n", "exclude = [\"*.map\"]\nbrowser_check = false\nbrowser_baseline = [\n  \"es2020\",\n]\n");
    assert!(!ok(&authored).package.browser_check);
    let error = parse(&format!("{authored}{tail}"), &built_options, &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-toml-key", "{error}");
    let stripped = crate::browser_check::strip_author_keys(&authored);
    assert_eq!(stripped, STATIC_EXAMPLE);
    let meta = parse(&format!("{stripped}{tail}"), &built_options, &Limits::default()).unwrap();
    assert!(meta.package.browser_check, "a built file has the default, and the pages already hold the check or not");
}

#[test]
fn a_file_for_a_newer_program_says_update_and_not_that_a_table_is_unknown() {
    let text = site("", "").replace("0.2.0", "0.9.0") + "\n[a_table_of_the_future]\nx = 1\n";
    refused(&text, "sdt-toml-version", "asks for a newer azproxy than 0.2.0: azproxy update");
}
