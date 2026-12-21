//! Which PHP functions must run on the server (trusted functions, DESIGN 3B and 10.2) and which may run in the visitor's PHP-wasm.
//!
//! The order is deterministic first, and every step can only keep a function on the server:
//! 1. The rule set of the detected framework names the functions, hooks and routes that stay on the server: password hashing and
//!    checks, sessions and nonces, auth and capability checks, payment, mail, file writes and uploads, secrets and config reads,
//!    admin actions, cron. The set of WordPress is here, the others are in `serverside_sets.rs`.
//! 2. Every function, framework or not: a call into crypto, mail, files, the network or a shell, a read of the session, cookies,
//!    uploads, the environment or a secret constant, and a written SQL text that changes a user, session or auth table, keep it on
//!    the server.
//! 3. A function goes to the client only when every call in it is a known pure built-in or a function of the site that goes to
//!    the client too. Anything unknown is server: when unsure, the answer is server.
//!
//! The same files and the same rules give the same decisions, in the same order. No model, no randomness, no clock. Every input
//! is capped; a file over a cap counts its functions as server.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    detect::Framework,
    phpscan::{lex, Lexed, Tok, Token},
    serverside_sets,
};

/// Where a function runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Server,
    Client,
}

/// One decision, with the rule that made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    /// `name` for a function, `Class::name` for a method.
    pub function: String,
    pub file: String,
    pub line: usize,
    pub place: Place,
    /// The rule: `wordpress: wp_mail`, `call: password_verify`, `reads $_SESSION`, `calls a server function: x`, `unknown call: y`.
    pub rule: String,
}

/// The caps of one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_functions: usize,
    pub max_calls_per_function: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_functions: 200_000, max_calls_per_function: 4_096 }
    }
}

/// A function as the lexer sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub file: String,
    pub line: usize,
    /// Plain calls (`name(`), lower case, sorted, once each.
    pub calls: BTreeSet<String>,
    /// Method and static calls (`->name(`, `::name(`), lower case.
    pub methods: BTreeSet<String>,
    /// Superglobals and constants it reads (`$_SESSION`, `DB_PASSWORD`).
    pub reads: BTreeSet<String>,
    /// String literals, for the SQL rule and the hooks (first 256 bytes each, at most 64).
    pub strings: Vec<String>,
    /// The calls went over the cap.
    pub capped: bool,
}

/// The rule set of a framework: names that stay on the server, hook prefixes whose callbacks stay there, and the framework's
/// own calls that may run in the client (rendering, escaping, reads through the relay).
pub struct RuleSet {
    pub framework: &'static str,
    pub functions: &'static [&'static str],
    pub client_calls: &'static [&'static str],
    pub hook_prefixes: &'static [&'static str],
    /// Endings of a function's own name (`_cron`, `::handle`) that keep it on the server.
    pub own_endings: &'static [&'static str],
    pub routes: &'static [&'static str],
}

