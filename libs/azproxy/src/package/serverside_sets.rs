//! The rule sets of the frameworks besides WordPress, in the form of [`RuleSet`]: names in lower case, as the scan gives them. A
//! call of a listed function or method keeps its caller on the server; `own_endings` keep a function there by its own name (the
//! hooks of Drupal are functions named `MODULE_cron`).

use super::serverside::RuleSet;

pub static DRUPAL_7: RuleSet = RuleSet {
    framework: "drupal 7",
    functions: &[
        // passwords, sessions, tokens, access
        "user_hash_password", "user_check_password", "user_authenticate", "user_login_finalize", "user_login_submit", "user_logout", "user_pass_rehash", "user_pass_reset_url", "drupal_session_start",
        "drupal_session_regenerate", "drupal_session_destroy_uid", "drupal_get_token", "drupal_valid_token", "drupal_get_private_key", "drupal_get_hash_salt", "drupal_hmac_base64", "drupal_random_key",
        "user_access", "user_is_logged_in", "node_access", "user_save", "user_delete", "user_role_grant_permissions", "user_role_change_permissions",
        // writes, settings, files, mail, the network
        "node_save", "node_delete", "node_submit", "comment_save", "comment_delete", "taxonomy_term_save", "entity_save", "field_attach_insert", "field_attach_update", "variable_set", "variable_del",
        "db_insert", "db_update", "db_delete", "db_merge", "db_truncate", "db_transaction", "drupal_write_record", "cache_set", "cache_clear_all", "drupal_flush_all_caches", "file_save", "file_save_data",
        "file_save_upload", "file_unmanaged_save_data", "file_unmanaged_copy", "file_unmanaged_delete", "file_delete", "file_move", "file_copy", "drupal_mail", "drupal_mail_system", "drupal_http_request",
        // forms, batches, cron, modules
        "drupal_get_form", "drupal_form_submit", "form_set_error", "batch_set", "batch_process", "drupal_cron_run", "queue_add", "module_enable", "module_disable", "drupal_install_modules", "system_settings_form",
    ],
    client_calls: &[
        "t", "st", "l", "url", "check_plain", "check_url", "check_markup", "filter_xss", "filter_xss_admin", "format_plural", "format_date", "format_interval", "drupal_render", "render", "theme", "theme_get_setting", "drupal_attributes",
        "drupal_html_class", "drupal_html_id", "drupal_clean_css_identifier", "node_load", "node_view", "node_load_multiple", "field_get_items", "field_view_field", "field_view_value", "taxonomy_term_load", "variable_get",
        "db_query", "db_select", "fields", "condition", "orderby", "range", "execute", "fetchfield", "fetchall", "fetchassoc", "fetchobject", "arg", "drupal_get_title", "drupal_is_front_page", "image_style_url",
        "file_create_url", "drupal_get_path", "path_to_theme", "drupal_add_css", "drupal_add_js", "drupal_set_title", "element_children", "hide", "show",
    ],
    hook_prefixes: &[],
    own_endings: &[
        "_menu", "_permission", "_cron", "_cron_queue_info", "_mail", "_mail_alter", "_install", "_uninstall", "_enable", "_disable", "_schema", "_form", "_form_alter", "_validate", "_submit", "_access", "_login", "_logout",
        "_insert", "_update", "_delete", "_presave", "_file_download", "_boot", "_init", "_exit",
    ],
    routes: &["/admin/*", "/user/*", "/user", "/node/add/*", "/install.php", "/update.php", "/authorize.php", "/cron.php", "/xmlrpc.php", "/system/files/*", "/system/ajax", "/file/ajax/*", "/batch"],
};

