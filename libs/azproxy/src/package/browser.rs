//! What a package holds so that a browser can run the PHP of the site (`"php": { "runs": "browser" }`):
//!
//! | Path | What |
//! |---|---|
//! | `/_azl/rt/HASH/` | `php.wasm`, `php.js`, `host.js`, `LICENSES.txt`: the runtime, the same bytes for every site and version |
//! | `/_azl/app/HASH.pak` | the PHP files that pages use, and `.azl/site.json`: where the pages are, the settings of PHP, what to compile first |
//! | `/_azl/app/HASH/PATH` | the PHP files that a page may ask for later |
//! | `/_azl/prepend.php` | puts the page script into the HTML that PHP writes on the server |
//!
//! Everything here is readable by every visitor. So only this goes out: the scripts that the pages reach by their includes, the libraries they load
//! from (WordPress with its themes and plugins, the packages of Composer), and texts such as templates and translations. Data files stay on the
//! server, and so does a file in which the scan finds a secret: a page that needs one is made there. `wp-config.php` is always written new, and
//! the packager stops when the value of a secret is in a file that goes out. The admin area of WordPress is not here (only the functions of
//! `wp-admin/includes`, which its own front pages load).
//!
//! **A CMS stays on the server until its reads have rules** ([`Code::settings_table`]). WordPress, Drupal, Joomla and phpBB keep all their settings in one table, the passwords
//! and keys of plugins among them, and the first query of every page reads that table whole. The relay hides columns and no rows, so whoever lets
//! the pages of such a site run in the browser gives every visitor these passwords. It goes out when every approved statement of the site says
//! which rows and columns it gives ([`crate::sqlgate::gives`]): then a page that needs another row is made by the server. For every other system
//! the relay itself refuses the statements that read such a table ([`crate::sqlgate::settings`]).
//!
//! **Nobody publishes his code by accident.** The scan knows the usual forms of a secret and no others, so a script of the site with settings in
//! its name, one that opens a database or a mail account, and one with a text beside a name like `$dbpass` stay as well ([`doubts`]), until the
//! person names them (`--secret-ok`). And nothing is packaged until the person has said yes to the names of all scripts that go out and to what
//! the approved statements show (`--public-code`): the refusal lists them.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fmt::Write as _,
    fs,
    path::Path,
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    limits::Limits as SdtLimits,
    pack::{brotli_bytes, Added, Extra, ForBrowser, START_TAG},
    pack_walk::Walked,
    sitemeta::{SiteMeta, Source},
    sitemeta_run::{MountSource, Run},
    sitemeta_web::{PagePlans, Runs},
    source::Content,
    text::hex,
    SdtError,
};
use azul_crypto::compat::sha256;
use serde_json::json;

use super::{
    compat::php_string,
    frameworks::{DRUPAL, JOOMLA, PHPBB},
    phpscan::{self, Tok, Token},
    secrets::{self, Class, ScanLimits, Values},
    sdtwrite,
};

/// The script that runs the PHP of a tab; it lies beside the runtime, because a worker reads its parts from its own folder.
pub static HOST: &str = include_str!("../../../php-client/web/host.js");
static KIT_FILES: [&str; 3] = ["php.wasm", "php.js", "LICENSES.txt"];
pub(crate) const KIT_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// The first line of the runtime in one file, as a release has it (written by `php-client/runtime/pack.mjs`).
const PACK_HEAD: &str = "azlin-php-browser 1";
/// The most bytes of the lines before the files.
const PACK_HEAD_MAX: usize = 1024;
/// The hexadecimal digits of a name below `/_azl/`.
const NAME_DIGITS: usize = 32;
/// The most bytes of the archive, unpacked. What is over it is asked for by name.
const MOST_HERE: usize = 16 * 1024 * 1024;
/// A site with no more code than this has all of it in the archive.
const ALL_HERE: u64 = 3 * 1024 * 1024;
/// The marks of each Drupal before version 8.
static OLD_DRUPAL: [&str; 2] = ["includes/bootstrap.inc", "modules/system/system.module"];

/// A file of code that is larger stays on the server.
const MOST_FILE: u64 = 4 * 1024 * 1024;
/// The most files that are compiled before the first page.
const MOST_COMPILED: usize = 600;
/// The time that PHP sees for every file. It is always the same, so the same files make the same archive.
const FILE_TIME: u64 = 1_767_225_600;
/// A value shorter than this is no proof that a file holds the secret: `root` stands in many.
const VALUE_LEAST: usize = 8;

/// The runtime as it lies on this computer.
#[derive(Clone, Debug)]
pub struct Kit {
    /// By the order of [`KIT_FILES`].
    files: Vec<(&'static str, Vec<u8>)>,
    wasm_br: Option<Vec<u8>>,
}

impl Kit {
    /// Reads the runtime from `dir` and checks each file against the `SHA256SUMS` that lies beside it.
    ///
    /// # Errors
    ///
    /// A failure (74) for a file that cannot be read, (2) for one that is not the one of the list.
    pub fn read(dir: &Path) -> Result<Kit, Failure> {
        let read = |name: &str| -> Result<Vec<u8>, Failure> {
            let path = dir.join(name);
            let length = fs::metadata(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?.len();
            if length > KIT_MAX_BYTES {
                return Err(Failure::new(exit::REFUSED, "php-browser", format!("{} is larger than the runtime can be", path.display())));
            }
            fs::read(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))
        };
        let sums = String::from_utf8_lossy(&read("SHA256SUMS")?).into_owned();
        let wanted: HashMap<&str, &str> = sums.lines().filter_map(|line| line.split_once("  ")).map(|(digest, name)| (name.trim(), digest)).collect();
        let checked = |name: &str| -> Result<Vec<u8>, Failure> {
            let bytes = read(name)?;
            if wanted.get(name).is_none_or(|digest| *digest != hex(&sha256(&bytes))) {
                return Err(Failure::new(exit::REFUSED, "php-browser", format!("{} is not the file that SHA256SUMS names: get the runtime again", dir.join(name).display())));
            }
            Ok(bytes)
        };
        let mut files = Vec::with_capacity(KIT_FILES.len());
        for name in KIT_FILES {
            files.push((name, checked(name)?));
        }
        let wasm_br = if wanted.contains_key("php.wasm.br") { Some(checked("php.wasm.br")?) } else { None };
        Ok(Kit { files, wasm_br })
    }

    /// Reads the runtime from the one file of a release. Whoever calls this has compared `bytes` with the SHA-256 of the signed manifest.
    ///
    /// # Errors
    ///
    /// A failure (78) for bytes that are no such file, or that lack a part of the runtime.
    pub fn unpack(bytes: &[u8]) -> Result<Kit, Failure> {
        let bad = |why: &str| Failure::config("php-browser", format!("the PHP runtime for browsers cannot be read: {why}"));
        if bytes.len() as u64 > KIT_MAX_BYTES {
            return Err(bad("it is larger than the runtime can be"));
        }
        let end = bytes.windows(2).take(PACK_HEAD_MAX).position(|two| two == b"\n\n").ok_or_else(|| bad("its list has no end"))?;
        let head = std::str::from_utf8(&bytes[..end]).map_err(|_| bad("its list is not text"))?;
        let mut lines = head.lines();
        if lines.next() != Some(PACK_HEAD) {
            return Err(bad("it is of another version"));
        }
        let mut rest = &bytes[end + 2..];
        let mut parts: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
        for line in lines {
            let (name, size) = line.strip_prefix("file ").and_then(|line| line.split_once(' ')).ok_or_else(|| bad("a line of its list names no file"))?;
            let size = size.parse::<usize>().ok().filter(|size| *size <= rest.len()).ok_or_else(|| bad(&format!("{name} is not whole")))?;
            let (part, after) = rest.split_at(size);
            rest = after;
            if parts.insert(name, part.to_vec()).is_some() {
                return Err(bad(&format!("{name} is there twice")));
            }
        }
        if !rest.is_empty() {
            return Err(bad("there is more in it than its list says"));
        }
        let mut files = Vec::with_capacity(KIT_FILES.len());
        for name in KIT_FILES {
            files.push((name, parts.remove(name).ok_or_else(|| bad(&format!("{name} is missing")))?));
        }
        Ok(Kit { files, wasm_br: parts.remove("php.wasm.br") })
    }