/// WordPress (core 4.x to 6.x): the functions whose call keeps the caller on the server, the hooks whose callback stays there,
/// and the routes that are never served from the client.
pub static WORDPRESS: RuleSet = RuleSet {
    framework: "wordpress",
    functions: &[
        // passwords and logins
        "wp_hash_password", "wp_check_password", "wp_set_password", "wp_generate_password", "wp_signon", "wp_authenticate",
        "wp_authenticate_username_password", "wp_authenticate_email_password", "wp_set_current_user", "wp_logout",
        "retrieve_password", "check_password_reset_key", "reset_password", "get_password_reset_key",
        // sessions, cookies and nonces
        "wp_set_auth_cookie", "wp_clear_auth_cookie", "wp_validate_auth_cookie", "wp_parse_auth_cookie", "wp_generate_auth_cookie",
        "wp_create_nonce", "wp_verify_nonce", "check_admin_referer", "check_ajax_referer", "wp_nonce_field", "wp_nonce_url",
        "wp_get_session_token", "wp_destroy_current_session", "wp_destroy_other_sessions", "wp_salt", "wp_hash",
        "is_user_logged_in", "wp_get_current_user", "get_current_user_id",
        // capabilities and users
        "current_user_can", "user_can", "author_can", "current_user_can_for_blog", "is_super_admin", "grant_super_admin",
        "wp_insert_user", "wp_update_user", "wp_create_user", "wp_delete_user", "update_user_meta", "add_user_meta",
        "delete_user_meta", "update_user_option", "wp_update_user_counts",
        // mail and the network
        "wp_mail", "wp_remote_get", "wp_remote_post", "wp_remote_request", "wp_remote_head", "wp_safe_remote_get",
        "wp_safe_remote_post", "download_url", "wp_http_validate_url",
        // files and uploads
        "wp_handle_upload", "wp_handle_sideload", "media_handle_upload", "media_handle_sideload", "wp_upload_bits",
        "wp_insert_attachment", "wp_generate_attachment_metadata", "wp_delete_file", "wp_mkdir_p", "unzip_file",
        "request_filesystem_credentials", "wp_filesystem", "copy_dir", "move_dir",
        // options, settings and admin actions
        "update_option", "add_option", "delete_option", "update_site_option", "add_site_option", "delete_site_option",
        "set_transient", "delete_transient", "set_site_transient", "wp_insert_post", "wp_update_post", "wp_delete_post",
        "wp_trash_post", "wp_insert_comment", "wp_new_comment", "wp_handle_comment_submission", "wp_set_comment_status",
        "activate_plugin", "deactivate_plugins", "delete_plugins", "switch_theme", "wp_update_plugins", "wp_update_themes",
        "wp_maybe_auto_update", "wp_ajax_upload_attachment",
        // cron
        "wp_schedule_event", "wp_schedule_single_event", "wp_unschedule_event", "wp_clear_scheduled_hook", "wp_cron",
        "spawn_cron", "wp_reschedule_event",
    ],
    client_calls: &[
        // the database object: every statement still passes the relay's allowlist
        "prepare", "get_results", "get_row", "get_var", "get_col", "query", "insert", "update", "delete", "replace", "esc_like",
        // hooks (a dispatch to a server callback keeps the caller on the server, see `decide`)
        "do_action", "apply_filters", "add_action", "add_filter", "has_action", "has_filter", "remove_action", "remove_filter",
        // escaping and translation
        "esc_html", "esc_attr", "esc_url", "esc_js", "esc_textarea", "esc_html__", "esc_attr__", "esc_html_e", "esc_attr_e", "__", "_e",
        "_x", "_n", "sanitize_text_field", "sanitize_title", "sanitize_key", "wp_kses", "wp_kses_post", "absint", "wpautop",
        "wptexturize", "convert_smilies",
        // the loop and template tags
        "have_posts", "the_post", "rewind_posts", "wp_reset_postdata", "wp_reset_query", "get_header", "get_footer", "get_sidebar",
        "get_template_part", "the_title", "get_the_title", "the_content", "get_the_content", "the_excerpt", "get_the_excerpt",
        "the_permalink", "get_permalink", "the_id", "get_the_id", "the_date", "get_the_date", "the_time", "the_author",
        "get_the_author", "the_category", "get_the_category", "the_tags", "get_the_tags", "post_class", "body_class", "language_attributes",
        "bloginfo", "get_bloginfo", "home_url", "site_url", "get_stylesheet_uri", "get_template_directory_uri", "wp_head", "wp_footer",
        "wp_body_open", "wp_title", "wp_nav_menu", "dynamic_sidebar", "is_active_sidebar", "comments_template", "comments_open",
        "get_comments_number", "paginate_links", "the_posts_pagination", "get_option", "get_post", "get_posts", "get_post_meta",
        "get_term", "get_terms", "get_the_post_thumbnail", "the_post_thumbnail", "has_post_thumbnail", "is_home", "is_front_page",
        "is_single", "is_page", "is_archive", "is_search", "is_404", "wp_enqueue_style", "wp_enqueue_script", "get_search_form",
    ],
    hook_prefixes: &["wp_ajax_", "admin_post_", "admin_init", "admin_menu", "login_", "wp_login", "authenticate", "auth_cookie", "set_logged_in_cookie", "user_register", "profile_update", "password_reset", "wp_mail", "phpmailer_init", "cron_schedules", "rest_api_init", "xmlrpc_", "upload_", "wp_handle_upload", "comment_post", "woocommerce_payment", "woocommerce_checkout"],
    own_endings: &[],
    routes: &["/wp-admin/*", "/wp-login.php", "/wp-cron.php", "/xmlrpc.php", "/wp-comments-post.php", "/wp-json/*", "/wp-signup.php", "/wp-activate.php", "/wp-trackback.php"],
};