pub static DRUPAL: RuleSet = RuleSet {
    framework: "drupal",
    functions: &[
        "currentuser", "getaccountproxy", "hash", "needsrehash", "authenticate", "user_login_finalize", "user_logout", "haspermission", "access", "checkaccess", "accesscheck", "csrftoken", "privatekey", "gethashsalt",
        "getsession", "session", "tempstore", "privatetempstore", "keyvalue", "state", "configfactory", "geteditable", "save", "delete", "set", "insert", "update", "upsert", "merge", "truncate", "starttransaction", "buildform",
        "validateform", "submitform", "getform", "mailmanager", "httpclient", "savedata", "savefile", "writedata", "filesystem", "unmanagedcopy", "preparedirectory", "savemanagedfile", "file_save_upload", "queue", "createitem",
        "cron", "moduleinstaller", "batch_set", "batch_process", "invalidatetags", "request", "getpathinfo",
    ],
    client_calls: &["t", "translate", "formatplural", "escape", "tostring", "gettitle", "label", "id", "bundle", "tourl", "tolink", "fromroute", "fromuri", "format", "getvalue", "getstring", "isempty", "view", "count"],
    hook_prefixes: &[],
    own_endings: &["_cron", "_mail", "_install", "_uninstall", "_schema", "_form_alter", "_validate", "_submit", "_access", "_user_login", "_user_logout", "_insert", "_update", "_delete", "_presave", "_file_download"],
    routes: &["/admin/*", "/user/*", "/user", "/node/add/*", "/core/install.php", "/core/rebuild.php", "/core/authorize.php", "/update.php", "/cron/*", "/system/files/*", "/system/ajax", "/session/token", "/jsonapi/*", "/batch"],
};

pub static LARAVEL: RuleSet = RuleSet {
    framework: "laravel",
    functions: &[
        "auth", "guard", "attempt", "login", "logout", "loginusingid", "check", "user", "bcrypt", "make", "needsrehash", "encrypt", "decrypt", "encryptstring", "decryptstring", "csrf_token", "csrf_field", "session", "cookie", "can",
        "cannot", "authorize", "gate", "allows", "denies", "validate", "validated", "request", "input", "env", "config", "create", "save", "update", "delete", "forcedelete", "destroy", "insert", "upsert", "updateorcreate", "firstorcreate",
        "attach", "detach", "sync", "statement", "unprepared", "transaction", "begintransaction", "mail", "send", "notify", "queue", "later", "dispatch", "dispatchsync", "event", "broadcast", "storage", "store", "storeas", "put", "putfile",
        "download", "cache", "remember", "forget", "http", "artisan", "schedule", "charge", "newsubscription", "checkout", "createasstripecustomer", "app", "resolve", "abort", "abort_if", "abort_unless",
    ],
    client_calls: &["__", "trans", "trans_choice", "e", "url", "route", "asset", "mix", "view", "old", "collect", "str", "where", "wherein", "orderby", "get", "first", "find", "paginate", "with", "select", "limit", "take", "count", "map", "filter", "pluck", "toarray"],
    hook_prefixes: &[],
    own_endings: &["::handle", "::boot", "::register", "::authorize", "::rules", "::store", "::update", "::destroy", "::up", "::down", "::schedule"],
    routes: &["/login", "/logout", "/register", "/password/*", "/forgot-password", "/reset-password/*", "/email/*", "/api/*", "/oauth/*", "/sanctum/*", "/broadcasting/*", "/admin/*", "/horizon/*", "/telescope/*", "/stripe/*", "/storage/*"],
};

pub static SYMFONY: RuleSet = RuleSet {
    framework: "symfony",
    functions: &[
        "getuser", "isgranted", "denyaccessunlessgranted", "createaccessdeniedexception", "hashpassword", "ispasswordvalid", "needsrehash", "iscsrftokenvalid", "gettoken", "authenticate", "getsession", "getparameter", "persist", "remove",
        "flush", "executestatement", "executeupdate", "insert", "update", "delete", "begintransaction", "createform", "handlerequest", "issubmitted", "isvalid", "send", "dispatch", "request", "dumpfile", "mkdir", "move", "invalidatetags",
        "loginuser", "login", "logout",
    ],
    client_calls: &["trans", "generateurl", "render", "renderview", "generate", "path", "asset", "find", "findby", "findoneby", "findall", "createquerybuilder", "select", "where", "andwhere", "setparameter", "orderby", "setmaxresults", "getquery", "getresult", "getoneornullresult"],
    hook_prefixes: &[],
    own_endings: &["::authenticate", "::supports", "::voteonattribute", "::execute", "::__invoke", "::buildform", "::up", "::down", "::load"],
    routes: &["/login", "/logout", "/login_check", "/register", "/reset-password/*", "/admin/*", "/api/*", "/_profiler/*", "/_wdt/*", "/_fragment"],
};