    fn add_to(&self, out: &mut Vec<Extra>) -> azlin_sdt::Result<()> {
        let mut files: Vec<(&str, &[u8])> = self.files.iter().map(|(name, bytes)| (*name, bytes.as_slice())).collect();
        files.push(("host.js", HOST.as_bytes()));
        let digests: Vec<u8> = files.iter().flat_map(|(_, bytes)| sha256(bytes)).collect();
        let name = short(&sha256(&digests));
        for (file, bytes) in files {
            let br = match &self.wasm_br {
                Some(br) if file == "php.wasm" => br.clone(),
                _ => brotli_bytes(bytes)?,
            };
            out.push(Extra { path: format!("/_azl/rt/{name}/{file}"), bytes: bytes.to_vec(), br: Some(br) });
        }
        Ok(())
    }
}

fn short(digest: &[u8]) -> String {
    let mut name = hex(digest);
    name.truncate(NAME_DIGITS);
    name
}

/// What goes out beside the code of a site.
#[derive(Clone, Debug)]
pub struct Parts {
    pub kit: Kit,
    /// What the approved statements of the site show, one line each.
    pub statements: Vec<String>,
}

/// The answer to the question for [`Parts`].
#[derive(Clone, Debug)]
pub enum Answer {
    /// Here they are.
    Parts(Box<Parts>),
    /// There are none, and why: the PHP of the site runs on the server.
    Stays(&'static str),
}

/// Where the [`Parts`] come from. Fetching them can fail, so it is asked only after it is clear that the pages of the site can run in a browser.
pub trait PartsSource: std::fmt::Debug {
    /// # Errors
    ///
    /// A runtime that cannot be had, and approved statements that nobody may see.
    fn parts(&self) -> azlin_sdt::Result<Answer>;
}

/// Puts the runtime and the code of a site into its package.
#[derive(Clone, Copy, Debug)]
pub struct BrowserPhp<'a> {
    pub source: &'a dyn PartsSource,
    /// What the scan finds and is public by design (`--secret-ok`). `allow` of the site file is another thing: it says that a file may be in the
    /// package, and the package is on the server.
    pub public: &'a [String],
    /// Whether every approved statement says which rows it gives ([`crate::sqlgate::gives`]). Then a CMS goes out as well (see the head of this
    /// module).
    pub reads_have_rules: bool,
    /// `--public-code`: what the person said to the list of the scripts ([`agreement_to`]).
    pub agreed: Option<&'a str>,
}

impl ForBrowser for BrowserPhp<'_> {
    fn add(&self, meta: &SiteMeta, files: &[Walked], sizes: &BTreeMap<String, u64>, limits: &SdtLimits) -> azlin_sdt::Result<Added> {
        let Some(run) = &meta.run else { return Ok(Added::default()) };
        let site = Code::new(meta, run, files, sizes, limits);
        let stays = |why: &str| Added { files: Vec::new(), warnings: vec![format!("the PHP of this site runs on the server: {why}")], prepend: None };
        if let Some(why) = site.not_for_a_browser() {
            return Ok(stays(why));
        }
        if let Some(name) = site.settings_table().filter(|_| !self.reads_have_rules) {
            return Ok(stays(&format!("every page of {name} reads all its settings from the database, the passwords and keys of its plugins too, and a visitor could read what the PHP in the browser reads. Say first what everybody may read: azproxy relay add --reads FILE")));
        }
        let parts = match self.source.parts()? {
            Answer::Parts(parts) => parts,
            Answer::Stays(why) => return Ok(stays(why)),
        };
        let mut added = Added::default();
        site.pack(self, &parts.statements, &mut added)?;
        parts.kit.add_to(&mut added.files)?;
        let old = site.settings().into_iter().find(|(name, _)| name == "auto_prepend_file").map(|(_, value)| value);
        added.files.push(Extra { path: "/_azl/prepend.php".to_string(), bytes: sdtwrite::prepend_php(START_TAG, "/_azl/start.js", old.as_deref()).into_bytes(), br: None });
        added.prepend = Some(format!("{}/_azl/prepend.php", site.root));
        Ok(added)
    }
}

/// Files of WordPress that its front pages load through an autoloader or by a name that is made at run time, so no `require` names them. Taken from
/// what WordPress 7.2 loads for a front page, an article and a search. One that is not there is passed over.
static WORDPRESS_USES: [&str; 26] = [
    "wp-admin/includes/plugin.php",
    "wp-admin/includes/class-wp-site-health.php",
    "wp-includes/template-canvas.php",
    "wp-includes/assets/icon-library-manifest.php",
    "wp-includes/assets/script-loader-packages.php",
    "wp-includes/assets/script-modules-packages.php",
    "wp-includes/build/routes/registry.php",
    "wp-includes/build/pages/font-library/page.php",
    "wp-includes/build/pages/font-library/page-wp-admin.php",
    "wp-includes/build/pages/options-connectors/page.php",
    "wp-includes/build/pages/options-connectors/page-wp-admin.php",
    "wp-includes/Requests/src/Requests.php",
    "wp-includes/Requests/src/Utility/InputValidator.php",
    "wp-includes/Requests/src/Hooks.php",
    "wp-includes/Requests/src/HookManager.php",
    "wp-includes/php-ai-client/third-party/Psr/Http/Client/ClientInterface.php",
    "wp-includes/php-ai-client/third-party/Psr/SimpleCache/CacheInterface.php",
    "wp-includes/php-ai-client/third-party/Psr/EventDispatcher/EventDispatcherInterface.php",
    "wp-includes/php-ai-client/third-party/Http/Discovery/Strategy/DiscoveryStrategy.php",
    "wp-includes/php-ai-client/third-party/Http/Discovery/Psr18ClientDiscovery.php",
    "wp-includes/php-ai-client/third-party/Http/Discovery/ClassDiscovery.php",
    "wp-includes/php-ai-client/src/AiClient.php",
    "wp-includes/php-ai-client/src/Providers/ProviderRegistry.php",
    "wp-includes/php-ai-client/src/Providers/Http/Abstracts/AbstractClientDiscoveryStrategy.php",
    "wp-includes/php-ai-client/src/Providers/Http/Contracts/ClientWithOptionsInterface.php",
    "wp-includes/php-ai-client/src/Providers/Http/Contracts/WithHttpTransporterInterface.php",
];
/// The scripts at the top of WordPress on the way to a page. They are the same in every WordPress.
static WORDPRESS_FRONT: [&str; 4] = ["index.php", "wp-blog-header.php", "wp-load.php", "wp-settings.php"];
/// The files that WordPress takes in the place of its own when they are there. They speak to a cache or a database of the server.
static WORDPRESS_DROP_INS: [&str; 3] = ["wp-content/object-cache.php", "wp-content/advanced-cache.php", "wp-content/sunrise.php"];
/// The constants of a `wp-config.php` that may go to a browser. None of them is a secret, and none names a place on the server.
static WORDPRESS_CONSTANTS: [&str; 24] = [
    "WP_HOME", "WP_SITEURL", "WP_CONTENT_URL", "WP_PLUGIN_URL", "WP_DEFAULT_THEME", "WP_ENVIRONMENT_TYPE", "WPLANG", "DB_CHARSET", "DB_COLLATE", "CUSTOM_USER_TABLE", "CUSTOM_USER_META_TABLE", "WP_ALLOW_MULTISITE",
    "MULTISITE", "SUBDOMAIN_INSTALL", "DOMAIN_CURRENT_SITE", "PATH_CURRENT_SITE", "SITE_ID_CURRENT_SITE", "BLOG_ID_CURRENT_SITE", "WP_POST_REVISIONS", "MEDIA_TRASH", "EMPTY_TRASH_DAYS", "WP_MEMORY_LIMIT", "AUTOSAVE_INTERVAL",
    "CONCATENATE_SCRIPTS",
];
/// The settings of PHP that go to a browser. A setting may hold a password (`mysqli.default_pw`, the place of the sessions) or name a place on the
/// server, so what is not here stays there. A name that ends in `.` or `_` stands for all that begin with it.
static BROWSER_SETTINGS: [&str; 24] = [
    "arg_separator.", "assert.", "date.timezone", "default_charset", "default_socket_timeout", "error_reporting", "include_path", "max_execution_time", "max_input_nesting_level", "max_input_time", "max_input_vars", "mbstring.",
    "memory_limit", "output_buffering", "pcre.", "post_max_size", "precision", "request_order", "serialize_precision", "session.cookie_", "session.name", "short_open_tag", "upload_max_filesize", "variables_order",
];
/// Functions that PHP in the browser does not have, by the extension.
static NOT_THERE: [(&str, &str); 14] = [
    ("curl_init", "curl"), ("curl_exec", "curl"), ("imagecreatetruecolor", "gd"), ("imagecreatefromjpeg", "gd"), ("imagecreatefromstring", "gd"), ("numfmt_create", "intl"), ("collator_create", "intl"), ("openssl_encrypt", "openssl"),
    ("openssl_sign", "openssl"), ("proc_open", "programs"), ("shell_exec", "programs"), ("ftp_connect", "ftp"), ("imap_open", "imap"), ("ldap_connect", "ldap"),
];

