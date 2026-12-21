//! The files the packager writes for the app runner (DESIGN 2.5, server mode): `sdt.toml` of the kind `wasix`, the PHP settings
//! file `azrun.ini`, and the router `azrun-router.php` that does what the `.htaccess` rewrites did, for the PHP built-in server.
//!
//! The browser mode (`kind = "client-php"`, the relay and the service worker) needs the new tables of DESIGN 2.5 in `sitemeta`;
//! until they are there, the server mode is what the packager writes, and the modes of DESIGN 3A go to `.azproxy/relay/mode.toml`.

use azlin_sdt::{browser_check, templates};

use crate::sqlgate::allowlist::toml_string;

use super::{
    detect::{Detection, Framework},
    htaccess::{ttl_text, Rules},
};

/// The PHP of the tools store, as the template `php` pins it (one place for the pin).
const FALLBACK_RUNTIME: &str = "runtime = { tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-57e4456fecc2bd3bdc6805e45127cb4e580933d5d87dbc99d65769c179b03da0\" }";

/// The `runtime = ...` line of the template `php`.
#[must_use]
pub fn runtime_line() -> String {
    templates::find("php")
        .and_then(|template| template.files.iter().find(|file| file.path == "sdt.toml"))
        .and_then(|file| file.text.lines().find(|line| line.starts_with("runtime = ")))
        .unwrap_or(FALLBACK_RUNTIME)
        .to_string()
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
    /// Whether the router is written (the `.htaccess` rules need it and the framework has none).
    pub router: bool,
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

/// The text of `sdt.toml`.
#[must_use]
pub fn sdt_toml(spec: &Spec<'_>) -> String {
    let detection = spec.detection;
    let laravel = matches!(detection.framework, Framework::Laravel { .. });
    let docroot = docroot_guest(detection);
    let mut text = format!(
        "# Written by azproxy package ({}). Change it and package again: a second run keeps .azproxy/sdt.toml and writes what it\n# detects to .azproxy/sdt.generated.toml. See .azproxy/report.txt for what was found and translated.\nformat = 2\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = {}\nhosts = [{}]\nkind = \"wasix\"\n\n",
        detection.framework.name(),
        toml_string(spec.name),
        toml_string(spec.host)
    );
    let mut exclude: Vec<String> = [".env", ".env.*", "*.log", "*.sqlite", "node_modules/*", ".git*", ".DS_Store"].iter().map(|item| (*item).to_string()).collect();
    if laravel {
        exclude.extend(["storage/*".to_string(), "tests/*".to_string()]);
    }
    let baseline: Vec<String> = browser_check::server_baseline().iter().map(|name| (*name).to_string()).collect();
    text.push_str(&format!(
        "[package]\n# The folder of the app; it is mounted at /app in the app runner.\nroot = \"app\"\nexclude = {}\n# A bar for browsers without these features; browser_check = false turns it off.\nbrowser_baseline = {}\n\n",
        list(&exclude),
        list(&baseline)
    ));
    let mut deny: Vec<String> = ["/azrun.ini", "/azrun-*", "/.ht*", "/_ht*", "/.env*", "/.git*"].iter().map(|item| (*item).to_string()).collect();
    if detection.docroot.is_empty() {
        deny.extend(["/composer.json", "/composer.lock", "/vendor/*"].iter().map(|item| (*item).to_string()));
    }
    for pattern in &spec.rules.deny {
        if !deny.contains(pattern) {
            deny.push(pattern.clone());
        }
    }
    text.push_str(&format!("[routes]\ndeny = {}\n", list(&deny)));
    if !spec.rules.index.is_empty() {
        text.push_str(&format!("index = {}\n", list(&spec.rules.index)));
    }
    if let Some(page) = &spec.rules.not_found {
        text.push_str(&format!("not_found = {}\n", toml_string(page)));
    }
    for dir in &spec.statics {
        text.push_str(&format!("\n[[routes.static]]\nprefix = {}\nfrom = \"tree\"\n", toml_string(&format!("/{dir}/"))));
    }
    for (from, to, status) in &spec.rules.redirects {
        text.push_str(&format!("\n[[redirect]]\nfrom = {}\nto = {}\nstatus = {status}\n", toml_string(from), toml_string(to)));
    }
    for (pattern, header, value) in &spec.rules.headers {
        text.push_str(&format!("\n[[header]]\nmatch = {}\nset = {{ {header} = {} }}\n", toml_string(pattern), toml_string(value)));
    }
    for (pattern, seconds) in &spec.rules.cache {
        text.push_str(&format!("\n[[cache]]\nmatch = {}\nttl = {}\n", toml_string(pattern), toml_string(&ttl_text(*seconds))));
    }
    text.push_str("\n[optimize]\nvariants = [\"br\", \"gzip\"]\n\n[run]\n");
    text.push_str(&runtime_line());
    let mut command: Vec<String> = ["php", "-c", "/app/azrun.ini", "-S", "127.0.0.1:${PORT}", "-t"].iter().map(|item| (*item).to_string()).collect();
    command.push(docroot.clone());
    if let Some(router) = &detection.router {
        command.push(format!("/app/{router}"));
    } else if spec.router {
        command.push(format!("{docroot}/azrun-router.php"));
    }
    text.push_str(&format!("\ncommand = {}\nport = \"auto\"\nworkdir = {}\nnetwork = \"loopback\"\n", list(&command), toml_string(&docroot)));
    if laravel {
        text.push_str("# The names of the secrets the app reads. Set each on the proxy: azproxy set --site HOST --secret APP_KEY\nsecrets = [\"APP_KEY\", \"DB_PASSWORD\"]\n");
    } else {
        text.push_str("# The names of the secrets the app reads with getenv(). Set each on the proxy: azproxy set --site HOST --secret DB_PASSWORD\nsecrets = [\"DB_PASSWORD\"]\n");
    }
    text.push_str(&format!("\n[run.limits]\nmemory_mb = {}\nrequest_seconds = {}\n", if laravel { 1024 } else { 768 }, if laravel { 60 } else { 30 }));
    text.push_str("\n[run.env]\nTZ = \"UTC\"\nDB_PASSWORD = \"${secret:DB_PASSWORD}\"\n");
    if laravel {
        text.push_str("APP_ENV = \"production\"\nAPP_DEBUG = \"false\"\nAPP_URL = \"https://${HOST}\"\nAPP_KEY = \"${secret:APP_KEY}\"\nLOG_CHANNEL = \"stderr\"\nAPP_LOG = \"errorlog\"\nCACHE_DRIVER = \"file\"\nSESSION_DRIVER = \"file\"\n");
    }
    text.push_str("\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n");
    if laravel {
        text.push_str("\n# Laravel 5 writes to storage/ in the app folder; the tree is read-only. P2 checks which writes need this folder.\n[[run.mount]]\nguest = \"/data/storage\"\npersist = \"storage\"\nquota_mb = 1024\n");
    }
    text.push_str(&format!("\n[health]\npath = {}\nexpect = [200]\n", toml_string(&spec.health)));
    text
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
        let safe = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/' | ':'));
        if !safe(key) || !safe(value) {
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

/// The file that PHP runs before each script (`auto_prepend_file`): it puts the tag of the browser check before `</head>` of a
/// response that is HTML, then runs the prepend file of the old server, if `.htaccess` named one.
#[must_use]
pub fn prepend_php(tag: &str, old_prepend: Option<&str>) -> String {
    let old = old_prepend.map_or_else(String::new, |path| format!("require {};\n", php_string(path)));
    format!(
        "<?php
// Written by azproxy package: the bar for old browsers (DESIGN 5.10) in the HTML that PHP writes.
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
    if ($azAt === false || stripos($azHtml, 'azl-check.') !== false) {{
        return $azHtml;
    }}
    $azDone = true;
    return substr($azHtml, 0, $azAt) . {} . substr($azHtml, $azAt);
}});
{old}",
        php_string(tag)
    )
}

