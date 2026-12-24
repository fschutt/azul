use super::*;

const LARAVEL: &str = "<IfModule mod_rewrite.c>
    <IfModule mod_negotiation.c>
        Options -MultiViews
    </IfModule>

    RewriteEngine On

    # Redirect Trailing Slashes If Not A Folder...
    RewriteCond %{REQUEST_FILENAME} !-d
    RewriteRule ^(.*)/$ /$1 [L,R=301]

    # Handle Front Controller...
    RewriteCond %{REQUEST_FILENAME} !-d
    RewriteCond %{REQUEST_FILENAME} !-f
    RewriteRule ^ index.php [L]

    # Handle Authorization Header
    RewriteCond %{HTTP:Authorization} .
    RewriteRule .* - [E=HTTP_AUTHORIZATION:%{HTTP:Authorization}]
</IfModule>
";

#[test]
fn the_laravel_file_is_a_front_controller_and_three_notes() {
    let mut rules = Rules::default();
    rules.read("public/.htaccess", "/", LARAVEL);
    assert_eq!(rules.refused, []);
    assert_eq!(rules.fronts, [Front { dir: "/".into(), script: "/index.php".into(), param: None }]);
    assert_eq!(rules.dropped.len(), 3, "{:?}", rules.dropped);
    assert_eq!(rules.dropped[1].place, "public/.htaccess:10");
}

#[test]
fn expires_rules_become_cache_rules_by_ending() {
    let text = "<IfModule mod_expires.c>\n  ExpiresActive on\n  ExpiresDefault \"access plus 1 month\"\n  ExpiresByType text/html \"access plus 0 seconds\"\n  ExpiresByType text/css \"access plus 1 year\"\n  ExpiresByType image/jpeg \"Access plus 1 month\"\n  ExpiresByType application/rss+xml \"access plus 1 hour\"\n  ExpiresByType image/png A604800\n  ExpiresByType image/png \"access plus 2 days 3 hours\"\n  <IfModule mod_headers.c>\n    Header append Cache-Control \"public\"\n  </IfModule>\n</IfModule>\nAddType image/x-icon .ico\n";
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", text);
    assert_eq!(rules.refused, []);
    assert_eq!(
        rules.cache,
        [("*.css".to_string(), YEAR_SECONDS), ("*.jpg".to_string(), 30 * 86_400), ("*.jpeg".to_string(), 30 * 86_400), ("*.png".to_string(), 2 * 86_400 + 3 * 3600)]
    );
    assert_eq!(rules.dropped.len(), 4, "{:?}", rules.dropped);
}

#[test]
fn denies_by_folder_and_by_files() {
    let mut rules = Rules::default();
    rules.read("php/.htaccess", "/php/", "Require local\n");
    rules.read(".htaccess", "/", "<Files \"config.php\">\n  Order allow,deny\n  Deny from all\n</Files>\n<FilesMatch \"\\.(ini|log|sql)$\">\n  Require all denied\n</FilesMatch>\nRequire all granted\n");
    rules.finish();
    assert_eq!(rules.deny, ["/php/*", "/config.php", "*.ini", "*.log", "*.sql"]);
    assert_eq!(rules.refused, []);
}

#[test]
fn page_maps_query_fronts_redirects_and_settings() {
    let text = "RewriteEngine On\nRewriteRule ^about/?$ about.php [L,NC]\nRewriteRule ^old\\.html$ /new.php [R=301,L]\nRedirect permanent /shop https://shop.example.test/\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteRule ^(.*)$ index.php?url=$1 [QSA,L]\nphp_flag short_open_tag on\nphp_value upload_max_filesize 20M\nDirectoryIndex index.php index.html\nErrorDocument 404 /404.php\n";
    let mut rules = Rules::default();
    rules.read("blog/.htaccess", "/blog/", text);
    assert_eq!(rules.refused, []);
    assert_eq!(rules.pages, [("/blog/about".to_string(), "/blog/about.php".to_string())]);
    assert_eq!(rules.redirects, [("/blog/old.html".to_string(), "/new.php".to_string(), 301), ("/shop".to_string(), "https://shop.example.test/".to_string(), 301)]);
    assert_eq!(rules.fronts, [Front { dir: "/blog/".into(), script: "/blog/index.php".into(), param: Some("url".into()) }]);
    assert_eq!(rules.ini, [("short_open_tag".to_string(), "on".to_string()), ("upload_max_filesize".to_string(), "20M".to_string())]);
    assert_eq!(rules.index, ["index.php", "index.html"]);
    assert_eq!(rules.not_found.as_deref(), Some("/404.php"));
}