fn has_ending(path: &str, endings: &[&str]) -> bool {
    path.rsplit('/').next().and_then(|name| name.rsplit_once('.')).is_some_and(|(_, extension)| endings.iter().any(|known| extension.eq_ignore_ascii_case(known)))
}

/// The endings of templates and translations.
static TEMPLATES: [&str; 6] = ["mo", "tpl", "twig", "latte", "mustache", "xsd"];
/// The endings of texts that may be data.
static DATA: [&str; 8] = ["json", "html", "htm", "xml", "yml", "yaml", "neon", "dat"];

/// Whether PHP reads a file of this name: a script, or a text that a script opens.
fn is_code(path: &str) -> bool {
    azrun::words::runs_as_code(path) || has_ending(path, &TEMPLATES) || has_ending(path, &DATA)
}

/// The code of a site, by its paths below the folder that the app sees.
struct Code<'a> {
    meta: &'a SiteMeta,
    run: &'a Run,
    limits: &'a SdtLimits,
    /// The folder of the app's files as the app sees it (`/app`).
    root: &'a str,
    /// The served folder below it: `` or `public/`.
    docroot: String,
    /// Whether the command names the served folder, and that is one of the package.
    served_known: bool,
    files: BTreeMap<&'a str, &'a Walked>,
    /// The bytes of the files that go into the package with other bytes, by the path in the site (`/style.css`).
    sizes: &'a BTreeMap<String, u64>,
    wordpress: bool,
}

/// One file of the archive.
enum Item {
    Here(Vec<u8>),
    /// Only its name and its size: the page asks for the bytes when it wants them.
    Named(u64),
}

/// What is known of the secrets of a site.
#[derive(Default)]
struct Found {
    /// The files that stay on the server, with the first line that says why, and why.
    out: BTreeMap<String, (usize, String)>,
    values: Values,
}

/// The folder of the app's files as the app sees it (`/app`).
fn tree_root(run: &Run) -> &str {
    run.mounts.iter().find(|mount| mount.source == MountSource::Tree).map_or("/app", |mount| mount.guest.trim_end_matches('/'))
}

/// The served folder below it, `` or `public/`, when the command names one of the package.
pub(super) fn served_folder(run: &Run) -> Option<String> {
    // A path that does not begin with `/` starts in the folder that the program starts in.
    let served = after(&run.command, "-t").map(|dir| if dir.starts_with('/') { tidy(dir) } else { tidy(&format!("{}/{dir}", run.workdir)) })?;
    let inside = served.trim_end_matches('/').strip_prefix(tree_root(run)).filter(|rest| rest.is_empty() || rest.starts_with('/'))?.trim_matches('/');
    Some(if inside.is_empty() { String::new() } else { format!("{inside}/") })
}

impl<'a> Code<'a> {
    fn new(meta: &'a SiteMeta, run: &'a Run, files: &'a [Walked], sizes: &'a BTreeMap<String, u64>, limits: &'a SdtLimits) -> Code<'a> {
        let served = served_folder(run);
        let (served_known, docroot) = (served.is_some(), served.unwrap_or_default());
        let files: BTreeMap<&str, &Walked> = files.iter().map(|file| (file.path.trim_start_matches('/'), file)).collect();
        let wordpress = files.contains_key(format!("{docroot}wp-includes/version.php").as_str());
        Code { meta, run, limits, root: tree_root(run), docroot, served_known, files, sizes, wordpress }
    }

    /// `path` of WordPress, or of the served folder, as a path of the archive.
    fn served(&self, path: &str) -> String {
        format!("{}{path}", self.docroot)
    }

    fn has(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// Why no page of this site can run in a browser.
    fn not_for_a_browser(&self) -> Option<&'static str> {
        // Their code is for the server alone, and it lies in the same scripts as the pages.
        if !self.meta.web.functions.is_empty() {
            return Some("it has server functions, and the half of its code that is for a browser is not packaged yet");
        }
        // Without it nobody can say which scripts are pages and which lie above them.
        if !self.served_known {
            return Some("run.command does not name the folder that it serves: write -t with a folder of the site, for example \"-t\", \"/app/public\"");
        }
        if self.wordpress && self.has(&self.served("wp-content/db.php")) {
            return Some("wp-content/db.php reaches a database that is a file on the server. With a MySQL or MariaDB database and relay in azproxy.json they run in the browser");
        }
        if self.wordpress && self.meta.relay.is_none() {
            return Some("a browser reaches the database over the relay, and azproxy.json has none");
        }
        None
    }

    /// The name of the CMS that this site is, when it is one that keeps its settings in one table and reads that whole.
    fn settings_table(&self) -> Option<&'static str> {
        // The marks lie in the served folder, in one below it (`blog/`) or in one of a composer project (`web/wp/`): any of them counts.
        if self.files.keys().any(|path| *path == "wp-includes/version.php" || path.ends_with("/wp-includes/version.php")) {
            return Some("WordPress");
        }
        let is = |marks: &[&str]| {
            let first = marks.first()?;
            self.files.keys().filter_map(|path| path.strip_suffix(*first)).find(|folder| (folder.is_empty() || folder.ends_with('/')) && marks.iter().all(|mark| self.has(&format!("{folder}{mark}"))))
        };
        // What Drupal 5, 6 and 7 have in common: which of them it is does not matter here.
        [(&OLD_DRUPAL[..], "Drupal"), (DRUPAL.marks, "Drupal"), (JOOMLA.marks, "Joomla"), (PHPBB.marks, "phpBB")].into_iter().find(|(marks, _)| is(marks).is_some()).map(|(_, name)| name)
    }