fn php_string(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The router for the PHP built-in server: the page map and the front controllers of `.htaccess`. `None` when there are none.
#[must_use]
pub fn router_php(rules: &Rules) -> Option<String> {
    if rules.pages.is_empty() && rules.fronts.is_empty() {
        return None;
    }
    let pages: Vec<String> = rules.pages.iter().map(|(path, script)| format!("    {} => {},", php_string(path), php_string(script))).collect();
    let mut fronts = rules.fronts.clone();
    fronts.sort_by_key(|front| std::cmp::Reverse(front.dir.len()));
    let fronts: Vec<String> = fronts
        .iter()
        .map(|front| format!("    [{}, {}, {}],", php_string(&front.dir), php_string(&front.script), front.param.as_deref().map_or_else(|| "null".to_string(), php_string)))
        .collect();
    Some(format!(
        "<?php
// Written by azproxy package from the .htaccess rules of the site. The PHP built-in server asks this script first:
// a path of the page map runs its script, a file that is there is served, any other path goes to the front controller.
$azPath = rawurldecode(parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH) ?? '/');
$azPages = [
{}
];
$azFronts = [
{}
];
$azScript = $azPages[$azPath] ?? $azPages[rtrim($azPath, '/')] ?? null;
if ($azScript === null) {{
    if ($azPath !== '/' && file_exists($_SERVER['DOCUMENT_ROOT'] . $azPath)) {{
        return false;
    }}
    foreach ($azFronts as [$azDir, $azFront, $azParam]) {{
        if (strncmp($azPath, $azDir, strlen($azDir)) === 0 || $azPath . '/' === $azDir) {{
            $azScript = $azFront;
            if ($azParam !== null) {{
                $_GET[$azParam] = $_REQUEST[$azParam] = ltrim((string) substr($azPath, strlen($azDir)), '/');
            }}
            break;
        }}
    }}
}}
if ($azScript === null) {{
    return false;
}}
$_SERVER['SCRIPT_NAME'] = $_SERVER['PHP_SELF'] = $azScript;
$_SERVER['SCRIPT_FILENAME'] = $_SERVER['DOCUMENT_ROOT'] . $azScript;
chdir(dirname($_SERVER['SCRIPT_FILENAME']));
unset($azPath, $azPages, $azFronts, $azDir, $azFront, $azParam);
require $_SERVER['SCRIPT_FILENAME'];
return true;
",
        pages.join("\n"),
        fronts.join("\n")
    ))
}