/// Who runs first is for a folder or for a file as it was said, and never a plain setting.
#[test]
fn a_start_file_keeps_its_place_and_its_reach() {
    let text = "<IfModule mod_php5.c>\nphp_value auto_prepend_file /home/shop/a.php\n</IfModule>\n<Files login.php>\nphp_value Auto_Prepend_File None\n</Files>\nphp_admin_value auto_append_file \"/home/shop/b c.php\"\n";
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", text);
    rules.read("admin/.htaccess", "/admin/", "php_value auto_prepend_file guard.php\n");
    assert!(rules.ini.is_empty() && rules.refused.is_empty(), "{rules:?}");
    let line = |path: &str, line: usize, when: When, value: Value, reach: Reach| startfile::Line { path: path.into(), line, when, value, reach };
    assert_eq!(
        rules.starts,
        [
            line(".htaccess", 2, When::Before, Value::File("/home/shop/a.php".into()), Reach::Site),
            line(".htaccess", 5, When::Before, Value::Nothing, Reach::Part),
            line(".htaccess", 7, When::After, Value::File("/home/shop/b c.php".into()), Reach::Site),
            line("admin/.htaccess", 1, When::Before, Value::File("guard.php".into()), Reach::Part),
        ]
    );
}

#[test]
fn what_is_not_understood_is_refused_with_its_line() {
    let text = "RewriteCond %{HTTP_HOST} ^www\\.(.*)$ [NC]\nRewriteRule ^(.*)$ https://%1/$1 [R=301,L]\nRewriteRule ^(.*)$ index.php [L]\nAuthType Basic\nAddHandler application/x-httpd-php .html\nHeader set X-Powered-By \"me\"\nRewriteRule ^p/([0-9]+)$ page.php?id=$1 [L]\nRewriteCond %{REQUEST_FILENAME} !-f\n";
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", text);
    let places: Vec<&str> = rules.refused.iter().map(|note| note.place.as_str()).collect();
    assert_eq!(places, [".htaccess:2", ".htaccess:3", ".htaccess:4", ".htaccess:5", ".htaccess:6", ".htaccess:7", ".htaccess:8"]);
    assert!(rules.fronts.is_empty());
}

#[test]
fn a_refused_line_shows_its_directive_and_never_its_values() {
    let value = ["Zq", "8v", "Lm", "3x"].concat();
    let text = format!("SetEnv DB_PASS {value}\nphp_value mysql.default_password {value}\nphp_value mysqli.default_pw {value}\nAuthUserFile /srv/{value}\n");
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", &text);
    let places: Vec<&str> = rules.refused.iter().map(|note| note.place.as_str()).collect();
    assert_eq!(places, [".htaccess:1", ".htaccess:2", ".htaccess:3", ".htaccess:4"]);
    assert!(rules.ini.is_empty(), "{:?}", rules.ini);
    for note in &rules.refused {
        assert!(!note.text.contains(&value), "{}", note.place);
    }
    assert!(secret_setting("MySQL.Default_Password") && secret_setting("stripe_key") && !secret_setting("upload_max_filesize") && !secret_setting("short_open_tag"));
}

#[test]
fn headers_of_the_allow_list_are_kept_and_cache_control_in_files_is_a_cache_rule() {
    let text = "Header always set X-Frame-Options \"SAMEORIGIN\"\n<FilesMatch \"\\.(woff2|svg)$\">\nHeader set Cache-Control \"max-age=86400, public\"\n</FilesMatch>\nHeader unset ETag\nFileETag None\n";
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", text);
    assert_eq!(rules.refused, []);
    assert_eq!(rules.headers, [("/*".to_string(), "X-Frame-Options".to_string(), "SAMEORIGIN".to_string())]);
    assert_eq!(rules.cache, [("*.woff2".to_string(), 86_400), ("*.svg".to_string(), 86_400)]);
}