    fn read(&self, path: &str) -> azlin_sdt::Result<Vec<u8>> {
        self.files.get(path).map_or_else(|| Err(SdtError::input("sdt-pack-file", format!("{path} is not in the folder"))), |file| file.content(self.limits).read())
    }

    /// Whether a file is nothing for a browser, whatever is in it. One that is too large to be looked at stays too.
    fn stays(&self, path: &str) -> bool {
        let inside = path.strip_prefix(self.docroot.as_str()).unwrap_or(path);
        self.files.get(path).is_some_and(|file| file.len > MOST_FILE) && !self.is_public(path)
            || path.split('/').any(|part| part.starts_with('.') || part == "node_modules")
            || self.wordpress && ((inside.starts_with("wp-admin/") && !inside.starts_with("wp-admin/includes/")) || WORDPRESS_DROP_INS.contains(&inside))
    }

    /// The address of a file of the served folder, unless the site closes it.
    fn address(&self, path: &str) -> Option<String> {
        let address = format!("/{}", path.strip_prefix(self.docroot.as_str())?);
        let closed = self.meta.routes.deny.iter().chain(&self.meta.routes.preview_only).any(|pattern| azlin_sdt::pattern::Pattern::parse(pattern).is_ok_and(|pattern| pattern.matches(&address).is_some()));
        (!closed).then_some(address)
    }

    /// Whether a visitor gets the file at its own address.
    fn is_public(&self, path: &str) -> bool {
        !azrun::words::runs_as_code(path) && self.address(path).is_some_and(|address| self.meta.routes.statics.iter().any(|route| route.from == Source::Tree && address.starts_with(&route.prefix)))
    }

    /// Whether a file belongs to code that others wrote and that a page may load at any time, by an autoloader or by a name of the database.
    fn is_library(&self, path: &str) -> bool {
        let inside = path.strip_prefix(self.docroot.as_str()).unwrap_or(path);
        if self.wordpress {
            return ["wp-includes/", "wp-admin/includes/", "wp-content/themes/", "wp-content/plugins/", "wp-content/mu-plugins/", "wp-content/languages/"].iter().any(|folder| inside.starts_with(folder));
        }
        path.starts_with("vendor/") || path.contains("/vendor/")
    }

    /// Whether a file may go out when a page reaches it. A text beside the code may be the data of the site: it goes only when it is a template, part
    /// of a library, or public anyway.
    fn may_go(&self, path: &str) -> bool {
        azrun::words::runs_as_code(path) || has_ending(path, &TEMPLATES) || self.is_library(path) || self.is_public(path)
    }

    /// The settings of PHP: the file that the command names with `-c`, then its `-d` words.
    fn settings(&self) -> Vec<(String, String)> {
        let command = &self.run.command;
        let text = after(command, "-c").and_then(|path| path.strip_prefix(self.root)).and_then(|path| self.read(path.trim_start_matches('/')).ok()).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        let words = command.windows(2).filter(|pair| pair[0] == "-d").map(|pair| pair[1].as_str());
        let lines = text.lines().map(str::trim).filter(|line| !line.starts_with([';', '#', '[']));
        lines.chain(words).filter_map(|line| line.split_once('=')).map(|(name, value)| (name.trim().to_string(), value.split(" ;").next().unwrap_or("").trim().trim_matches('"').to_string())).filter(|(name, _)| !name.is_empty()).collect()
    }

    /// The secrets in the code. What the program itself has under a name like `password` is no secret of this site, as in [`super::prepare`].
    fn scan(&self, paths: &[&str], public: &[String]) -> azlin_sdt::Result<Found> {
        let mut found = Found::default();
        for path in paths {
            let inside = path.strip_prefix(self.docroot.as_str()).unwrap_or(path);
            let stock = if self.wordpress { inside.starts_with("wp-includes/") || inside.starts_with("wp-admin/") } else { self.is_library(path) };
            // What the site itself wrote is looked at with more doubt: here a miss publishes the file.
            let own = !stock && !self.is_library(path) && !is_own(path) && !(self.wordpress && WORDPRESS_FRONT.contains(&inside));
            let mut values = Values::default();
            let bytes = self.read(path)?;
            let findings = secrets::scan_bytes(path, &bytes, ScanLimits::default(), Some(&mut values));
            let live = findings.iter().find(|finding| (finding.class == Class::Live || own && finding.class == Class::Listed) && !(stock && secrets::BY_NAME.contains(&finding.kind)) && !finding.acked(public));
            if let Some(finding) = live {
                found.out.insert((*path).to_string(), (finding.line, format!("holds a {}", finding.kind)));
                found.values.append(values);
                continue;
            }
            let doubts = if own && azrun::words::runs_as_code(path) { doubts(path, &bytes) } else { Vec::new() };
            if let Some((line, why)) = doubts.into_iter().find(|(line, _)| !public.iter().any(|ack| ack == path || *ack == format!("{path}:{line}"))) {
                found.out.insert((*path).to_string(), (line, why.to_string()));
            }
        }
        Ok(found)
    }

    /// The scripts from which the pages of the site start.
    fn starts(&self) -> azlin_sdt::Result<Vec<String>> {
        let mut starts: Vec<String> = self.settings().into_iter().filter(|(name, _)| name == "auto_prepend_file").map(|(_, value)| value).chain(self.router()).filter_map(|path| path.strip_prefix(self.root).map(|path| path.trim_start_matches('/').to_string())).collect();
        if !self.wordpress {
            let plans = PagePlans::new(&self.meta.web);
            // A page is a script at the top, the index of a folder, or one that an entry of `pages` takes. Every other script goes out only when a page
            // reaches it.
            let is_page = |path: &str| {
                azrun::words::runs_as_code(path) && !self.is_library(path) && !is_own(path)
                    && self.address(path).is_some_and(|address| plans.of(&address).runs == Runs::Browser && (!address[1..].contains('/') || address.ends_with("/index.php") || plans.route_of(&address).is_some()))
            };
            starts.extend(self.files.keys().filter(|path| is_page(path)).map(|path| (*path).to_string()));
            starts.extend(self.files.keys().filter(|path| path.starts_with("vendor/composer/") && path.ends_with(".php")).map(|path| (*path).to_string()));
            return Ok(starts);
        }
        starts.extend(["index.php", "wp-config.php", "wp-settings.php"].map(|path| self.served(path)));
        starts.extend(WORDPRESS_USES.iter().map(|path| self.served(path)));
        let plugins = self.served("wp-content/plugins/");
        let must = self.served("wp-content/mu-plugins/");
        for path in self.files.keys().filter(|path| path.ends_with(".php")) {
            if path.strip_prefix(&must).is_some_and(|name| !name.contains('/')) {
                starts.push((*path).to_string());
            } else if path.strip_prefix(&plugins).is_some_and(|name| name.matches('/').count() < 2) {
                let text = self.read(path)?;
                if text[..text.len().min(8192)].windows(12).any(|window| window == b"Plugin Name:") {
                    starts.push((*path).to_string());
                }
            }
        }
        let blocks = self.served("wp-includes/blocks/");
        starts.extend(self.files.keys().filter(|path| path.starts_with(&blocks) && path.ends_with("/style.min.css")).map(|path| (*path).to_string()));
        starts.extend(self.theme_files()?);
        Ok(starts)
    }