/// The rule set of a framework, `None` for code with no set yet (the generic rules decide alone).
#[must_use]
pub fn rule_set(framework: &Framework) -> Option<&'static RuleSet> {
    match framework {
        Framework::WordPress => Some(&WORDPRESS),
        Framework::Drupal { old: true, .. } => Some(&serverside_sets::DRUPAL_7),
        Framework::Drupal { old: false, .. } => Some(&serverside_sets::DRUPAL),
        Framework::Laravel { .. } => Some(&serverside_sets::LARAVEL),
        Framework::Symfony => Some(&serverside_sets::SYMFONY),
        Framework::Joomla { .. } => Some(&serverside_sets::JOOMLA),
        Framework::PhpBb { .. } => Some(&serverside_sets::PHPBB),
        _ => None,
    }
}

/// Built-in calls that keep a function on the server, for every framework.
static SERVER_CALLS: &[&str] = &[
    "password_hash", "password_verify", "password_needs_rehash", "crypt", "hash_hmac", "hash_equals", "random_bytes", "random_int",
    "openssl_encrypt", "openssl_decrypt", "openssl_sign", "openssl_verify", "openssl_private_decrypt", "openssl_public_encrypt",
    "openssl_pkey_get_private", "openssl_random_pseudo_bytes", "sodium_crypto_secretbox", "sodium_crypto_secretbox_open",
    "sodium_crypto_box", "sodium_crypto_sign", "sodium_crypto_pwhash", "mcrypt_encrypt", "mcrypt_decrypt",
    "mail", "mb_send_mail", "imap_open",
    "fopen", "fwrite", "fputs", "file_put_contents", "file_get_contents", "readfile", "file", "unlink", "rename", "copy", "mkdir",
    "rmdir", "touch", "chmod", "chown", "tempnam", "tmpfile", "move_uploaded_file", "is_uploaded_file", "opendir", "scandir", "glob",
    "parse_ini_file", "fsockopen", "pfsockopen", "stream_socket_client", "stream_context_create", "curl_init", "curl_exec",
    "curl_setopt", "curl_multi_exec", "socket_create", "socket_connect", "ftp_connect", "ldap_connect", "gethostbyname", "dns_get_record",
    "exec", "system", "shell_exec", "passthru", "proc_open", "popen", "pcntl_exec", "putenv", "getenv", "apache_getenv", "ini_set",
    "session_start", "session_regenerate_id", "session_destroy", "session_id", "session_write_close", "setcookie", "setrawcookie",
    "header_register_callback", "set_time_limit", "ignore_user_abort", "register_shutdown_function", "error_log", "syslog",
    "mysqli_connect", "mysql_connect", "pg_connect", "eval", "assert", "create_function", "call_user_func", "call_user_func_array",
    "include", "require", "unserialize",
];

/// Superglobals and constants whose read keeps a function on the server.
static SERVER_READS: &[&str] = &[
    "_SESSION", "_COOKIE", "_FILES", "_ENV", "_SERVER", "GLOBALS", "DB_PASSWORD", "DB_USER", "DB_HOST", "AUTH_KEY", "SECURE_AUTH_KEY",
    "LOGGED_IN_KEY", "NONCE_KEY", "AUTH_SALT", "SECURE_AUTH_SALT", "LOGGED_IN_SALT", "NONCE_SALT", "APP_KEY",
];

/// Built-ins that compute and touch nothing: a function that calls only these (and client functions of the site) may go to the
/// client. Everything else is unknown, and unknown is server.
static PURE_CALLS: &[&str] = &[
    "strlen", "strtolower", "strtoupper", "ucfirst", "lcfirst", "ucwords", "trim", "ltrim", "rtrim", "str_replace", "str_ireplace",
    "substr", "strpos", "stripos", "strrpos", "str_contains", "str_starts_with", "str_ends_with", "sprintf", "printf", "vsprintf",
    "number_format", "implode", "explode", "join", "str_repeat", "str_pad", "nl2br", "htmlspecialchars", "htmlentities",
    "html_entity_decode", "strip_tags", "addslashes", "stripslashes", "urlencode", "urldecode", "rawurlencode", "http_build_query",
    "parse_url", "json_encode", "json_decode", "count", "sizeof", "in_array", "array_key_exists", "array_keys", "array_values",
    "array_merge", "array_map", "array_filter", "array_slice", "array_splice", "array_search", "array_reverse", "array_unique",
    "array_combine", "array_flip", "array_fill", "array_column", "array_sum", "array_push", "array_pop", "array_shift",
    "array_unshift", "range", "sort", "rsort", "usort", "uasort", "uksort", "ksort", "krsort", "asort", "arsort", "min", "max",
    "abs", "floor", "ceil", "round", "intval", "floatval", "strval", "boolval", "is_array", "is_string", "is_int", "is_numeric",
    "is_null", "isset", "empty", "is_bool", "is_object", "is_callable", "date", "gmdate", "mktime", "strtotime", "time",
    "checkdate", "preg_match", "preg_match_all", "preg_replace", "preg_split", "preg_quote", "mb_strlen", "mb_substr",
    "mb_strtolower", "mb_strtoupper", "md5", "sha1", "crc32", "base64_encode", "base64_decode", "array", "list", "echo", "print",
    "compact", "extract", "func_get_args", "function_exists", "defined",
];

