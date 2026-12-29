//! The keys of `azproxy.json`: one table with the name of each key, what it means, and the shape of its value. The reader of the file
//! ([`crate::sitefile`]) takes the names from it, the JSON Schema for editors ([`crate::siteschema`]) is made of it, and the writer that turns an
//! older `sdt.toml` into an `azproxy.json` renames by it.
//!
//! It holds no rules: whether a value is right is checked in one place, `sitemeta.rs` and its files, for the old form and the new one. A test
//! holds the two against each other, so a key that is added there has to be added here: one line with its meaning.

/// The shape of a value. It is for the names inside and for the help of an editor.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// Text, with an example.
    Text(&'static str),
    /// One of these words.
    Word(&'static [&'static str]),
    /// A time (`30s`, `10m`, `1h`, `1d`, `1y`, `0`), with an example.
    Time(&'static str),
    /// A time or one of these words, with an example.
    TimeOr(&'static [&'static str], &'static str),
    /// `5/min`, with an example.
    Rate(&'static str),
    /// `128MB`, with an example.
    Size(&'static str),
    /// A whole number from the first to the second, with an example.
    Int(u64, u64, u64),
    Flag(bool),
    /// `false` and nothing else.
    Off,
    /// A list of texts, with an example of one.
    Texts(&'static str),
    /// A list of these words.
    Words(&'static [&'static str]),
    /// A list of whole numbers from the first to the second, with an example of one.
    Ints(u64, u64, u64),
    /// An object with these keys.
    Table(&'static [Key]),
    /// A list of objects with these keys.
    Rows(&'static [Key]),
    /// An object whose names are free and whose values are text: an example of a name and a value.
    Map(&'static str, &'static str),
    /// One of these shapes.
    OneOf(&'static [Shape]),
}

/// One key.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub name: &'static str,
    /// The name in the signed text and in the older `sdt.toml`.
    pub old: &'static str,
    /// What it means, in one or two sentences.
    pub about: &'static str,
    pub shape: Shape,
    /// The file does not read without it.
    pub needed: bool,
    /// It lies in `[site.web]` of the signed text ([`crate::sitemeta_web`]), and no `sdt.toml` has it.
    pub web: bool,
}

const fn key(name: &'static str, about: &'static str, shape: Shape) -> Key {
    Key { name, old: name, about, shape, needed: false, web: false }
}

impl Key {
    const fn needed(self) -> Key {
        Key { needed: true, ..self }
    }

    const fn was(self, old: &'static str) -> Key {
        Key { old, ..self }
    }

    const fn web(self) -> Key {
        Key { web: true, ..self }
    }
}

/// The number in `format`.
pub const FORMAT: i64 = 3;

/// The words of `site.kind`. In the signed text `php` is `wasix` with the keys for PHP, and `app` is `client-run`.
pub static KINDS: [&str; 4] = ["static", "php", "wasix", "app"];

static WHO: Key = key("who", "Who may use it: anon (every visitor), user (signed in) or group:NAME. One that holds is enough. Default: user.", Shape::Texts("user"));

static PHP: [Key; 2] = [
    key("runs", "Where the PHP of a page runs: browser (in the browser of the visitor, once the runtime is loaded) or server. Default: server.", Shape::Word(&["browser", "server"])),
    key("env", "The names of run.env that PHP in the browser gets as well. Every visitor can read them; a value that comes from a secret is another one in each browser.", Shape::Texts("WP_HOME")),
];

static SITE: [Key; 8] = [
    key("name", "The title of the site.", Shape::Text("Example Docs")).needed(),
    key("hosts", "1 to 8 host names in lower case, without https:// and without a path. The first one is the address of the site.", Shape::Texts("docs.example.org")).needed(),
    key("kind", "static: files only. php: a PHP site. wasix: another program that the app runner starts. app: an app that runs in the browser.", Shape::Word(&KINDS)).needed(),
    key("title", "The title of the start page, when it is another one than the name.", Shape::Text("Example")).web(),
    key("icon", "The path of the icon among the files of the site.", Shape::Text("/icon.png")).web(),
    key("languages", "The languages of the site. The first one is the one to start with.", Shape::Texts("en")).web(),
    key("databases", "The kinds of database that the site can use: mysql (also MariaDB) and libsql (Turso). Without it an app and a server function get mysql, and the pages of a site with relay use either.", Shape::Words(&["mysql", "libsql"])).web(),
    key("php", "For the kind php.", Shape::Table(&PHP)).web(),
];

static PACKAGE: [Key; 6] = [
    key("root", "The folder that holds the files of the site, inside the folder of this file. Default: the folder itself.", Shape::Text("dist")),
    key("exclude", "What stays out of the package: a path, a prefix (/drafts/*) or a suffix (*.map).", Shape::Texts("*.map")),
    key("allow", "Paths that look like secrets and go in on purpose.", Shape::Texts("/.env.example")),
    key("browser_check", "false leaves out the bar that tells a visitor that the browser is too old.", Shape::Flag(false)),
    key("browser_baseline", "What a browser must be able to do.", Shape::Words(&["es2020", "service-worker", "wasm", "wasm-bulk-memory", "wasm-simd", "wasm-exnref", "wasm-threads", "passkeys"])),
    key("busy_banner", "false leaves out the bar that shows while the database is busy.", Shape::Flag(false)),
];

static PAGE: [Key; 7] = [
    key("match", "A page (/imprint), everything below a path (/blog/*) or a path with names (/shop/:item). The pattern with the most literal parts shows an address, on a tie the first one.", Shape::Text("/blog/*")).needed(),
    key("render", "How long a rendered page is good: a time from 1s, deploy (made once for each version) or never (not kept). The pages of an app are always deploy.", Shape::TimeOr(&["deploy", "never"], "1h")),
    key("on_write", "true makes the page again when an approved statement writes to a table that it reads.", Shape::Flag(true)),
    key("runs", "Where the PHP of these pages runs, above site.php.runs. With server and no render the pages are not kept.", Shape::Word(&["browser", "server"])),
    key("paths", "The pages of this pattern that a deploy renders.", Shape::Texts("/blog/first")),
    key("from", "Where the pages of this pattern are found that a deploy renders: sitemap (/sitemap.xml) or links (what the front page links to).", Shape::Word(&["sitemap", "links"])),
    key("query", "The names of the query that make a page of their own, such as page in /blog?page=2.", Shape::Texts("page")),
];

static FUNCTION_LIMITS: [Key; 5] = [
    key("rate", "Calls of one visitor. Default: 60/min.", Shape::Rate("10/min")),
    key("time", "The longest a call takes, 100ms to 60s. Default: 5s.", Shape::Time("5s")),
    key("memory", "16MB to 4096MB. Default: 512MB.", Shape::Size("128MB")),
    key("input", "The most bytes of the arguments. Default: 16KB.", Shape::Size("16KB")),
    key("output", "The most bytes of the answer. Default: 64KB.", Shape::Size("64KB")),
];

static FUNCTION: [Key; 11] = [
    key("name", "The name a page calls.", Shape::Text("checkout.begin")).needed(),
    key(
        "code",
        "What runs: a method (Shop\\Checkout::begin) or a function (begin_checkout) of the site's PHP, or a function of a WebAssembly program among the files of the site (files/server/pay.wasm::checkout_begin). All functions of a site are in one program.",
        Shape::Text("Shop\\Checkout::begin"),
    )
    .needed(),
    WHO,
    key("input", "The arguments and their types: int, float, bool, str(32), enum(a,b), url(https://host/*), with ? at the end for one that may be missing.", Shape::Map("cart_id", "int")),
    key("bind", "Arguments that the server sets from the token of the visitor.", Shape::Map("user_id", "token.sub")),
    key("output", "The fields of the answer and their types.", Shape::Map("redirect", "url(https://checkout.stripe.com/*)")),
    key("reach", "The hosts the function may reach: https://HOST or tcp://HOST:PORT. Default: none.", Shape::Texts("https://api.stripe.com")),
    key("hook", "A webhook: the names of the request headers the function gets besides the raw body. It has no input, bind and output.", Shape::Texts("Stripe-Signature")),
    key("env", "The variables of this function, for a WebAssembly program only: PHP functions have the ones of run.env. A secret is written ${secret:NAME}. Default: none.", Shape::Map("STRIPE_KEY", "${secret:STRIPE_KEY}")),
    key("proposed", "Why azproxy package proposes this entry. The site is packaged when you have read the entry and removed this line.", Shape::Text("it calls curl_exec")),
    key("limits", "The limits of one call.", Shape::Table(&FUNCTION_LIMITS)),
];

static TARGET: [Key; 3] = [
    key("name", "The name a page asks for.", Shape::Text("whois")).needed(),
    key("to", "The host and the port the server connects to. Private addresses are refused.", Shape::Text("whois.denic.de:43")).needed(),
    WHO,
];

static MAIL: [Key; 3] = [
    key("to", "Who can get mail: self (the signed-in visitor) and addresses.", Shape::Texts("self")).needed(),
    key("per_visitor", "Default: 3/h.", Shape::Rate("3/h")),
    key("per_site", "Default: 200/day.", Shape::Rate("200/day")),
];

static LINE: [Key; 3] = [
    key("tcp", "TCP targets.", Shape::Rows(&TARGET)),
    key("udp", "UDP targets.", Shape::Rows(&TARGET)),
    key("mail", "What mail() of a page in the browser may send.", Shape::Table(&MAIL)),
];

static RUNTIME: [Key; 3] = [
    key("tool", "The name of the tool.", Shape::Text("php")).needed(),
    key("version", "The version of the tool.", Shape::Text("8.3.38")).needed(),
    key("sha256", "sha256- and 64 hexadecimal digits.", Shape::Text("sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c")).needed(),
];

static RUN_LIMITS: [Key; 9] = [
    key("memory_mb", "The memory of each process of the app, the engine included. Default: 512.", Shape::Int(16, 65_536, 1024)),
    key("site_memory_mb", "The memory of all processes of the app together. Without it the share of the server for all apps counts.", Shape::Int(16, 1_048_576, 4096)),
    key("request_seconds", "Default: 60.", Shape::Int(1, 3600, 60)),
    key("body_mb", "The largest upload. Default: 64.", Shape::Int(1, 4096, 64)),
    key("concurrency", "Requests at the same time. Default: 1.", Shape::Int(1, 256, 1)),
    key("queue", "Requests that wait. Default: 32.", Shape::Int(0, 1024, 32)),
    key("queue_seconds", "How long a request waits. Default: 10.", Shape::Int(1, 120, 10)),
    key("start_seconds", "How long the app may take to start. Default: 60.", Shape::Int(1, 600, 60)),
    key("drain_seconds", "How long running requests get when the app stops. Default: 30.", Shape::Int(0, 600, 30)),
];

static MOUNT: [Key; 8] = [
    key("guest", "The path inside the app.", Shape::Text("/data/db")).needed(),
    key("from", "tree: the files of the version, read only.", Shape::Word(&["tree"])),
    key("persist", "The name of a folder on the proxy that keeps its files.", Shape::Text("db")),
    key("quota_mb", "The size of the folder. A folder that keeps its files needs it.", Shape::Int(1, 1_048_576, 512)),
    key("exclusive", "true: one version at a time writes to it.", Shape::Flag(true)),
    key("preview", "What a preview of a version gets: copy, ro (read only) or empty. Default: copy.", Shape::Word(&["copy", "ro", "empty"])),
    key("scope", "site: one folder for all versions. version: each version has its own. Default: site.", Shape::Word(&["site", "version"])),
    key("on_every_server", "true: every server of the network has the files, and what the app writes on one goes to the others. For files that are added, such as uploads; not for one that is written again and again, such as a database or a log.", Shape::Flag(true)),
];

static JOB: [Key; 5] = [
    key("name", "The name of the job.", Shape::Text("wp-cron")).needed(),
    key("command", "The program and its words.", Shape::Texts("php")).needed(),
    key("every", "How often it runs: 30s to 7d.", Shape::Time("5m")),
    key("when", "Instead of every: after-start or before-switch.", Shape::Word(&["after-start", "before-switch"])),
    key("timeout_seconds", "Default: 60.", Shape::Int(1, 3600, 60)),
];

static SETUP: [Key; 4] = [
    key("command", "The program and its words. It reads one JSON object on standard input: do (check, setup or password), values and secrets. It ends with 0 when the site is set up and with 3 when it is empty.", Shape::Texts("php")).needed(),
    key("timeout_seconds", "Default: 300.", Shape::Int(10, 1800, 300)),
    key("values", "The names of the values it takes.", Shape::Texts("title")),
    key("secrets", "The names of the secrets it takes. They come once with azproxy deploy --setup and are kept nowhere.", Shape::Texts("password")),
];

static COOKIES: [Key; 2] = [
    key("person", "The ones that say who is signed in: a request with one of them is known by these alone. Default: every cookie that is not known.", Shape::Texts("sid")),
    key("visitor", "The ones that change a page and do not say who somebody is: a cart, a language. The cookie of a login is refused here.", Shape::Texts("currency")),
];

static RUN: [Key; 18] = [
    key("runtime", "The tool that runs the app, from the tools store.", Shape::Table(&RUNTIME)),
    key("module", "Instead of runtime: a program among the files (files/app.wasm).", Shape::Text("files/app.wasm")),
    key("command", "The program and its words. ${HOST} and ${PORT} are filled in.", Shape::Texts("php")).needed(),
    key("port", "auto, or the port the app listens on. Default: auto.", Shape::OneOf(&[Shape::Word(&["auto"]), Shape::Int(1, 65_535, 8080)])),
    key("workdir", "The folder the app starts in. It lies in a mount.", Shape::Text("/app")),
    key("network", "loopback: the app has no network of its own.", Shape::Word(&["loopback"])),
    key("reach", "The hosts the app may reach, through the proxy: https://HOST. Default: none.", Shape::Texts("https://api.stripe.com")),
    key("overlap", "true: the old and the new version run at the same time during a switch. Default: false.", Shape::Flag(false)),
    key("server", "false: a program that listens on no port. Default: true.", Shape::Flag(true)),
    key("ask_ahead", "false: the questions of a page of a signed-in person are not asked of the database ahead. Default: true.", Shape::Flag(false)),
    key("cookies", "What the cookies of the app say of who sends them: names, name* or *name.", Shape::Table(&COOKIES)),
    key("processes", "several: more than one process of the app may work at the same moment, and nothing is lost. The database of such an app is behind the proxy. Default: one.", Shape::Word(&["one", "several"])),
    key("secrets", "The names of the secrets. The values are set on the servers: azproxy set --site HOST --secret NAME.", Shape::Texts("APP_KEY")),
    key("env", "Environment variables. A secret is written ${secret:NAME}.", Shape::Map("TZ", "UTC")),
    key("limits", "The limits of the app.", Shape::Table(&RUN_LIMITS)),
    key("mounts", "The folders the app sees.", Shape::Rows(&MOUNT)).was("mount"),
    key("jobs", "Commands that run on a clock or at a switch.", Shape::Rows(&JOB)).was("job"),
    key("setup", "The step that sets a new site up before its first visitor. The app starts only when it says that the site is set up.", Shape::Table(&SETUP)),
];

static STATIC: [Key; 2] = [
    key("prefix", "It starts and ends with /.", Shape::Text("/assets/")).needed(),
    key("from", "tree (the files of the version), folder:NAME (the files of that folder; what is not there goes to the app) or mount:NAME (a folder that keeps its files). Default: tree.", Shape::Text("folder:public")),
];

static ACCESS: [Key; 2] = [
    key("mode", "How a visitor signs in, a word of azproxy access set. Who may, its settings say.", Shape::Word(&crate::access::SIGN_IN_WORDS)).needed(),
    key("require", "The paths that only a visitor who has signed in gets. Default: /*, the whole site.", Shape::Texts("/members/*")),
];

static ROUTES: [Key; 8] = [
    key("index", "The file that answers for a folder. Default: index.html.", Shape::Texts("index.html")),
    key("not_found", "The page for a path that is not there. Default: /404.html.", Shape::Text("/404.html")),
    key("error_403", "The page for a path that is closed.", Shape::Text("/403.html")),
    key("error_500", "The page for a failure of the app.", Shape::Text("/500.html")),
    key("error_503", "The page while the app is not ready.", Shape::Text("/503.html")),
    key("deny", "Paths that nobody gets.", Shape::Texts("/.git*")),
    key("preview_only", "Paths that only a browser with a preview link gets.", Shape::Texts("/wp-admin/install.php")),
    key("static", "Prefixes that the proxy answers itself, without the app.", Shape::OneOf(&[Shape::Texts("/assets/*"), Shape::Rows(&STATIC)])),
];

static REDIRECT: [Key; 3] = [
    key("from", "The path, with a star at the end for the rest.", Shape::Text("/old/*")).needed(),
    key("to", "A path or an https:// address.", Shape::Text("/new/*")).needed(),
    key("status", "301, 302, 303, 307 or 308. Default: 301.", Shape::Int(301, 308, 302)),
];

static REWRITE: [Key; 3] = [
    key("from", "The path that is asked for.", Shape::Text("/*")).needed(),
    key("to", "The path that answers. The name of a file that is not there (/app.js) gets a 404 and never a page, unless only_if_missing is false.", Shape::Text("/index.html")).needed(),
    key("only_if_missing", "false: also when there is a file at the path. Default: true.", Shape::Flag(true)),
];

static HEADER: [Key; 2] = [
    key("match", "The paths the headers go with.", Shape::Text("/*")).needed(),
    key("set", "The headers and their values.", Shape::Map("Referrer-Policy", "same-origin")).needed(),
];

static CACHE: [Key; 6] = [
    key("match", "The paths of the rule. The first rule that matches counts.", Shape::Text("/assets/*")).needed(),
    key("ttl", "How long a browser keeps the file.", Shape::Time("1h")).needed(),
    key("immutable", "true: the file never changes under its name.", Shape::Flag(true)),
    key("revalidate", "true: the browser asks each time whether the file changed.", Shape::Flag(true)),
    key("stale_while_revalidate", "How long an old copy is shown while a new one is fetched.", Shape::Time("1d")),
    key("stale_if_error", "How long an old copy is shown when the server fails.", Shape::Time("1d")),
];

static LIMIT: [Key; 5] = [
    key("match", "The paths of the rule.", Shape::Text("/wp-login.php")).needed(),
    key("method", "Only requests with this method.", Shape::Word(&["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"])),
    key("per_address", "How often one address may ask, an IPv6 address by its /64. Each server counts for itself.", Shape::Rate("5/min")),
    key("per_site", "How often all visitors together may ask. Each server counts for itself.", Shape::Rate("60/min")),
    key("scope", "site: every request counts. app: only requests that reach the app. Default: site.", Shape::Word(&["site", "app"])),
];

static OPTIMIZE: [Key; 4] = [
    key("pictures", "false sends each picture only as it is in the folder. Without it a browser gets AVIF or WebP where that is smaller and looks the same.", Shape::Flag(false)),
    key("texts", "false leaves the comments and the spaces in styles, scripts and SVG pictures. Licences stay in any case.", Shape::Flag(false)),
    key("variants", "Compressed copies of each file: br, gzip.", Shape::Words(&["br", "gzip", "zstd"])),
    key("hashed_names", "Files whose name holds a hash and that never change: detect, off or a list of paths. Default: detect.", Shape::OneOf(&[Shape::Word(&["detect", "off"]), Shape::Texts("/static/*")])),
];

static HEALTH: [Key; 5] = [
    key("path", "The page that shows that the app is well.", Shape::Text("/healthz")).needed(),
    key("expect", "The statuses that are good. Default: 200.", Shape::Ints(100, 599, 200)),
    key("wait_seconds", "How long a new version gets until it has to answer. Default: 60.", Shape::Int(1, 600, 60)),
    key("interval_seconds", "Default: 10.", Shape::Int(5, 3600, 10)),
    key("fail_after", "How many checks in a row have to fail. Default: 3.", Shape::Int(1, 20, 3)),
];

static APP_CACHE: [Key; 11] = [
    key("ttl", "How long an answer is good, at most 1h. Default: 60s.", Shape::Time("60s")),
    key("stale_while_revalidate", "At most 1d. Default: 10m.", Shape::Time("10m")),
    key("stale_if_error", "At most 7d. Default: 1h.", Shape::Time("1h")),
    key("max_entry_kb", "Default: 512.", Shape::Int(1, 8192, 512)),
    key("max_mb", "Default: 8.", Shape::Int(1, 1024, 8)),
    key("max_variants_per_path", "Default: 8.", Shape::Int(1, 64, 8)),
    key("ignore_query", "Query names that do not change the page.", Shape::Texts("utm_*")),
    key("bypass", "Paths that are not kept.", Shape::Texts("/wp-admin/*")),
    key("bypass_query", "Query names whose pages are not kept, whoever links to them or asks for them.", Shape::Texts("s")),
    key("allow_cookies", "Cookies that change no page: who has one gets the kept page, and a page that sets one is kept without it. The cookie of a login is refused here.", Shape::Texts("_ga*")),
    key("warm", "Pages that the proxy fetches once when a version goes live.", Shape::Texts("/")),
];

static RELAY: [Key; 14] = [
    key("alias", "The name of the database in the app. Default: main.", Shape::Text("main")),
    key("mode", "handles (approved statements by their handle) or text (the SQL text, checked against the approved ones). Default: handles.", Shape::Word(&["handles", "text"])),
    key("row_cap", "The most rows of an answer. Default: 1000.", Shape::Int(1, 100_000, 1000)),
    key("secret_name", "The name of the secret of the database. Default: DB_URL.", Shape::Text("DB_URL")),
    key("max_running", "Default: 8.", Shape::Int(1, 256, 8)),
    key("max_read_queue", "Default: 256.", Shape::Int(0, 16_384, 256)),
    key("max_write_queue", "Default: 64.", Shape::Int(0, 4_096, 64)),
    key("cache_ttl_s", "Default: 10.", Shape::Int(0, 3_600, 10)),
    key("cache_max_mb", "Default: 8.", Shape::Int(0, 256, 8)),
    key("stmts_per_10s", "Statements of one visitor in 10 seconds. Default: 200.", Shape::Int(1, 100_000, 200)),
    key("conns_per_token", "Default: 4.", Shape::Int(1, 128, 4)),
    key("handles_cap", "Default: 2000.", Shape::Int(1, 20_000, 2000)),
    key("session_life_s", "Default: 3600.", Shape::Int(1, 86_400, 3600)),
    key("allow_write", "false: the site only reads. Default: true.", Shape::Flag(true)),
];

static DEPLOY: [Key; 6] = [
    key("percent", "The share of the visitors that gets a new version. Default: 100.", Shape::Int(0, 100, 100)),
    key("preview", "true makes a preview link with each deploy.", Shape::Flag(true)),
    key("first", "staged: nobody sees the first version until you move it to 100 percent. Default: live.", Shape::Word(&["live", "staged"])),
    key("go_back", "false: a new version stays also when it fails more often than the one before. Default: true.", Shape::Flag(false)),
    key("go_back_requests", "How many requests a new version answers before it is judged. Default: 50.", Shape::Int(10, 1_000_000, 50)),
    key("go_back_percent", "For how many of 100 visitors more than the old version it may fail. Default: 2.", Shape::Int(0, 100, 2)),
];

static CLIENT_STATE: [Key; 2] = [
    key("persist", "Where the app keeps its files in the browser.", Shape::Word(&["opfs", "idb", "none"])).needed(),
    key("quota_mb", "How much it keeps, in megabytes.", Shape::Int(0, 1_048_576, 100)),
];

static CLIENT_APP: [Key; 4] = [
    key("shell", "The page that starts the app.", Shape::Text("/index.html")).needed(),
    key("state", "What the app keeps in the browser.", Shape::Table(&CLIENT_STATE)).needed(),
    key("network", "none, or the hosts the app may reach. Default: none.", Shape::OneOf(&[Shape::Word(&["none"]), Shape::Texts("api.example.org")])),
    key("kind", "client-run", Shape::Word(&["client-run"])),
];

static CLIENT_RUNTIME: [Key; 4] = [
    key("id", "The name of the runtime.", Shape::Text("engine")).needed(),
    key("src", "The path of the file.", Shape::Text("/az/engine.wasm")).needed(),
    key("load", "When it is loaded: eager, idle, visible or interaction.", Shape::Word(&["eager", "idle", "visible", "interaction"])).needed(),
    key("requires", "What the browser has to have for it.", Shape::Words(&["wasm", "own-service-worker", "cross-origin-isolation", "opfs"])),
];

static CLIENT: [Key; 3] = [
    key("app", "The app that runs in the browser.", Shape::Table(&CLIENT_APP)),
    key("runtimes", "The programs of the app.", Shape::Rows(&CLIENT_RUNTIME)),
    key("requires", "What the site has to have.", Shape::Words(&["own-service-worker", "cross-origin-isolation", "opfs"])),
];

/// The keys at the top of the file, in the order the writer prints them.
pub static ROOT: [Key; 26] = [
    key("$schema", "The address or the path of the schema, for the help of an editor.", Shape::Text("azproxy.schema.json")),
    key("format", "The number of the format: 3.", Shape::Int(3, 3, 3)).needed(),
    key("min_azproxy", "The oldest azproxy that may serve the site. azproxy package raises it when the file uses a newer key.", Shape::Text("0.3.0")),
    key("site", "The name, the hosts and the kind of the site.", Shape::Table(&SITE)).needed(),
    key("package", "What goes into the package.", Shape::Table(&PACKAGE)),
    key("prerender", "The pages a deploy renders before it goes live: auto (the ones of this file and the ones the renderer finds), listed (only the ones of this file) or off. Default: auto.", Shape::Word(&["auto", "listed", "off"])).web(),
    key("prerender_max", "The most pages a deploy renders. Default: 200.", Shape::Int(1, 2000, 200)).web(),
    key("pages", "How long a rendered page is good, and where its PHP runs. The first entry that covers a page says how long it is kept. Without an entry a page of a PHP site is good for 1h and is made again on a write.", Shape::Rows(&PAGE)).web(),
    key("server_functions", "Functions that a page in the browser calls and that run on the server, in PHP or in a WebAssembly program of the site.", Shape::Rows(&FUNCTION)).web(),
    key("line", "What a page in the browser may open through the server. Everything else is closed.", Shape::Table(&LINE)).web(),
    key("idle_controls", "Written when a desktop app is packed: how many controls do nothing in the browser yet.", Shape::Int(0, 1_000_000, 12)).web(),
    key("run", "How the app runner starts the app.", Shape::Table(&RUN)),
    key("access", "Who may see which paths. Nobody gets them while the site has no sign-in of this mode.", Shape::Table(&ACCESS)),
    key("routes", "Special pages, closed paths and the paths the proxy answers itself.", Shape::Table(&ROUTES)),
    key("redirects", "Addresses that send a visitor to another one.", Shape::Rows(&REDIRECT)).was("redirect"),
    key("rewrites", "Paths that another path answers for.", Shape::Rows(&REWRITE)).was("rewrite"),
    key("headers", "Headers that go with the answers.", Shape::Rows(&HEADER)).was("header"),
    key("limits", "How often a path may be asked for.", Shape::Rows(&LIMIT)).was("limit"),
    key("cache", "How long a browser keeps the files.", Shape::Rows(&CACHE)),
    key("app_cache", "The answers of the app that the proxy keeps.", Shape::Table(&APP_CACHE)),
    key("optimize", "What the packager makes smaller: everything, unless something is turned off here. false turns all of it off.", Shape::OneOf(&[Shape::Table(&OPTIMIZE), Shape::Off])),
    key("types", "The media type of an extension.", Shape::Map("webmanifest", "application/manifest+json")),
    key("health", "The page that shows that the app is well.", Shape::Table(&HEALTH)),
    key("relay", "The database of the site.", Shape::Table(&RELAY)),
    key("client", "For the kind app.", Shape::Table(&CLIENT)),
    key("deploy", "How a new version goes live.", Shape::Table(&DEPLOY)),
];

impl Shape {
    /// The keys of an object of this shape.
    #[must_use]
    pub fn table(&self) -> Option<&'static [Key]> {
        match self {
            Shape::Table(keys) => Some(keys),
            Shape::OneOf(shapes) => shapes.iter().find_map(Shape::table),
            _ => None,
        }
    }

    /// The keys of the objects in a list of this shape.
    #[must_use]
    pub fn rows(&self) -> Option<&'static [Key]> {
        match self {
            Shape::Rows(keys) => Some(keys),
            Shape::OneOf(shapes) => shapes.iter().find_map(Shape::rows),
            _ => None,
        }
    }

    /// An example of a value, as JSON.
    #[must_use]
    pub fn example(&self) -> String {
        let text = |text: &str| crate::json::to_text(&crate::json::Json::Str(text.to_string()));
        match self {
            Shape::Text(example) | Shape::Time(example) | Shape::TimeOr(_, example) | Shape::Rate(example) | Shape::Size(example) => text(example),
            Shape::Word(words) => text(words.first().unwrap_or(&"")),
            Shape::Int(_, _, example) => example.to_string(),
            Shape::Flag(example) => example.to_string(),
            Shape::Off => "false".to_string(),
            Shape::Texts(example) => format!("[{}]", text(example)),
            Shape::Words(words) => format!("[{}]", text(words.first().unwrap_or(&""))),
            Shape::Ints(_, _, example) => format!("[{example}]"),
            Shape::Table(keys) => object_example(keys),
            Shape::Rows(keys) => format!("[{}]", object_example(keys)),
            Shape::Map(name, value) => format!("{{ {}: {} }}", text(name), text(value)),
            Shape::OneOf(shapes) => shapes.first().map_or_else(String::new, Shape::example),
        }
    }
}

/// An object with the keys that have to be there, or with the first one.
fn object_example(keys: &[Key]) -> String {
    let mut shown: Vec<&Key> = keys.iter().filter(|key| key.needed).collect();
    if shown.is_empty() {
        shown.extend(keys.first());
    }
    let parts: Vec<String> = shown.into_iter().map(Key::example).collect();
    format!("{{ {} }}", parts.join(", "))
}

impl Key {
    /// `"render": "1h"`
    #[must_use]
    pub fn example(&self) -> String {
        format!("\"{}\": {}", self.name, self.shape.example())
    }
}