    /// The files of the themes that are likely to be shown: the ones that did not come with WordPress and the themes they build on; without any,
    /// the one that WordPress starts with. The database knows the theme, and the packager does not ask it: another theme works, file by file.
    fn theme_files(&self) -> azlin_sdt::Result<Vec<String>> {
        let folder = self.served("wp-content/themes/");
        let names: BTreeSet<&str> = self.files.keys().filter_map(|path| path.strip_prefix(&folder)?.split_once('/')).map(|(name, _)| name).collect();
        let usual = self.read(&self.served("wp-includes/default-constants.php")).ok().and_then(|text| constants(&text).0.into_iter().find(|(name, _)| name == "WP_DEFAULT_THEME")).map(|(_, value)| value.trim_matches('\'').to_string()).unwrap_or_default();
        let mut shown: BTreeSet<String> = names.iter().filter(|name| !name.starts_with("twenty") && **name != usual).map(|name| (*name).to_string()).collect();
        for name in shown.clone() {
            let text = self.read(&format!("{folder}{name}/style.css")).unwrap_or_default();
            let text = String::from_utf8_lossy(&text[..text.len().min(8192)]).into_owned();
            shown.extend(text.lines().filter_map(|line| line.trim_start_matches([' ', '*', '\t']).strip_prefix("Template:")).map(|parent| parent.trim().to_string()));
        }
        if shown.is_empty() {
            shown.insert(usual);
        }
        let wanted = |inside: &str| !inside.starts_with("assets/") && !inside.starts_with("styles/") && inside != "package-lock.json" && inside != "package.json" && is_code(inside);
        Ok(self.files.keys().filter(|path| path.strip_prefix(&folder).and_then(|rest| rest.split_once('/')).is_some_and(|(name, inside)| shown.contains(name) && wanted(inside))).map(|path| (*path).to_string()).collect())
    }

    /// The router of the command: the script after the served folder.
    fn router(&self) -> Option<String> {
        let command = &self.run.command;
        let at = command.iter().position(|word| word == "-t")?;
        command.get(at + 2).filter(|word| word.ends_with(".php")).cloned()
    }

