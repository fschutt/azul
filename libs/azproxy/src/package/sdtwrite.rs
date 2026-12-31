//! The files the packager writes for the app runner (DESIGN 2.5, server mode): the tables of the site (`sitejson.rs` makes the `azproxy.json` of them), the PHP settings
//! file `azrun.ini`, and the router `azrun-router.php` that does what the `.htaccess` files did, for the PHP built-in server: the rules
//! of the site as data, and `compat/azrun-route.php`, which reads them.
//!
//! The browser mode (`kind = "client-php"`, the relay and the service worker) needs the new tables of DESIGN 2.5 in `sitemeta`;
//! until they are there, the server mode is what the packager writes, and the modes of DESIGN 3A go to `.azproxy/relay/mode.toml`.

use azlin_sdt::{browser_check, pack::AZPROXY_VERSION, setups, sitefile, sitemeta_run::Program, templates};

use crate::sqlgate::allowlist::toml_string;

use super::{
    compat::php_string,
    detect::{Detection, PASSWORD_NAME},
    frameworks,
    htaccess::{ttl_text, Effect, Rules},
    quotes::Escaping,
};

/// The PHP of the tools store, as the template `php` pins it (one place for the pin).
const FALLBACK_RUNTIME: &str = "runtime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c\" }";

/// The `runtime = ...` line of the template `php`.
#[must_use]
pub fn runtime_line() -> String {
    templates::find("php")
        .and_then(|template| template.files.iter().find(|file| file.path == sitefile::FILE))
        .and_then(|file| sitefile::parse(&templates::fill(file.text, "php", "php"), AZPROXY_VERSION).ok())
        .and_then(|site| site.meta.run)
        .and_then(|run| match run.program {
            Program::Package { tool, version, sha256 } => Some(format!("runtime = {{ tool = {}, version = {}, sha256 = {} }}", toml_string(&tool), toml_string(&version), toml_string(&sha256))),
            Program::Module(_) => None,
        })
        .unwrap_or_else(|| FALLBACK_RUNTIME.to_string())
}

/// What the files are written from.
#[derive(Clone, Debug)]
pub struct Spec<'a> {
    pub name: &'a str,
    pub host: &'a str,
    pub detection: &'a Detection,
    pub rules: &'a Rules,
    /// Folders of the docroot that hold no PHP (`css`, `img`): the proxy serves them from the tree.
    pub statics: Vec<String>,
    /// A path that answers 200 when the app runs.
    pub health: String,
    /// `[package] allow`: files with names that look like keys, and are none.
    pub allow: Vec<String>,
    /// The site has its database settings: its installer is closed.
    pub set_up: bool,
    /// Its code opens a database.
    pub uses_database: bool,
}

fn list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| toml_string(item)).collect();
    format!("[{}]", quoted.join(", "))
}

/// The guest folder the PHP server serves.
#[must_use]
pub fn docroot_guest(detection: &Detection) -> String {
    if detection.docroot.is_empty() {
        "/app".to_string()
    } else {
        format!("/app/{}", detection.docroot)
    }
}