#[test]
fn durations_and_ttl_texts() {
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
    assert_eq!(expires_seconds(&words("access plus 1 week")), Some(7 * 86_400));
    assert_eq!(expires_seconds(&words("access plus 9 years")), Some(YEAR_SECONDS));
    assert_eq!(expires_seconds(&words("access plus 1 fortnight")), None);
    assert_eq!(expires_seconds(&["soon".to_string()]), None);
    assert_eq!(ttl_text(YEAR_SECONDS), "365d");
    assert_eq!(ttl_text(7200), "2h");
    assert_eq!(ttl_text(90), "90s");
}

/// The rows of one file, and the patterns for the proxy.
fn read(dir: &str, text: &str) -> Rules {
    let mut rules = Rules::default();
    rules.read(&format!("{}.htaccess", &dir[1..]), dir, text);
    rules.finish();
    rules
}

fn rows(rules: &Rules) -> Vec<(&str, Option<&str>, Effect)> {
    rules.access.iter().map(|row| (row.dir.as_str(), row.files.as_deref(), row.effect)).collect()
}

#[test]
fn a_denied_folder_with_exceptions_keeps_its_rule_and_the_router_knows_both() {
    let rules = read("/up/", "Order Deny,Allow\nDeny from all\n<FilesMatch \"\\.(jpe?g|png)$\">\n<IfModule !mod_authz_core.c>\nAllow from all\n</IfModule>\n<IfModule mod_authz_core.c>\nRequire all granted\n</IfModule>\n</FilesMatch>\n");
    assert_eq!(rules.refused, []);
    assert_eq!(rows(&rules), [("/up/", Some("\\.(jpe?g|png)$"), Effect::Allow), ("/up/", None, Effect::Deny)]);
    assert!(rules.deny.is_empty(), "the proxy has no exceptions, so it says nothing here: {:?}", rules.deny);
    assert!(!rules.leaves_alone("/up/", &["a.jpg"]) && rules.leaves_alone("/img/", &["a.jpg"]));
}

#[test]
fn the_rows_follow_order_allow_deny_and_require() {
    for (text, effect) in [
        ("Deny from all", Some(Effect::Deny)),
        ("Order allow,deny", Some(Effect::Deny)),
        ("Order allow,deny\nAllow from 10.0.0.1", Some(Effect::Deny)),
        ("Order allow,deny\nAllow from all", Some(Effect::Allow)),
        ("Order deny,allow\nDeny from all\nAllow from 10.0.0.1", Some(Effect::Deny)),
        ("Order deny,allow\nDeny from all\nAllow from all", Some(Effect::Allow)),
        ("Order allow,deny\nAllow from all\nDeny from 1.2.3.4", Some(Effect::Allow)),
        ("Require local", Some(Effect::Deny)),
        ("Require ip 10.0.0.0/8", Some(Effect::Deny)),
        ("Require all granted", Some(Effect::Allow)),
        ("Require all denied\nAllow from all", Some(Effect::Deny)),
        ("Options -Indexes", None),
    ] {
        let rules = read("/a/", text);
        assert_eq!(rules.access.first().map(|row| row.effect), effect, "{text}");
        assert_eq!(rules.refused, [], "{text}");
        assert_eq!(rules.deny.contains(&"/a/*".to_string()), effect == Some(Effect::Deny), "{text}");
    }
    assert!(read("/", "Deny from 1.2.3.4").dropped[0].text.contains("NOT kept out"));
}

#[test]
fn files_by_name_by_regular_expression_and_with_endings_of_archives() {
    let rules = read("/", "<FilesMatch \"\\.(bak|sql|ini|tar\\.gz)$\">\nDeny from all\n</FilesMatch>\n<Files ~ \"\\.(inc|log)$\">\nDeny from all\n</Files>\n<Files *.cfg>\nDeny from all\n</Files>\n<Files xmlrpc.php>\nDeny from all\n</Files>\n");
    assert_eq!(rules.refused, []);
    assert_eq!(rows(&rules).iter().map(|(_, files, _)| files.unwrap()).collect::<Vec<_>>(), ["\\.(bak|sql|ini|tar\\.gz)$", "\\.(inc|log)$", "^.*\\.cfg$", "^xmlrpc\\.php$"]);
    assert_eq!(rules.deny, ["*.inc", "*.log", "/xmlrpc.php"], "what the proxy can say; the router has all four");
    let rules = read("/up/", "<FilesMatch \"\\.php$\">\nDeny from all\n</FilesMatch>\n");
    assert!(rules.deny.is_empty(), "*.php would be for the whole site: {:?}", rules.deny);
    assert_eq!(read("/up/", "<FilesMatch \"\\.(php|phtml)$\">\nSetHandler none\n</FilesMatch>\n").access[0].effect, Effect::NoScripts);
    assert_eq!(read("/", "<Files a.php>\nDeny from all\n").refused.len(), 1, "a block without its end");
}