    /// The files that the includes of `path` name. A name that is made at run time gives the files of the folder that it begins with.
    fn included(&self, path: &str, source: &[u8]) -> Vec<String> {
        let lexed = phpscan::lex(source, true);
        let tokens = &lexed.tokens;
        let mut places: Vec<String> = Vec::new();
        let mut dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        loop {
            places.push(if dir.is_empty() { String::new() } else { format!("{dir}/") });
            if dir.is_empty() {
                break;
            }
            dir = dir.rsplit_once('/').map_or("", |(dir, _)| dir);
        }
        places.push(self.docroot.clone());
        if self.wordpress {
            places.extend(["wp-includes/", "wp-includes/blocks/"].map(|place| self.served(place)));
        }
        let mut out = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            let Tok::Ident(word) = &token.tok else { continue };
            if !["include", "include_once", "require", "require_once"].iter().any(|known| word.eq_ignore_ascii_case(known)) {
                continue;
            }
            let end = (at + 1..tokens.len().min(at + 64)).find(|&index| matches!(tokens[index].tok, Tok::Op(";") | Tok::Close)).unwrap_or_else(|| tokens.len().min(at + 64));
            let texts: Vec<&str> = tokens[at + 1..end].iter().filter_map(|token| if let Tok::Str(Some(text)) = &token.tok { Some(text.as_str()) } else { None }).collect();
            let Some(last) = texts.last() else { continue };
            let whole = texts.concat();
            let hit = [whole.as_str(), last].iter().filter(|name| azrun::words::runs_as_code(name)).find_map(|name| places.iter().map(|place| tidy(&format!("{place}{}", name.trim_start_matches('/')))).find(|path| self.has(path)));
            if let Some(hit) = hit {
                out.push(hit);
                continue;
            }
            for folder in texts.iter().filter(|text| text.ends_with('/') && text.len() > 1) {
                let inside = places.iter().map(|place| tidy(&format!("{place}{}", folder.trim_start_matches('/')))).find(|dir| self.files.range(dir.as_str()..).next().is_some_and(|(path, _)| path.starts_with(dir.as_str())));
                if let Some(dir) = inside.filter(|dir| dir.len() > 1) {
                    out.extend(self.files.range(dir.as_str()..).take_while(|(path, _)| path.starts_with(dir.as_str())).filter(|(path, _)| !path[dir.len()..].contains('/') && azrun::words::runs_as_code(path)).take(64).map(|(path, _)| (*path).to_string()));
                }
            }
        }
        out
    }

    /// The files that pages use, in the order in which they are found from the first script.
    fn used(&self, gone: &dyn Fn(&str) -> bool) -> azlin_sdt::Result<Vec<String>> {
        let admin = self.served("wp-admin/");
        let mut order = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut waiting: VecDeque<(String, bool)> = self.starts()?.into_iter().map(|path| (path, true)).collect();
        while let Some((path, named)) = waiting.pop_front() {
            if gone(&path) || !self.has(&path) || !self.may_go(&path) || (self.wordpress && !named && path.starts_with(&admin)) || !seen.insert(path.clone()) {
                continue;
            }
            if azrun::words::runs_as_code(&path) {
                waiting.extend(self.included(&path, &self.read(&path)?).into_iter().map(|path| (path, false)));
            }
            order.push(path);
        }
        Ok(order)
    }

    /// The archive, what lies beside it, and the sentences for the person.
    fn pack(&self, asked: &BrowserPhp<'_>, statements: &[String], added: &mut Added) -> azlin_sdt::Result<()> {
        let config = self.served("wp-config.php");
        let code: Vec<&str> = self.files.iter().filter(|(path, file)| is_code(path) && self.may_go(path) && file.len <= MOST_FILE && !self.stays(path)).map(|(path, _)| *path).collect();
        let mut found = self.scan(&code, asked.public)?;
        let mut items: BTreeMap<String, Item> = BTreeMap::new();
        let mut written: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        if self.wordpress && self.has(&config) {
            // Always, and not only when the scan finds a secret in it: a short password looks like a word.
            found.out.remove(&config);
            let (text, left) = config_for_browser(&self.read(&config)?);
            added.warnings.push(format!("the browser gets a {config} that is written new{}", if left.is_empty() { String::new() } else { format!(", without {}", left.join(", ")) }));
            written.insert(config.clone(), text.into_bytes());
        }
        for (path, (line, why)) in &found.out {
            added.warnings.push(format!("{path}:{line} {why}: the file stays on the server, and a page that needs it is made there (--secret-ok {path} when everybody may read it)"));
        }
        let gone = |path: &str| found.out.contains_key(path) || self.stays(path);
        let used = self.used(&gone)?;
        let here: HashSet<&str> = used.iter().map(String::as_str).collect();
        // Beside what the pages reach: the libraries, and the templates, whose names are made at run time.
        let later: Vec<&str> = code.iter().copied().filter(|path| !here.contains(path) && !gone(path) && (self.is_library(path) || !azrun::words::runs_as_code(path) && !self.wordpress)).collect();
        let total: u64 = here.iter().chain(&later).filter_map(|path| self.files.get(path)).map(|file| file.len).sum();
        let all = !self.wordpress && total <= ALL_HERE;
        let staying = |wanted: &dyn Fn(&str) -> bool| self.files.keys().copied().filter(|path| wanted(path) && !here.contains(path) && !later.contains(path) && !found.out.contains_key(*path) && !self.stays(path) && !is_own(path)).collect::<Vec<_>>();
        for (list, what) in [(staying(&|path| azrun::words::runs_as_code(path)), "scripts are reached by no page that runs in the browser"), (staying(&|path| has_ending(path, &DATA)), "files may be data of the site")] {
            if !list.is_empty() {
                added.warnings.push(format!("{} {what}, so they stay on the server: {}{}", list.len(), list.iter().take(8).copied().collect::<Vec<_>>().join(", "), if list.len() > 8 { ", ..." } else { "" }));
            }
        }
        let mut size = 0usize;
        for path in used.iter().map(String::as_str).chain(later.iter().copied()) {
            let bytes = match written.get(path) {
                Some(bytes) => bytes.clone(),
                None => self.read(path)?,
            };
            let item = if (all || here.contains(path)) && size + bytes.len() <= MOST_HERE {
                size += bytes.len();
                Item::Here(bytes)
            } else {
                Item::Named(bytes.len() as u64)
            };
            items.insert(path.to_string(), item);
        }
        for (path, file) in self.files.iter().filter(|(path, _)| !is_code(path) && !self.stays(path) && self.is_public(path)) {
            items.entry((*path).to_string()).or_insert(Item::Named(self.sizes.get(&file.path).copied().unwrap_or(file.len)));
        }
        items.insert(".azl/prelude.php".to_string(), Item::Here(self.prelude().into_bytes()));
        items.insert(".azl/site.json".to_string(), Item::Here(self.site_json(&used).into_bytes()));
        // No value of a secret goes out, also not in a file where the scan finds nothing.
        let every = |_: &str| true;
        let values: Vec<&[u8]> = found.values.lines(&every).filter(|value| value.len() >= VALUE_LEAST).collect();
        let mut apart: Vec<(String, Vec<u8>)> = Vec::new();
        for (path, item) in &items {
            let bytes = match item {
                Item::Here(bytes) => bytes.clone(),
                Item::Named(_) if is_code(path) && !self.is_public(path) => written.get(path).map_or_else(|| self.read(path), |bytes| Ok(bytes.clone()))?,
                Item::Named(_) => continue,
            };
            if values.iter().any(|value| azlin_sdt::browser_check::holds(&bytes, value)) {
                return Err(SdtError::input("sdt-pack-secret", format!("{path} holds the value of a secret of this site, and every visitor can read the PHP that runs in a browser: take it out, or write \"runs\": \"server\" under site.php")));
            }
            if matches!(item, Item::Named(_)) {
                apart.push((path.clone(), bytes));
            }
        }
        found.values = Values::default();
        // The scan knows the usual forms of a secret and no others, so the person reads the names of what goes out, before it does.
        let code_of_site = |path: &str| (azrun::words::runs_as_code(path) || !self.is_public(path)) && !path.starts_with(".azl/") && !self.is_library(path);
        let own: Vec<&str> = items.keys().map(String::as_str).filter(|path| code_of_site(path)).collect();
        let libraries = items.keys().filter(|path| self.is_library(path) && azrun::words::runs_as_code(path)).count();
        let shown = format!(
            "every visitor can read these {} files of the code: {}{}{}",
            own.len(),
            own.join(", "),
            if libraries == 0 { String::new() } else { format!(", and {libraries} scripts of libraries") },
            if statements.is_empty() { String::new() } else { format!(". What the approved statements give, every visitor can read too: {}", statements.join("; ")) }
        );
        let word = agreement_to(&own, statements);
        if asked.agreed != Some(word.as_str()) {
            return Err(SdtError::input(
                "sdt-pack-public-code",
                format!("{shown}. Look into each of them for passwords, keys and what else is not for everybody. Nothing was packaged. If everybody may read all of it, say so: --public-code {word}"),
            ));
        }
        added.warnings.push(shown);
        let archive = archive(&items);
        let mut named = archive.clone();
        for (path, bytes) in &apart {
            named.extend_from_slice(path.as_bytes());
            named.extend_from_slice(&sha256(bytes));
        }
        let name = short(&sha256(&named));
        added.warnings.extend(self.missing_functions(items.keys().map(String::as_str).filter(|path| self.has(path)))?);
        added.files.extend(apart.into_iter().map(|(path, bytes)| Extra { path: format!("/_azl/app/{name}/{path}"), bytes, br: None }));
        added.files.push(Extra { path: format!("/_azl/app/{name}.pak"), br: Some(brotli_bytes(&archive)?), bytes: archive });
        Ok(())
    }

    /// What `host.js` reads first: where the pages are and with which settings PHP starts.
    fn site_json(&self, used: &[String]) -> String {
        let public = &self.meta.web.php.as_ref().map_or(&[][..], |php| &php.env[..]);
        let (secret, plain): (Vec<_>, Vec<_>) = self.run.env.iter().filter(|(name, _)| public.contains(name)).partition(|(_, value)| value.contains("${secret:"));
        let ini: BTreeMap<String, String> = self.settings().into_iter().filter(|(name, _)| goes_to_a_browser(name)).collect();
        let writable: Vec<&str> = self.run.mounts.iter().filter(|mount| mount.source != MountSource::Tree).map(|mount| mount.guest.as_str()).collect();
        json!({
            "root": self.root,
            "docroot": format!("{}/{}", self.root, self.docroot).trim_end_matches('/'),
            "router": self.router(),
            "env": plain.into_iter().map(|(name, value)| (name.clone(), json!(value))).collect::<serde_json::Map<_, _>>(),
            "secrets": secret.into_iter().map(|(name, _)| name).collect::<Vec<_>>(),
            "ini": ini,
            "writable": writable,
            "compile": used.iter().filter(|path| azrun::words::runs_as_code(path)).take(MOST_COMPILED).map(|path| format!("{}/{path}", self.root)).collect::<Vec<_>>(),
        })
        .to_string()
    }

    /// What runs before each script in the browser. WordPress writes tokens into some forms; one that a browser makes is good for nothing, so a
    /// page that has one says that it needs the server. The jobs of the site run on the server and are held back, so WordPress would plan them all
    /// again in each page: it is told that they are planned.
    fn prelude(&self) -> String {
        let old = self.settings().into_iter().find(|(name, _)| name == "auto_prepend_file").map_or_else(String::new, |(_, path)| format!("require {};\n", php_string(&path)));
        let tokens = if self.wordpress {
            "function wp_create_nonce($action = -1) {
    return 'azl_nonce0';
}
ob_start(static function (string $azHtml): string {
    if (strpos($azHtml, 'azl_nonce0') !== false && !headers_sent()) {
        header('Azl-Server: token');
    }
    return $azHtml;
});
$GLOBALS['wp_filter']['pre_schedule_event'][10][] = ['function' => static fn() => true, 'accepted_args' => 0];
"
        } else {
            ""
        };
        format!("<?php\n// Written by azproxy package: runs before each script of the site in the browser of a visitor.\n{tokens}{old}")
    }

    /// The plugins, or the site, that call what PHP in the browser does not have: one sentence for each.
    fn missing_functions<'p>(&self, paths: impl Iterator<Item = &'p str>) -> azlin_sdt::Result<Vec<String>> {
        let plugins = self.served("wp-content/plugins/");
        let themes = self.served("wp-content/themes/");
        let mut calls: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
        for path in paths.filter(|path| azrun::words::runs_as_code(path)) {
            let part = [&plugins, &themes].into_iter().find_map(|folder| Some(format!("{folder}{}", path.strip_prefix(folder.as_str())?.split_once('/')?.0)));
            let who = match part {
                Some(part) => part,
                None if self.is_library(path) => continue,
                None => path.to_string(),
            };
            let (functions, _) = phpscan::called(&phpscan::lex(&self.read(path)?, true));
            for (name, _) in functions {
                if let Some((_, extension)) = NOT_THERE.iter().find(|(known, _)| *known == name) {
                    calls.entry(who.clone()).or_default().insert(extension);
                }
            }
        }
        Ok(calls.into_iter().map(|(who, what)| format!("{who} uses {}, which PHP in a browser does not have: a page that gets there is made on the server", what.into_iter().collect::<Vec<_>>().join(" and "))).collect())
    }
}