/// Words of the language that are followed by `(` and are no calls.
static KEYWORDS: &[&str] = &[
    "if", "elseif", "else", "while", "for", "foreach", "switch", "catch", "match", "return", "fn", "function", "use", "declare", "unset",
    "global", "static", "clone", "yield", "throw", "and", "or", "xor", "instanceof", "exit", "die", "echo", "print", "isset", "empty",
    "list", "array", "self", "parent",
];

/// Tables whose written SQL keeps a function on the server.
static SENSITIVE_TABLE_WORDS: &[&str] = &["user", "session", "password", "token", "auth", "login", "nonce"];

fn ident(tokens: &[Token], at: usize) -> Option<&str> {
    match tokens.get(at).map(|token| &token.tok) {
        Some(Tok::Ident(name)) => Some(name.as_str()),
        _ => None,
    }
}

fn op(tokens: &[Token], at: usize, text: &str) -> bool {
    matches!(tokens.get(at).map(|token| &token.tok), Some(Tok::Op(found)) if *found == text)
}

/// The functions and methods of one file, with what each calls and reads. Code outside a function is the function `{main}`.
#[must_use]
pub fn functions_of(file: &str, source: &[u8], limits: Limits) -> Vec<Function> {
    let lexed: Lexed = lex(source, false);
    let tokens = &lexed.tokens;
    let mut out: Vec<Function> = vec![Function { name: "{main}".to_string(), file: file.to_string(), line: 1, capped: lexed.capped, ..Function::default() }];
    // (index in out, depth at which the body closes), innermost last; and the class whose body is open.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut class: Option<(String, usize)> = None;
    let mut depth = 0usize;
    let mut at = 0;
    while at < tokens.len() {
        let current = open.last().map_or(0, |(index, _)| *index);
        match &tokens[at].tok {
            Tok::Op("{") => depth += 1,
            Tok::Op("}") => {
                depth = depth.saturating_sub(1);
                while open.last().is_some_and(|(_, close)| *close > depth) {
                    open.pop();
                }
                if class.as_ref().is_some_and(|(_, close)| *close > depth) {
                    class = None;
                }
            }
            Tok::Ident(word) if word.eq_ignore_ascii_case("class") || word.eq_ignore_ascii_case("trait") => {
                if let Some(name) = ident(tokens, at + 1) {
                    class = Some((name.to_string(), depth + 1));
                }
            }
            Tok::Ident(word) if word.eq_ignore_ascii_case("function") => {
                if let Some(name) = ident(tokens, at + 1).filter(|_| op(tokens, at + 2, "(")) {
                    // A body starts at the next `{` before a `;` (an abstract method has none).
                    let body = (at + 2..tokens.len()).find(|&index| op(tokens, index, "{") || op(tokens, index, ";"));
                    if let Some(body) = body.filter(|&index| op(tokens, index, "{")) {
                        if out.len() >= limits.max_functions {
                            out[0].capped = true;
                            break;
                        }
                        let full = class.as_ref().map_or_else(|| name.to_string(), |(class, _)| format!("{class}::{name}"));
                        out.push(Function { name: full, file: file.to_string(), line: tokens[at].line, ..Function::default() });
                        open.push((out.len() - 1, depth + 1));
                        depth += 1;
                        at = body + 1;
                        continue;
                    }
                }
            }
            Tok::Ident(name) if op(tokens, at + 1, "(") && !KEYWORDS.contains(&name.to_ascii_lowercase().as_str()) => {
                let lower = name.to_ascii_lowercase();
                let method = at > 0 && (op(tokens, at - 1, "->") || op(tokens, at - 1, "?->") || op(tokens, at - 1, "::"));
                let after_new = at > 0 && ident(tokens, at - 1).is_some_and(|word| word.eq_ignore_ascii_case("new"));
                let function = &mut out[current];
                if function.calls.len() + function.methods.len() >= limits.max_calls_per_function {
                    function.capped = true;
                } else if method {
                    function.methods.insert(lower);
                } else if !after_new {
                    function.calls.insert(lower);
                }
            }
            Tok::Ident(name) if matches!(name.as_str(), "include" | "require" | "include_once" | "require_once" | "eval") => {
                out[current].calls.insert(name.trim_end_matches("_once").to_string());
            }
            Tok::Ident(name) if SERVER_READS.contains(&name.as_str()) => {
                out[current].reads.insert(name.clone());
            }
            Tok::Var(name) if SERVER_READS.contains(&name.as_str()) => {
                out[current].reads.insert(format!("${name}"));
            }
            Tok::Str(Some(text)) => {
                let function = &mut out[current];
                if function.strings.len() < 64 {
                    let mut cut = text.len().min(256);
                    while !text.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    function.strings.push(text[..cut].to_string());
                }
            }
            _ => {}
        }
        at += 1;
    }
    out
}