/// The `[relay]` table appended to `build/sdt.toml` when packaging a site that uses the SQL relay.
#[must_use]
pub fn relay_toml(sql: super::SqlMode) -> String {
    format!(
        "\n[relay]\nalias = \"main\"\nmode = {}\nrow_cap = 1000\nsecret_name = \"DB_URL\"\nmax_running = 8\nmax_read_queue = 256\nmax_write_queue = 64\ncache_ttl_s = 10\ncache_max_mb = 8\nstmts_per_10s = 200\nconns_per_token = 4\nhandles_cap = 2000\nsession_life_s = 3600\nallow_write = true\n",
        toml_string(sql.word())
    )
}

/// The first azproxy that reads the table `[relay]`: a file that has it is for no older one.
pub static RELAY_SINCE: &str = "0.3.0";

/// `text` with `min_azproxy` raised to [`RELAY_SINCE`], or added at the top when it has none. A higher one stays.
#[must_use]
pub fn for_relay(text: &str) -> String {
    let is_min = |line: &str| line.split_once('=').is_some_and(|(key, _)| key.trim() == "min_azproxy");
    // Only the lines above the first table are the keys of the file itself.
    let top = text.lines().take_while(|line| !line.trim_start().starts_with('['));
    let have = top.clone().find(|line| is_min(line)).and_then(|line| line.split('"').nth(1)).map(str::to_string);
    let numbers = |version: &str| version.split('.').map(|part| part.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    match have {
        Some(have) if numbers(&have) >= numbers(RELAY_SINCE) => text.to_string(),
        Some(have) => text.replacen(&format!("min_azproxy = \"{have}\""), &format!("min_azproxy = \"{RELAY_SINCE}\""), 1),
        None => format!("min_azproxy = \"{RELAY_SINCE}\"\n{text}"),
    }
}

#[cfg(test)]
#[path = "sdtwrite_test.rs"]
mod tests;