pub static JOOMLA: RuleSet = RuleSet {
    framework: "joomla",
    functions: &[
        "hashpassword", "verifypassword", "getidentity", "getuser", "authorise", "login", "logout", "checktoken", "getformtoken", "getsession", "getuserstate", "setuserstate", "getuserstatefromrequest", "getcfg", "get_config", "save",
        "store", "delete", "publish", "bind", "check", "insertobject", "updateobject", "insert", "update", "transactionstart", "getmailer", "sendmail", "send", "gethttp", "getinput", "upload", "write", "copy", "move", "makedirectory",
        "delete_folder", "install", "enqueue", "schedule", "genrandompassword", "jimport",
    ],
    client_calls: &["_", "sprintf", "plural", "script", "route", "escape", "date", "getdate", "render", "getlayout", "layout", "loadtemplate", "setlayout", "getquery", "select", "from", "where", "order", "join", "setquery", "loadobject", "loadobjectlist", "loadresult", "loadassoclist", "quotename", "quote"],
    hook_prefixes: &[],
    own_endings: &["::onuserauthenticate", "::onuserlogin", "::onuserlogout", "::onuseraftersave", "::oncontentbeforesave", "::oncontentaftersave", "::onafterinitialise", "::save", "::store", "::delete", "::install", "::update", "::uninstall"],
    routes: &["/administrator/*", "/installation/*", "/api/*", "/cli/*"],
};

pub static PHPBB: RuleSet = RuleSet {
    framework: "phpbb",
    functions: &[
        "session_begin", "session_create", "session_kill", "acl", "acl_get", "acl_getf_global", "acl_raw_data", "login_box", "login_forum_box", "login", "check_form_key", "add_form_key", "check_link_hash", "generate_link_hash", "confirm_box",
        "phpbb_hash", "phpbb_check_hash", "check", "gen_rand_string", "unique_id", "user_add", "user_delete", "user_ban", "group_user_add", "set_config", "submit_post", "submit_pm", "delete_post", "delete_topics", "move_topics",
        "phpbb_delete_user_pms", "sql_transaction", "sql_multi_insert", "sql_nextid", "messenger", "send", "mail", "phpbb_mail", "get_remote_file", "upload", "handle_upload", "send_file_to_browser", "add_log", "request_var", "variable", "server", "cookie",
        "set_cookie", "is_set_post", "run_cron_task", "enable", "purge",
    ],
    client_calls: &["lang", "append_sid", "censor_text", "generate_text_for_display", "bbcode_nl2br", "smiley_text", "get_username_string", "phpbb_get_user_avatar", "get_user_rank", "phpbb_format_quote", "format_date", "assign_var", "assign_vars", "assign_block_vars", "sql_query", "sql_fetchrow", "sql_fetchfield", "sql_freeresult", "sql_escape", "sql_in_set", "sql_build_query", "generate_board_url", "truncate_string", "utf8_normalize_nfc", "utf8_strlen", "utf8_substr"],
    hook_prefixes: &[],
    own_endings: &["::main", "::run", "::should_run", "::update_data", "::update_schema", "::revert_schema", "::enable_step", "::purge_step"],
    routes: &["/adm/*", "/ucp.php", "/mcp.php", "/posting.php", "/cron.php", "/install/*", "/download/*", "/report.php", "/app.php/cron/*"],
};
