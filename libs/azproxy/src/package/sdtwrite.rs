//! The files the packager writes for the app runner (DESIGN 2.5, server mode): `sdt.toml` of the kind `wasix`, the PHP settings
//! file `azrun.ini`, and the router `azrun-router.php` that does what the `.htaccess` rewrites did, for the PHP built-in server.
//!
//! The browser mode (`kind = "client-php"`, the relay and the service worker) needs the new tables of DESIGN 2.5 in `sitemeta`;
//! until they are there, the server mode is what the packager writes, and the modes of DESIGN 3A go to `.azproxy/relay/mode.toml`.

use azlin_sdt::{browser_check, templates};

use crate::sqlgate::allowlist::toml_string;

use super::{
    compat::php_string,
    detect::Detection,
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
    /// The site has its database settings: its installer is closed.
    pub set_up: bool,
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
    let platform = detection.framework.platform();
    let docroot = docroot_guest(detection);
    let mut text = format!(
        "# Written by azproxy package ({}). Change it and package again: a second run keeps .azproxy/sdt.toml and writes what it\n# detects to .azproxy/sdt.generated.toml. See .azproxy/report.txt for what was found and translated.\nformat = 2\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = {}\nhosts = [{}]\nkind = \"wasix\"\n\n",
        detection.framework.name(),
        toml_string(spec.name),
        toml_string(spec.host)
    );
    let mut exclude: Vec<String> = [".env", ".env.*", "*.log", "*.sqlite", "node_modules/*", ".git*", ".DS_Store"].iter().map(|item| (*item).to_string()).collect();
    let own = |items: &[&str]| items.iter().map(|item| (*item).to_string()).collect::<Vec<String>>();
    if let Some(platform) = platform {
        exclude.extend(own(platform.exclude));
        if spec.set_up {
            exclude.extend(own(platform.install_files).iter().map(|item| if detection.docroot.is_empty() { item.clone() } else { format!("{}/{item}", detection.docroot) }));
        }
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
    let mut preview_only: Vec<String> = Vec::new();
    if let Some(platform) = platform {
        preview_only.extend(own(platform.upkeep));
        let closed = own(platform.install);
        let known = own(platform.deny);
        deny.extend(known.into_iter().filter(|pattern| !spec.rules.deny.contains(pattern)));
        if spec.set_up {
            deny.extend(closed);
        } else {
            preview_only.extend(closed);
        }
    }
    text.push_str(&format!("[routes]\ndeny = {}\n", list(&deny)));
    if !preview_only.is_empty() {
        text.push_str(&format!("# Only a browser that holds the preview link of the site (azproxy preview) reaches these.\npreview_only = {}\n", list(&preview_only)));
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
            text.push_str(&format!("\n[[limit]]\nmatch = {}\nmethod = \"POST\"\nper_address = \"10/min\"\nper_site = \"120/min\"\n", toml_string(pattern)));
        }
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
    let secrets = own(platform.map_or(&["DB_PASSWORD"], |platform| platform.secrets));
    text.push_str(&format!("# The names of the secrets the app reads with getenv(). Set each on the proxy: azproxy set --site HOST --secret NAME\nsecrets = {}\n", list(&secrets)));
    let (memory, seconds) = platform.map_or((768, 30), |platform| (platform.memory_mb, platform.request_seconds));
    text.push_str(&format!("\n[run.limits]\nmemory_mb = {memory}\nrequest_seconds = {seconds}\n"));
    text.push_str("\n[run.env]\nTZ = \"UTC\"\n");
    let mut env: Vec<(&str, String)> = platform.iter().flat_map(|platform| platform.env.iter().chain(platform.database)).map(|(name, value)| (*name, (*value).to_string())).collect();
    for name in &secrets {
        if !env.iter().any(|(known, _)| known == name) {
            env.push((name, format!("${{secret:{name}}}")));
        }
    }
    for (name, value) in &env {
        text.push_str(&format!("{name} = {}\n", toml_string(value)));
    }
    text.push_str("\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n");
    for folder in platform.iter().flat_map(|platform| platform.writable).filter(|folder| folder.moved) {
        text.push_str(&format!("\n# What the app writes to {}/ goes here: the app folder is read only.\n[[run.mount]]\nguest = \"/data/{}\"\npersist = \"{}\"\nquota_mb = {}\n", folder.path, folder.name, folder.name, folder.quota_mb));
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

/// Whether the rules need the router.
#[must_use]
pub fn needs_router(rules: &Rules) -> bool {
    !rules.pages.is_empty() || !rules.fronts.is_empty() || rules.hidden || !rules.quiet.is_empty()
}

/// The router for the PHP built-in server: the page map and the front controllers of `.htaccess`. `None` when there are none.
#[must_use]
pub fn router_php(rules: &Rules, scripts: &[&str]) -> Option<String> {
    if !needs_router(rules) {
        return None;
    }
    let pages: Vec<String> = rules.pages.iter().map(|(path, script)| format!("    {} => {},", php_string(path), php_string(script))).collect();
    let mut fronts = rules.fronts.clone();
    fronts.sort_by_key(|front| std::cmp::Reverse(front.dir.len()));
    let quiet: Vec<String> = rules.quiet.iter().map(|dir| php_string(dir)).collect();
    let scripts: Vec<String> = scripts.iter().map(|script| php_string(script)).collect();
    let fronts: Vec<String> = fronts
        .iter()
        .map(|front| format!("    [{}, {}, {}],", php_string(&front.dir), php_string(&front.script), front.param.as_deref().map_or_else(|| "null".to_string(), php_string)))
        .collect();
    Some(format!(
        "<?php
// Written by azproxy package from the .htaccess rules of the site. The PHP built-in server asks this script first:
// a path of the page map runs its script, a file that is there is served, any other path goes to the front controller.
// A hidden file is never served, and with a list of scripts no other script is run by its path.
$azPath = rawurldecode((string) (parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH) ?: '/'));
$azScripts = [{}];
$azQuiet = [{}];
$azPages = [
{}
];
$azFronts = [
{}
];
if (preg_match('#/\\.(?!well-known(/|$))#', $azPath)) {{
    http_response_code(404);
    return true;
}}
// `/index.php/news/1`: the script, and the rest of the path for it.
$azRest = '';
if (preg_match('#^(/.*?\\.php)(/.*)$#s', $azPath, $azMatch) && is_file($_SERVER['DOCUMENT_ROOT'] . $azMatch[1])) {{
    [, $azPath, $azRest] = $azMatch;
}}
$azScript = $azPages[$azPath] ?? $azPages[rtrim($azPath, '/')] ?? null;
$azIndex = rtrim($azPath, '/') . '/index.php';
if ($azScripts !== [] && $azPath !== '/' && !in_array($azIndex, $azScripts, true) && is_file($_SERVER['DOCUMENT_ROOT'] . $azIndex)) {{
    http_response_code(403);
    return true;
}}
if ($azScript === null && preg_match('/\\.(php\\d?|phtml|inc)$/i', $azPath) && is_file($_SERVER['DOCUMENT_ROOT'] . $azPath)) {{
    if ($azScripts !== [] && !in_array($azPath, $azScripts, true)) {{
        http_response_code(403);
        return true;
    }}
    foreach ($azQuiet as $azDir) {{
        if (strncmp($azPath, $azDir, strlen($azDir)) === 0) {{
            http_response_code(403);
            return true;
        }}
    }}
    if ($azRest !== '') {{
        $azScript = $azPath;
        $_SERVER['PATH_INFO'] = $azRest;
    }}
}}
if ($azScript === null) {{
    if ($azPath !== '/' && file_exists($_SERVER['DOCUMENT_ROOT'] . $azPath)) {{
        unset($azPath, $azPages, $azFronts, $azDir, $azFront, $azParam, $azScripts, $azQuiet, $azRest, $azMatch, $azIndex, $azScript);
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
    unset($azPath, $azPages, $azFronts, $azDir, $azFront, $azParam, $azScripts, $azQuiet, $azRest, $azMatch, $azIndex, $azScript);
    return false;
}}
$_SERVER['SCRIPT_NAME'] = $azScript;
$_SERVER['PHP_SELF'] = $azScript . $azRest;
$_SERVER['SCRIPT_FILENAME'] = $_SERVER['DOCUMENT_ROOT'] . $azScript;
chdir(dirname($_SERVER['SCRIPT_FILENAME']));
unset($azPath, $azPages, $azFronts, $azDir, $azFront, $azParam, $azScripts, $azQuiet, $azRest, $azMatch, $azIndex, $azScript);
require $_SERVER['SCRIPT_FILENAME'];
return true;
",
        scripts.join(", "),
        quiet.join(", "),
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