/// What azproxy itself wrote for the server: the router, the check of the health, the backup. Only what the pages reach of it goes out.
fn is_own(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|name| name.starts_with("azrun-") || name == "azrun.ini")
}

/// What a person says to agree to the files `own` and to what `statements` show: eight digits that change with this list, and not with what is
/// written in a file.
fn agreement_to(own: &[&str], statements: &[String]) -> String {
    let mut digits = hex(&sha256(format!("{}\n\n{}", own.join("\n"), statements.join("\n")).as_bytes()));
    digits.truncate(8);
    digits
}

/// Why a script that the site itself wrote may hold a secret in a form that the scan does not know: the lines and the reasons. A wrong doubt keeps
/// a file on the server until the person names it; a wrong trust would give a password to everybody.
fn doubts(path: &str, source: &[u8]) -> Vec<(usize, &'static str)> {
    const BESIDE: &str = "has a value beside a name like that of a password or a key";
    let mut out = Vec::new();
    if secrets::names_settings(path) {
        out.push((1, "is a file of settings by its name"));
    }
    let lexed = phpscan::lex(source, true);
    let (functions, classes) = phpscan::called(&lexed);
    let opens = |name: &str| OPENS.contains(&name.to_ascii_lowercase().as_str());
    out.extend(functions.iter().chain(&classes).filter(|(name, _)| opens(name)).map(|(_, line)| (*line, "opens a database or an account")));
    out.extend(values_beside_names(&lexed.tokens, source).into_iter().map(|line| (line, BESIDE)));
    // The old password in a comment is a password as good as the new one.
    for (at, token) in lexed.tokens.iter().enumerate().filter(|(_, token)| token.tok != Tok::Close) {
        let mut start = token.end;
        let next = lexed.tokens.get(at + 1).map_or(source.len(), |next| next.start);
        for line in source.get(start..next).unwrap_or(&[]).split(|byte| *byte == b'\n') {
            let text = String::from_utf8_lossy(line);
            let text = text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '/' | '*' | '#'));
            if is_secret_name(text) || text.contains("pw") {
                let code = format!("<?php {text}").into_bytes();
                if !values_beside_names(&phpscan::lex(&code, true).tokens, &code).is_empty() {
                    out.push((source[..start].iter().filter(|byte| **byte == b'\n').count() + 1, BESIDE));
                }
            }
            start += line.len() + 1;
        }
    }
    out
}

/// Parts of a name that announce a secret, in the languages and spellings that programs use: `$dbpass`, `$CFG->dbpass`, `$passwort`, `'api_key'`.
static SECRET_PARTS: [&str; 13] = ["pass", "pwd", "kennwort", "geheim", "secret", "token", "api-key", "_key", "private", "salt", "credential", "dsn", "licen"];
/// Functions and classes that open a database, a directory, a mail or a file server.
static OPENS: [&str; 24] = [
    "mysqli_connect", "mysqli_real_connect", "mysql_connect", "mysql_pconnect", "pg_connect", "pg_pconnect", "oci_connect", "sqlsrv_connect", "odbc_connect", "ibase_connect", "ldap_bind", "imap_open", "ftp_login", "ssh2_auth_password",
    "curl_init", "stream_socket_client", "fsockopen", "pdo", "mysqli", "mongodb", "redis", "phpmailer", "swift_smtptransport", "soapclient",
];

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_PARTS.iter().any(|part| name.contains(part)) || name == "pw" || name.ends_with("pw") || name.starts_with("pw_") || name.len() > 3 && name.ends_with("key")
}

/// The lines where a written value stands beside a name that announces a secret, in the ways in which PHP says it.
fn values_beside_names(tokens: &[Token], source: &[u8]) -> Vec<usize> {
    let op = |at: usize, wanted: &str| matches!(tokens.get(at), Some(Token { tok: Tok::Op(op), .. }) if *op == wanted);
    let word = |at: usize, wanted: &str| matches!(tokens.get(at), Some(Token { tok: Tok::Ident(word), .. }) if word.eq_ignore_ascii_case(wanted));
    // A value that is written here: a text that is not a word of the program, one with a variable in it, a long number.
    let value = |at: usize| match tokens.get(at) {
        Some(Token { tok: Tok::Str(Some(text)), .. }) => !text.trim().is_empty() && !secrets::is_word_of_code("password", text.as_bytes(), false),
        Some(Token { tok: Tok::Str(None), .. }) => true,
        Some(number @ Token { tok: Tok::Num, .. }) => number.end - number.start >= 5,
        _ => false,
    };
    let text = |at: usize| matches!(tokens.get(at), Some(Token { tok: Tok::Str(text), .. }) if text.as_ref().is_none_or(|text| !text.is_empty()));
    let named = |at: usize| match tokens.get(at).map(|token| &token.tok) {
        Some(Tok::Var(name) | Tok::Ident(name) | Tok::Str(Some(name))) => name.len() <= 64 && is_secret_name(name),
        _ => false,
    };
    let mut lines = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let found = match &token.tok {
            // `$dbpass = 'x'`, `'password' => 'x'`, `$config['db']['pw'] = 'x'`, `const API_KEY = 'x'`, `$passwords = ['x']`.
            Tok::Op("=" | "=>" | ".=" | "==" | "===" | "!=" | "!==") if at > 0 => {
                let written = value(at + 1) || op(at + 1, "[") && value(at + 2) || word(at + 1, "array") && op(at + 2, "(") && value(at + 3);
                written && (named(at - 1) || op(at - 1, "]") && at > 1 && named(at - 2))
            }
            // `$pass = getenv('X') ?: 'x'` and `?? 'x'`.
            Tok::Op(sign @ ("?" | "??")) if *sign == "??" || source.get(token.end) == Some(&b':') => value(at + 1) && (at.saturating_sub(12)..at).rev().take_while(|back| !op(*back, ";")).any(named),
            // `define('SECRET', 'x')`, `env('DB_PASSWORD', 'x')`, `ini_set('mysqli.default_pw', 'x')`.
            Tok::Op(",") if at > 1 => value(at + 1) && op(at - 2, "(") && named(at - 1),
            // `password: 'x'` in a call.
            Tok::Ident(_) if value(at + 1) && named(at) => true,
            // `function password() { return 'x'; }`
            Tok::Ident(_) if value(at + 1) && word(at, "return") => (at.saturating_sub(12)..at).any(|back| word(back, "function") && named(back + 1)),
            // `$mail->setPassword('x')`
            Tok::Ident(_) if op(at + 1, "(") && value(at + 2) && op(at + 3, ")") && at > 0 && (op(at - 1, "->") || op(at - 1, "::")) && named(at) => true,
            // `new Database('host', 'user', 'x')`: three texts in a row are an address, a name and a password; at a sign-in two are enough.
            Tok::Ident(name) => {
                let lower = name.to_ascii_lowercase();
                let new = lower == "new";
                let least = if new { 3 } else { 2 };
                let open = if new { (at + 1..tokens.len().min(at + 12)).find(|at| op(*at, "(")) } else { Some(at + 1).filter(|at| op(*at, "(") && (lower == "auth" || lower.contains("connect") || lower.contains("login"))) };
                open.is_some_and(|open| (0..least).all(|index| phpscan::argument(tokens, open, index).is_some_and(|(from, to)| to == from + 1 && text(from))))
            }
            // `putenv('DB_PASS=x')`, `'host=h password=x'`.
            Tok::Str(Some(text)) => text.match_indices('=').any(|(equal, _)| {
                let start = text[..equal].rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))).map_or(0, |before| before + 1);
                // A name that ends in another character than one byte begins after it.
                let name = text.get(start..equal).unwrap_or("");
                is_secret_name(name) && text[equal + 1..].trim_start().trim_start_matches(['\'', '"']).chars().next().is_some_and(|first| first.is_alphanumeric())
            }),
            _ => false,
        };
        if found {
            lines.push(token.line);
        }
    }
    lines
}