/// The tables of the site, as text.
#[must_use]
pub fn sdt_toml(spec: &Spec<'_>) -> String {
    let detection = spec.detection;
    let platform = detection.framework.platform();
    let docroot = docroot_guest(detection);
    let mut text = format!(
        "# {}\nformat = 2\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = {}\nhosts = [{}]\nkind = \"wasix\"\n\n",
        detection.framework.name(),
        toml_string(spec.name),
        toml_string(spec.host)
    );
    let mut exclude: Vec<String> = [".env", ".env.*", "*.log", "*.sqlite", "node_modules/*", ".git*", ".DS_Store", "._*"].iter().map(|item| (*item).to_string()).collect();
    let own = |items: &[&str]| items.iter().map(|item| (*item).to_string()).collect::<Vec<String>>();
    if let Some(platform) = platform {
        exclude.extend(own(platform.exclude));
        if spec.set_up || (frameworks::setup_of(detection).is_some() && !platform.setup_needs_installer) {
            exclude.extend(own(platform.install_files).iter().map(|item| if detection.docroot.is_empty() { item.clone() } else { format!("{}/{item}", detection.docroot) }));
        }
    }
    let ready = frameworks::setup_of(detection);
    if detection.framework.is_php() {
        exclude.extend(own(&frameworks::WORDPRESS_INSTALL));
    }
    let baseline: Vec<String> = browser_check::server_baseline().iter().map(|name| (*name).to_string()).collect();
    text.push_str(&format!(
        "[package]\n# The folder of the app; it is mounted at /app in the app runner.\nroot = \"app\"\nexclude = {}\n{}# A bar for browsers without these features; browser_check = false turns it off.\nbrowser_baseline = {}\n\n",
        list(&exclude),
        if spec.allow.is_empty() { String::new() } else { format!("# Files of the release and public certificates: their names look like keys, and they are none.\nallow = {}\n", list(&spec.allow)) },
        list(&baseline)
    ));
    let mut deny: Vec<String> = ["*.ini", "/azrun-*", "/.ht*", "/_ht*", "/.env*", "/.git*"].iter().map(|item| (*item).to_string()).collect();
    if detection.docroot.is_empty() {
        deny.extend(["/composer.json", "/composer.lock", "/vendor/*"].iter().map(|item| (*item).to_string()));
    }
    for pattern in &spec.rules.deny {
        if !deny.contains(pattern) {
            deny.push(pattern.clone());
        }
    }
    let mut preview_only: Vec<String> = Vec::new();
    if let Some(platform) = platform {
        preview_only.extend(own(platform.upkeep));
        let closed = own(platform.install);
        let known = own(platform.deny);
        deny.extend(known.into_iter().filter(|pattern| !spec.rules.deny.contains(pattern)));
        if spec.set_up || ready.is_some() {
            deny.extend(closed);
        } else {
            preview_only.extend(closed);
        }
    }
    if detection.framework.is_php() {
        deny.extend(own(&frameworks::WORDPRESS_INSTALL).into_iter().filter(|path| !spec.rules.deny.contains(path)));
    }
    // The installer of a framework in a folder of the site is as open as one at the top.
    if let Some((folder, platform)) = detection.inner.as_ref().and_then(|(dir, framework)| Some((frameworks::served_folder(detection, dir)?, framework.platform()?))) {
        preview_only.extend(platform.install.iter().map(|path| format!("/{folder}{path}")));
    }
    if !spec.rules.require.is_empty() {
        text.push_str(&format!(
            "# The old server asked for a password here (.htaccess). A visitor signs in at the proxy now; who may, azproxy access invite says.\n[access]\nmode = {}\nrequire = {}\n\n",
            toml_string(super::passwords::MODE.word()),
            list(&spec.rules.require)
        ));
    }
    text.push_str(&format!("[routes]\ndeny = {}\n", list(&deny)));
    if !preview_only.is_empty() {
        text.push_str(&format!("# Only a browser that holds the preview link of the site (azproxy site preview) reaches these.\npreview_only = {}\n", list(&preview_only)));
    }
    if !spec.rules.index.is_empty() {
        text.push_str(&format!("index = {}\n", list(&spec.rules.index)));
    }
    if let Some(page) = &spec.rules.not_found {
        text.push_str(&format!("not_found = {}\n", toml_string(page)));
    }
    for dir in spec.statics.iter().filter(|dir| !deny.contains(&format!("/{dir}/*"))) {
        text.push_str(&format!("\n[[routes.static]]\nprefix = {}\nfrom = \"tree\"\n", toml_string(&format!("/{dir}/"))));
    }
    for (from, to, status) in &spec.rules.redirects {
        text.push_str(&format!("\n[[redirect]]\nfrom = {}\nto = {}\nstatus = {status}\n", toml_string(from), toml_string(to)));
    }
    for (pattern, header, value) in &spec.rules.headers {
        text.push_str(&format!("\n[[header]]\nmatch = {}\nset = {{ {header} = {} }}\n", toml_string(pattern), toml_string(value)));
    }
    if let Some(platform) = platform {
        for pattern in platform.admin {
            text.push_str(&format!("\n[[header]]\nmatch = {}\nset = {{ X-Robots-Tag = \"noindex\" }}\n", toml_string(pattern)));
        }
        for pattern in platform.login {
            text.push_str(&format!("\n[[limit]]\nmatch = {}\nmethod = \"POST\"\nper_address = \"60/min\"\nper_site = \"600/min\"\n", toml_string(pattern)));
        }
    }
    for (pattern, seconds) in &spec.rules.cache {
        text.push_str(&format!("\n[[cache]]\nmatch = {}\nttl = {}\n", toml_string(pattern), toml_string(&ttl_text(*seconds))));
    }
    text.push_str("\n[optimize]\nvariants = [\"br\", \"gzip\"]\n\n[run]\n");
    text.push_str(&runtime_line());
    let mut command: Vec<String> = ["php", "-c", "/app/azrun.ini", "-S", "127.0.0.1:${PORT}", "-t"].iter().map(|item| (*item).to_string()).collect();
    command.push(docroot.clone());
    command.push(format!("{docroot}/{ROUTER_NAME}"));
    text.push_str(&format!("\ncommand = {}\nport = \"auto\"\nworkdir = {}\nnetwork = \"loopback\"\n", list(&command), toml_string(&docroot)));
    text.push_str(&frameworks::of_template(detection).run);
    // An app waits until each secret that it names is set, so it names the password of a database only when it has one.
    let has_database = spec.uses_database || ready.is_some() || platform.is_some_and(|platform| !platform.database_by_code);
    let secrets: Vec<String> = own(platform.map_or(&[PASSWORD_NAME], |platform| platform.secrets)).into_iter().filter(|name| has_database || name != PASSWORD_NAME).collect();
    text.push_str(&format!(
        "# The names of the secrets the app reads with getenv(). Set each on the servers: azproxy set --site HOST --secret NAME --network NAME\n{}secrets = {}\n",
        if has_database { "# DB_HOST, DB_PORT, DB_NAME, DB_USER and DB_PASSWORD get their values by themselves once the site has its database: azproxy relay bind\n" } else { "" },
        list(&secrets)
    ));
    let (memory, seconds) = platform.map_or((768, 30), |platform| (platform.memory_mb, platform.request_seconds));
    text.push_str(&format!("\n[run.limits]\nmemory_mb = {memory}\nrequest_seconds = {seconds}\n"));
    text.push_str("\n[run.env]\nTZ = \"UTC\"\n");
    let mut env: Vec<(&str, String)> = platform.iter().flat_map(|platform| platform.env.iter().chain(platform.database.iter().filter(|_| has_database))).map(|(name, value)| (*name, (*value).to_string())).collect();
    for name in &secrets {
        if !env.iter().any(|(known, _)| known == name) {
            env.push((name, format!("${{secret:{name}}}")));
        }
    }
    for (name, value) in &env {
        text.push_str(&format!("{name} = {}\n", toml_string(value)));
    }
    if let Some(ready) = ready {
        text.push_str(&format!(
            "\n# Makes the site and its admin before the first visitor, once: azproxy deploy --setup setup.json. A database with a site in it is left as it is.\n[run.setup]\ncommand = {}\ntimeout_seconds = 300\nvalues = {}\nsecrets = [\"password\"]\n",
            list(&own(&setups::COMMAND)),
            list(&own(ready.values))
        ));
    }
    text.push_str("\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n");
    for folder in platform.iter().flat_map(|platform| platform.writable).filter(|folder| folder.moved) {
        text.push_str(&format!("\n# What the app writes to {}/ goes here: the app folder is read only.\n[[run.mount]]\nguest = \"/data/{}\"\npersist = \"{}\"\nquota_mb = {}\n", folder.path, folder.name, folder.name, folder.quota_mb));
    }
    text.push_str(&format!("\n[health]\npath = {}\nexpect = [200]\n", toml_string(&spec.health)));
    text
}

