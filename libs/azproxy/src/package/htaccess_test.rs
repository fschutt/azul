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

#[test]
fn a_folder_that_allows_some_files_of_a_denied_folder_denies_its_scripts() {
    let mut rules = Rules::default();
    rules.read("plugins/a/.htaccess", "/plugins/a/", "Order Deny,Allow\nDeny from all\n<FilesMatch \"^(form(-x)?\\.js|a\\.css)$\">\n<IfModule !mod_authz_core.c>\nAllow from all\n</IfModule>\n<IfModule mod_authz_core.c>\nRequire all granted\n</IfModule>\n</FilesMatch>\n");
    assert_eq!((rules.refused.len(), rules.deny.len(), rules.quiet.as_slice()), (0, 0, &["/plugins/a/".to_string()][..]), "{rules:?}");
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", "<FilesMatch \"(a|b)+c\">\nRequire all denied\nRequire all denied\n</FilesMatch>\n");
    assert_eq!(rules.refused.len(), 1, "a pattern that denies files and is not read is refused once");
    assert!(rules.deny.is_empty() && rules.refused[0].place == ".htaccess:1");
}

#[test]
fn a_folder_without_scripts_and_lines_that_do_nothing() {
    let mut rules = Rules::default();
    rules.read("files/.htaccess", "/files/", "SetHandler Drupal_Security_Do_Not_Remove_See_SA_2006_006\nOptions None\nphp_flag engine off\n<IfModule !mod_rewrite.c>\nRedirectMatch 302 ^/$ /index.php/\n</IfModule>\nRequestHeader unset Proxy\nHeader onsuccess unset X-Content-Type-Options\n");
    assert_eq!(rules.refused, [], "{rules:?}");
    assert!(rules.quiet.iter().all(|dir| dir == "/files/") && !rules.quiet.is_empty() && rules.ini.is_empty(), "engine = off for one folder is no setting of the whole site");
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", "RewriteEngine On\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteCond %{REQUEST_URI} (.+)/$\nRewriteRule ^ %1 [L,R=301]\nRewriteRule ^secret\\.txt$ - [F]\nRewriteRule (^\\.|/\\.) - [F]\nRewriteCond %{QUERY_STRING} evil\nRewriteRule .* - [F]\n");
    assert_eq!(rules.refused.len(), 1, "a check of the query text of the owner is not lost without a word: {rules:?}");
    assert!(rules.hidden && rules.deny == ["/secret.txt"]);
}