/// The hooks a file ties to a callback by name: `add_action('wp_ajax_x', 'cb')`, `add_filter(...)`, with the callback named as a
/// string or `[$this, 'cb']`.
#[must_use]
pub fn hooks_of(source: &[u8]) -> Vec<(String, String)> {
    let lexed = lex(source, false);
    let tokens = &lexed.tokens;
    let mut out = Vec::new();
    for at in 0..tokens.len() {
        let Some(name) = ident(tokens, at) else { continue };
        if !(name.eq_ignore_ascii_case("add_action") || name.eq_ignore_ascii_case("add_filter")) || !op(tokens, at + 1, "(") {
            continue;
        }
        let Some(Tok::Str(Some(hook))) = tokens.get(at + 2).map(|token| &token.tok) else { continue };
        if !op(tokens, at + 3, ",") {
            continue;
        }
        // The callback: the first string in the next six tokens (`'cb'`, `[$this, 'cb']`, `array($this, 'cb')`).
        let callback = (at + 4..(at + 10).min(tokens.len())).find_map(|index| match &tokens[index].tok {
            Tok::Str(Some(text)) => Some(text.clone()),
            Tok::Op(")") => None,
            _ => None,
        });
        if let Some(callback) = callback {
            out.push((hook.clone(), callback.to_ascii_lowercase()));
            if out.len() >= 100_000 {
                break;
            }
        }
    }
    out
}

fn writes_sensitive_table(text: &str) -> bool {
    let upper = text.trim_start().to_ascii_uppercase();
    let writes = ["INSERT", "UPDATE", "DELETE", "REPLACE"].iter().any(|word| upper.starts_with(word));
    writes && SENSITIVE_TABLE_WORDS.iter().any(|word| text.to_ascii_lowercase().contains(word))
}

fn short_name(function: &str) -> String {
    function.rsplit("::").next().unwrap_or(function).to_ascii_lowercase()
}