/// Whether a name or a value goes into `azrun.ini` as it is.
pub(super) fn is_plain(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/' | ':'))
}

/// The text of `azrun.ini`: the settings of the old server that the code needs, and the `php_value`/`php_flag` lines of `.htaccess`.
#[must_use]
pub fn ini_text(detection: &Detection, rules: &Rules) -> String {
    let mut lines = vec!["; Written by azproxy package: the PHP settings of the app (php -c /app/azrun.ini).".to_string()];
    let mut settings: Vec<(String, String)> = vec![
        ("display_errors".into(), "Off".into()),
        ("log_errors".into(), "On".into()),
        ("error_log".into(), "/dev/stderr".into()),
        ("expose_php".into(), "Off".into()),
        ("date.timezone".into(), "UTC".into()),
        ("memory_limit".into(), "256M".into()),
    ];
    if detection.short_tags.0 > 0 {
        settings.push(("short_open_tag".into(), "On".into()));
    }
    for (key, value) in &rules.ini {
        // The setting is switched off, as it is here without a line.
        if value.is_empty() && is_plain(key) {
            continue;
        }
        if !is_plain(key) || !is_plain(value) {
            lines.push(format!("; not taken from .htaccess: {key} (a name or a value with other characters)"));
            continue;
        }
        settings.retain(|(known, _)| !known.eq_ignore_ascii_case(key));
        settings.push((key.clone(), value.clone()));
    }
    for (key, value) in settings {
        lines.push(format!("{key} = {value}"));
    }
    lines.join("\n") + "\n"
}