/// Whether a browser gets the setting `name` of PHP ([`BROWSER_SETTINGS`]).
fn goes_to_a_browser(name: &str) -> bool {
    BROWSER_SETTINGS.iter().any(|known| name == *known || known.ends_with(['.', '_']) && name.starts_with(known))
}

/// The word after `flag` in a command.
fn after<'a>(command: &'a [String], flag: &str) -> Option<&'a str> {
    command.iter().position(|word| word == flag).and_then(|at| command.get(at + 1)).map(String::as_str)
}

/// A path without `./` and `../`.
fn tidy(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// An archive for `php.js` of the runtime (AZLPAK1): a line with the length of the list, the list (the time, then `SIZE OFFSET PATH` sorted by
/// folder and name, `-` for a file that is only named), the bytes.
fn archive(items: &BTreeMap<String, Item>) -> Vec<u8> {
    let mut order: Vec<(&str, &str, &Item)> = items.iter().map(|(path, item)| (path.rfind('/').map_or("", |at| &path[..=at]), path.as_str(), item)).collect();
    order.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()).then(a.1.as_bytes().cmp(b.1.as_bytes())));
    let mut list = format!("{FILE_TIME}\n");
    let mut offset = 0usize;
    for (_, path, item) in &order {
        // Writing to a String does not fail.
        let _ = match item {
            Item::Here(bytes) => {
                let line = writeln!(list, "{} {offset} {path}", bytes.len());
                offset += bytes.len();
                line
            }
            Item::Named(size) => writeln!(list, "{size} - {path}"),
        };
    }
    let mut out = format!("AZLPAK1 {}\n", list.len()).into_bytes();
    out.reserve(list.len() + offset);
    out.extend_from_slice(list.as_bytes());
    for (_, _, item) in &order {
        if let Item::Here(bytes) = item {
            out.extend_from_slice(bytes);
        }
    }
    out
}

/// The constants that a file defines with a written value, as PHP writes them, and the names of the ones whose value is made.
fn constants(source: &[u8]) -> (Vec<(String, String)>, Vec<String>) {
    let lexed = phpscan::lex(source, true);
    let tokens = &lexed.tokens;
    let (mut written, mut made) = (Vec::new(), Vec::new());
    for (at, token) in tokens.iter().enumerate() {
        if !matches!(&token.tok, Tok::Ident(word) if word.eq_ignore_ascii_case("define")) || !matches!(tokens.get(at + 1), Some(Token { tok: Tok::Op("("), .. })) {
            continue;
        }
        let Some((from, _)) = phpscan::argument(tokens, at + 1, 0) else { continue };
        let Tok::Str(Some(name)) = &tokens[from].tok else { continue };
        let value = phpscan::argument(tokens, at + 1, 1).map(|(from, to)| &tokens[from..to]);
        match value {
            Some([Token { tok: Tok::Str(Some(text)), .. }]) => written.push((name.clone(), php_string(text))),
            Some([number @ Token { tok: Tok::Num, .. }]) => written.push((name.clone(), String::from_utf8_lossy(&source[number.start..number.end]).into_owned())),
            Some([Token { tok: Tok::Ident(word), .. }]) if ["true", "false", "null"].iter().any(|known| word.eq_ignore_ascii_case(known)) => written.push((name.clone(), word.to_ascii_lowercase())),
            _ => made.push(name.clone()),
        }
    }
    (written, made)
}

/// The text of the variable `$table_prefix`.
fn table_prefix(source: &[u8]) -> Option<String> {
    let lexed = phpscan::lex(source, true);
    lexed.tokens.windows(3).find_map(|three| match three {
        [Token { tok: Tok::Var(name), .. }, Token { tok: Tok::Op("="), .. }, Token { tok: Tok::Str(Some(prefix)), .. }] if name == "table_prefix" => Some(prefix.clone()),
        _ => None,
    })
}

/// A `wp-config.php` for a browser, made of the one of the site, and the names of the constants that are not in it. It has no password: the line to
/// the database asks for none. Its keys are new in each request, so nothing that is signed with them holds on the server.
fn config_for_browser(source: &[u8]) -> (String, Vec<String>) {
    let (written, made) = constants(source);
    let (kept, left): (Vec<_>, Vec<_>) = written.into_iter().partition(|(name, _)| WORDPRESS_CONSTANTS.contains(&name.as_str()));
    let ours = |name: &str| name.starts_with("DB_") || name.ends_with("_KEY") || name.ends_with("_SALT") || ["ABSPATH", "WP_DEBUG", "WP_DEBUG_LOG", "WP_DEBUG_DISPLAY", "WP_CACHE", "DISABLE_WP_CRON"].contains(&name);
    let mut left: Vec<String> = left.into_iter().map(|(name, _)| name).chain(made).filter(|name| !ours(name)).collect();
    left.sort();
    left.dedup();
    let mut text = "<?php
// Written by azproxy package: the settings of this site for the browser of a visitor. It holds no password and no key.
foreach (['AUTH_KEY', 'SECURE_AUTH_KEY', 'LOGGED_IN_KEY', 'NONCE_KEY', 'AUTH_SALT', 'SECURE_AUTH_SALT', 'LOGGED_IN_SALT', 'NONCE_SALT'] as $azName) {
    define($azName, bin2hex(random_bytes(32)));
}
unset($azName);
define('DB_NAME', 'site');
define('DB_USER', '');
define('DB_PASSWORD', '');
define('DB_HOST', 'localhost');
define('WP_DEBUG', false);
define('DISABLE_WP_CRON', true);
define('DISALLOW_FILE_MODS', true);
define('AUTOMATIC_UPDATER_DISABLED', true);
define('WP_HTTP_BLOCK_EXTERNAL', true);
"
    .to_string();
    for (name, value) in &kept {
        let _ = writeln!(text, "define({}, {value});", php_string(name));
    }
    for (name, value) in [("DB_CHARSET", "'utf8mb4'"), ("DB_COLLATE", "''")] {
        if !kept.iter().any(|(known, _)| known == name) {
            let _ = writeln!(text, "define('{name}', {value});");
        }
    }
    let _ = write!(text, "$table_prefix = {};\nif (!defined('ABSPATH')) {{\n    define('ABSPATH', __DIR__ . '/');\n}}\nrequire_once ABSPATH . 'wp-settings.php';\n", php_string(&table_prefix(source).unwrap_or_else(|| "wp_".to_string())));
    (text, left)
}

#[cfg(test)]
#[path = "browser_test.rs"]
mod tests;