/// The decisions for the functions of a site. `hooks` are the `(hook, callback)` pairs of [`hooks_of`] over all files.
#[must_use]
pub fn decide(framework: &Framework, functions: &[Function], hooks: &[(String, String)]) -> Vec<Decision> {
    let set = rule_set(framework);
    let mut server: BTreeMap<usize, String> = BTreeMap::new();
    // 1. the rule set: a call of a listed function, or the callback of a listed hook.
    if let Some(set) = set {
        let hooked: BTreeMap<&str, &str> = hooks.iter().filter(|(hook, _)| set.hook_prefixes.iter().any(|prefix| hook.starts_with(prefix))).map(|(hook, callback)| (callback.as_str(), hook.as_str())).collect();
        for (index, function) in functions.iter().enumerate() {
            if let Some(hook) = hooked.get(short_name(&function.name).as_str()) {
                server.insert(index, format!("{}: the callback of the hook {hook}", set.framework));
            } else if let Some(call) = function.calls.iter().chain(function.methods.iter()).find(|call| set.functions.contains(&call.as_str())) {
                server.insert(index, format!("{}: {call}", set.framework));
            } else {
                let name = function.name.to_ascii_lowercase();
                if let Some(ending) = set.own_endings.iter().find(|ending| name.ends_with(*ending)) {
                    server.insert(index, format!("{}: a function named *{ending}", set.framework));
                }
            }
        }
    }
    // 2. the generic rules.
    for (index, function) in functions.iter().enumerate() {
        if server.contains_key(&index) {
            continue;
        }
        let rule = if function.capped {
            Some("over a cap of the scan".to_string())
        } else if let Some(call) = function.calls.iter().find(|call| SERVER_CALLS.contains(&call.as_str())) {
            Some(format!("call: {call}"))
        } else if let Some(read) = function.reads.iter().next() {
            Some(format!("reads {read}"))
        } else if function.strings.iter().any(|text| writes_sensitive_table(text)) {
            Some("writes a user, session or auth table".to_string())
        } else {
            let builder = ["insert", "update", "delete", "replace"].iter().any(|word| function.methods.contains(*word));
            let table = function.strings.iter().find(|text| text.len() <= 64 && !text.contains(' ') && SENSITIVE_TABLE_WORDS.iter().any(|word| text.to_ascii_lowercase().contains(word)));
            table.filter(|_| builder).map(|table| format!("writes the table {table}"))
        };
        if let Some(rule) = rule {
            server.insert(index, rule);
        }
    }
    // 3. the calls: a call of a server function of the site, or of anything unknown, keeps the caller on the server, until no
    // decision changes. The order of the functions decides nothing: a fixed point is the same whatever the order.
    let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, function) in functions.iter().enumerate() {
        by_name.entry(short_name(&function.name)).or_default().push(index);
    }
    let set_functions: &[&str] = set.map_or(&[][..], |set| set.functions);
    let client_calls: &[&str] = set.map_or(&[][..], |set| set.client_calls);
    let mut callbacks: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (hook, callback) in hooks {
        callbacks.entry(hook.as_str()).or_default().push(callback.as_str());
    }
    loop {
        // Each pass reads the decisions of the pass before, so the order of the functions changes neither a place nor a rule.
        let before = server.clone();
        let mut changed = false;
        for (index, function) in functions.iter().enumerate() {
            if before.contains_key(&index) {
                continue;
            }
            let mut found = None;
            for call in function.calls.iter().chain(function.methods.iter()) {
                match by_name.get(call) {
                    Some(targets) => {
                        if let Some(target) = targets.iter().find(|target| before.contains_key(*target)) {
                            found = Some(format!("calls a server function: {}", functions[*target].name));
                            break;
                        }
                    }
                    None if (PURE_CALLS.contains(&call.as_str()) || client_calls.contains(&call.as_str())) && !set_functions.contains(&call.as_str()) => {}
                    None => {
                        found = Some(format!("unknown call: {call}"));
                        break;
                    }
                }
            }
            // A dispatch (`do_action('x')`) runs the callbacks of the hook: a server callback keeps the caller on the server.
            let dispatches = function.calls.contains("do_action") || function.calls.contains("apply_filters");
            if found.is_none() && dispatches {
                found = function.strings.iter().find_map(|hook| {
                    let targets = callbacks.get(hook.as_str())?;
                    let target = targets.iter().find_map(|callback| by_name.get(*callback)?.iter().find(|target| before.contains_key(*target)))?;
                    Some(format!("dispatches the hook {hook} to a server function: {}", functions[*target].name))
                });
            }
            if let Some(rule) = found {
                server.insert(index, rule);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    functions
        .iter()
        .enumerate()
        .map(|(index, function)| {
            let (place, rule) = match server.get(&index) {
                Some(rule) => (Place::Server, rule.clone()),
                None => (Place::Client, "pure: every call is a built-in without effects or a client function".to_string()),
            };
            Decision { function: function.name.clone(), file: function.file.clone(), line: function.line, place, rule }
        })
        .collect()
}

/// Whether a route stays on the server by the rule set (`/wp-admin/*` and the like).
#[must_use]
pub fn server_route(framework: &Framework, path: &str) -> Option<&'static str> {
    let set = rule_set(framework)?;
    set.routes.iter().copied().find(|route| match route.strip_suffix('*') {
        Some(prefix) => path.starts_with(prefix),
        None => path == *route,
    })
}

#[cfg(test)]
#[path = "serverside_test.rs"]
mod tests;