/// The file that PHP runs before each script (`auto_prepend_file`): it puts a tag (the one of the browser check, or the page script) before
/// `</head>` of a response that is HTML and does not hold `mark` yet, then runs the prepend file of before, if there was one.
#[must_use]
pub fn prepend_php(tag: &str, mark: &str, old_prepend: Option<&str>) -> String {
    let old = old_prepend.map_or_else(String::new, |path| format!("require {};\n", php_string(path)));
    format!(
        "<?php
// Written by azproxy package: a script of the proxy in the HTML that PHP writes.
ob_start(static function (string $azHtml): string {{
    static $azDone = false;
    if ($azDone) {{
        return $azHtml;
    }}
    foreach (headers_list() as $azHeader) {{
        if (stripos($azHeader, 'content-type:') === 0 && stripos($azHeader, 'text/html') === false) {{
            return $azHtml;
        }}
    }}
    $azAt = stripos($azHtml, '</head');
    if ($azAt === false || stripos($azHtml, {}) !== false) {{
        return $azHtml;
    }}
    $azDone = true;
    return substr($azHtml, 0, $azAt) . {} . substr($azHtml, $azAt);
}});
{old}",
        php_string(mark),
        php_string(tag)
    )
}

/// The router in the served folder, and the file in the app folder that it reads.
pub const ROUTER_NAME: &str = "azrun-router.php";
pub const ROUTE_LIBRARY_NAME: &str = "azrun-route.php";
pub static ROUTE_LIBRARY: &str = include_str!("../../compat/azrun-route.php");