#[test]
fn what_would_be_lost_is_refused() {
    for text in [
        "AuthType Basic\nAuthName x\nAuthUserFile /srv/x\nRequire valid-user",
        "Require user anna",
        "Require not ip 1.2.3.4",
        "AddType application/x-httpd-php .html",
        "RewriteEngine On\nRewriteCond %{QUERY_STRING} evil\nRewriteRule .* - [F]",
        "<FilesMatch \"(a|b)+c\">\nHeader set X-Frame-Options DENY\n</FilesMatch>",
    ] {
        assert!(!read("/admin/", text).refused.is_empty(), "{text}");
    }
    assert_eq!(read("/", "AddHandler php5-script .php .phtml\n").refused, []);
}

#[test]
fn only_a_line_that_asks_for_a_password_is_a_sign_in() {
    for (text, sign_ins) in [
        ("AuthType Basic\nAuthName x\nAuthUserFile /srv/x\nRequire valid-user", 4),
        ("Require user anna", 1),
        ("Require group shop", 1),
        ("AuthType None\nRequire all granted", 0),
        ("Require all granted", 0),
        ("Require all denied", 0),
        ("Require ip 10.0.0.0/8", 0),
        ("<RequireAll>\nRequire all granted\nRequire not ip 1.2.3.4\nRequire not env bad_bot\n</RequireAll>", 0),
    ] {
        assert_eq!(read("/admin/", text).sign_ins.len(), sign_ins, "{text}");
    }
    assert_eq!(read("/", "AuthType None\nRequire all granted\n").refused, []);
}

#[test]
fn a_folder_without_scripts_and_rules_that_forbid() {
    let rules = read("/files/", "SetHandler Drupal_Security_Do_Not_Remove_See_SA_2006_006\nOptions None\nphp_flag engine off\n<IfModule !mod_rewrite.c>\nRedirectMatch 302 ^/$ /index.php/\n</IfModule>\nRequestHeader unset Proxy\nHeader onsuccess unset X-Content-Type-Options\n");
    assert_eq!((rules.refused.len(), rows(&rules)), (0, vec![("/files/", None, Effect::NoScripts)]), "{rules:?}");
    assert!(rules.ini.is_empty(), "engine = off for one folder is no setting of the whole site");
    let rules = read("/", "RewriteEngine On\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteCond %{REQUEST_URI} (.+)/$\nRewriteRule ^ %1 [L,R=301]\nRewriteRule ^secret\\.txt$ - [F]\nRewriteRule \\.sql\\.gz$ - [F,NC]\nRewriteRule (^\\.|/\\.) - [F]\n");
    assert_eq!(rules.refused, []);
    assert_eq!(rules.forbid, [("^secret\\.txt$", false), ("\\.sql\\.gz$", true), ("(^\\.|/\\.)", false)].map(|(regex, any_case)| Forbid::of("/", regex, any_case, false)));
    assert_eq!(rules.deny, ["/secret.txt"]);
    assert!(!rules.leaves_alone("/img/", &["a.png"]), "the proxy cannot say whether the regular expression is for a file in img/");
    assert!(read("/", "RewriteRule (^\\.|/\\.) - [F]\n").leaves_alone("/img/", &["a.png"]));
}

#[test]
fn the_stock_text_counts_as_a_whole() {
    let stock = "\\.(engine|inc)$";
    let with = |text: &str| {
        let mut rules = Rules { known: vec![stock], ..Rules::default() };
        rules.read(".htaccess", "/", &format!("<FilesMatch \"{text}\">\nRequire all denied\n</FilesMatch>\n"));
        rules.leaves_alone("/img/", &["list.csv"])
    };
    assert!(with(stock) && !with("\\.(engine|inc|csv)$") && !with("\\.(engine|inc)$|^list.*"));
}