/// The router for the PHP built-in server: the rules of the site as data. `routes` are the ones of the `azproxy.json` that is packed, so the
/// router and the proxy refuse the same paths. `escaping`: a site that needs it runs no script before
/// the start file did.
#[must_use]
pub fn router_php(rules: &Rules, deny: &[String], preview_only: &[String], scripts: &[&str], docroot: &str, escaping: &Escaping) -> String {
    let texts = |items: &[String]| items.iter().map(|item| php_string(item)).collect::<Vec<_>>().join(", ");
    let or_null = |text: Option<&str>| text.map_or_else(|| "null".to_string(), php_string);
    let mut fronts = rules.fronts.clone();
    fronts.sort_by_key(|front| std::cmp::Reverse(front.dir.len()));
    // Apache reads the folders from the top down; the rows of one file stay in their order.
    let mut access = rules.access.clone();
    access.sort_by_key(|row| row.dir.matches('/').count());
    let word = |effect: Effect| match effect {
        Effect::Deny => "deny",
        Effect::Allow => "allow",
        Effect::NoScripts => "noscripts",
    };
    let lines = |items: Vec<String>| items.iter().map(|item| format!("\n        {item},")).collect::<String>();
    let up = "/..".repeat(docroot.split('/').filter(|part| !part.is_empty()).count());
    format!(
        "<?php
// Written by azproxy package from the .htaccess files and the framework of the site. {ROUTE_LIBRARY_NAME} reads these rules.
$azSite = [
    'deny' => [{}],
    'preview' => [{}],
    'scripts' => [{}],
    'access' => [{}
    ],
    'forbid' => [{}
    ],
    'pages' => [{}
    ],
    'fronts' => [{}
    ],
    'escapes' => {},
];
return require __DIR__ . '{up}/{ROUTE_LIBRARY_NAME}';
",
        texts(deny),
        texts(preview_only),
        scripts.iter().map(|script| php_string(script)).collect::<Vec<_>>().join(", "),
        lines(access.iter().map(|row| format!("[{}, {}, '{}']", php_string(&row.dir), or_null(row.files.as_deref()), word(row.effect))).collect()),
        lines(rules.forbid.iter().map(|rule| format!("[{}, {}, {}, {}]", php_string(&rule.dir), php_string(&rule.regex), rule.except, rule.whole)).collect()),
        lines(rules.pages.iter().map(|(path, script)| format!("{} => {}", php_string(path), php_string(script))).collect()),
        lines(fronts.iter().map(|front| format!("[{}, {}, {}]", php_string(&front.dir), php_string(&front.script), or_null(front.param.as_deref()))).collect()),
        escaping.why().map_or_else(|| "false".to_string(), |line| php_string(&line)),
    )
}

/// The `[relay]` table added to the site when packaging a site that uses the SQL relay.
#[must_use]
pub fn relay_toml(sql: super::SqlMode) -> String {
    format!(
        "\n[relay]\nalias = \"main\"\nmode = {}\nrow_cap = 1000\nsecret_name = \"DB_URL\"\nmax_running = 8\nmax_read_queue = 256\nmax_write_queue = 64\ncache_ttl_s = 2\ncache_max_mb = 8\nstmts_per_10s = 200\nconns_per_token = 4\nhandles_cap = 2000\nsession_life_s = 3600\nallow_write = true\n",
        toml_string(sql.word())
    )
}

/// The first azproxy that reads the table `[relay]`: a file that has it is for no older one.
pub static RELAY_SINCE: &str = "0.3.0";

/// `text` with `min_azproxy` raised to [`RELAY_SINCE`], or added at the top when it has none. A higher one stays.
#[must_use]
pub fn for_relay(text: &str) -> String {
    let wanted = format!("min_azproxy = \"{RELAY_SINCE}\"");
    let numbers = |version: &str| version.split('.').map(|part| part.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    // Only the lines above the first table are the keys of the file itself. A person may write the key with other spaces or quotes.
    let top = lines.iter().position(|line| line.trim_start().starts_with('[')).unwrap_or(lines.len());
    let found = lines[..top].iter_mut().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "min_azproxy" {
            return None;
        }
        let quote = value.trim_start().chars().next().filter(|quote| matches!(quote, '"' | '\''))?;
        let have = value.split(quote).nth(1)?.to_string();
        Some((line, have))
    });
    match found {
        Some((_, have)) if numbers(&have) >= numbers(RELAY_SINCE) => return text.to_string(),
        Some((line, _)) => *line = wanted,
        None => lines.insert(0, wanted),
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
#[path = "sdtwrite_test.rs"]
mod tests;