#[test]
fn the_lines_that_usual_sites_have_are_no_refusal() {
    let wordpress = "# BEGIN WordPress\n<IfModule mod_rewrite.c>\nRewriteEngine On\nRewriteRule .* - [E=HTTP_AUTHORIZATION:%{HTTP:Authorization}]\nRewriteBase /\nRewriteRule ^index\\.php$ - [L]\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteRule . /index.php [L]\n</IfModule>\n# END WordPress\n";
    let rules = read("/", wordpress);
    assert_eq!(rules.refused, []);
    assert_eq!(rules.fronts, [Front { dir: "/".into(), script: "/index.php".into(), param: None }]);
    for line in [
        "AddHandler application/x-httpd-ea-php82 .php .php8 .phtml",
        "<IfModule LiteSpeed>\nCacheLookup on\nRewriteRule .* - [E=Cache-Control:no-cache]\nCacheKeyModify -qs:fbclid\n</IfModule>",
        "Header set Pragma \"public\"",
        "Header set X-UA-Compatible \"IE=edge\"",
        "ForceType text/html",
        "LimitRequestBody 10485760",
        "RewriteCond %{HTTP:X-Forwarded-Proto} !https\nRewriteRule ^(.*)$ https://%{HTTP_HOST}%{REQUEST_URI} [L,R=301]",
    ] {
        assert_eq!(read("/", line).refused, [], "{line}");
    }
    let rules = read("/wp-content/", "RewriteEngine On\nRewriteCond %{REQUEST_URI} \\.php$ [NC]\nRewriteRule .* - [F]\n");
    assert_eq!((rules.refused.len(), rules.forbid), (0, vec![Forbid::of("/wp-content/", "\\.php$", true, true)]));
    assert_eq!(read("/", "RewriteCond %{REQUEST_URI} !^/a\nRewriteRule .* - [F]").forbid, [Forbid { dir: "/".into(), regex: "^/a".into(), except: true, whole: true }]);
    // What closes something in the block for another server closes it here too.
    assert_eq!(read("/", "<IfModule LiteSpeed>\nRewriteRule ^intern/ - [F]\n</IfModule>").forbid, [Forbid::of("/", "^intern/", false, false)]);
    for kind in ["text/plain", "application/octet-stream"] {
        assert_eq!(rows(&read("/up/", &format!("AddType {kind} .php .phtml\n"))), [("/up/", None, Effect::NoScripts)], "{kind}");
    }
    for kind in ["text/plain", "application/octet-stream"] {
        assert_eq!(rows(&read("/up/", &format!("ForceType {kind}\n"))), [("/up/", None, Effect::NoScripts)], "{kind}");
    }
    assert_eq!(rows(&read("/up/", "<FilesMatch \"\\.ph(p|tml)$\">\nForceType text/plain\n</FilesMatch>\n")), [("/up/", Some("\\.ph(p|tml)$"), Effect::NoScripts)]);
    for line in ["ForceType text/html", "ForceType 'text/html; charset=UTF-8'", "AddType text/html .php", "AddType text/xml .php", "<Files \"feed.php\">\nForceType application/rss+xml\n</Files>"] {
        assert_eq!(rows(&read("/", &format!("{line}\n"))), [], "a script writes this type: {line}");
    }
    for line in ["RewriteCond %{REQUEST_URI} =/a\nRewriteRule .* - [F]", "<Files blog>\nForceType application/x-httpd-php\n</Files>", "<IfModule LiteSpeed>\nUnknownLine x\n</IfModule>", "RewriteCond %{HTTP_HOST} ^www\\.\nRewriteRule ^(.*)$ https://a.test/$1 [R=301,L]"] {
        assert_eq!(read("/", line).refused.len(), 1, "{line}");
    }
}

#[test]
fn a_set_of_signs_in_the_name_of_files() {
    assert_eq!(glob_regex("*.[Tt][Ss][!0-9]"), "^.*\\.[Tt][Ss][^0-9]$");
    assert_eq!(glob_regex("a[b"), "^a\\[b$");
    assert_eq!(glob_regex("[]x]?"), "^[\\]x].$");
}
