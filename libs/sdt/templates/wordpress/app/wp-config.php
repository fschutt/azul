<?php
// The settings of this WordPress site. Every value comes from the environment that [run.env] in sdt.toml sets; the file holds no
// password and no key.

define('WP_HOME', (string) getenv('WP_HOME'));
define('WP_SITEURL', (string) getenv('WP_HOME'));
define('WP_ENVIRONMENT_TYPE', (string) (getenv('WP_ENVIRONMENT_TYPE') ?: 'production'));

// The proxy sets these two headers for the request it sends on.
if (($_SERVER['HTTP_X_FORWARDED_PROTO'] ?? '') === 'https') {
    $_SERVER['HTTPS'] = 'on';
}
if (!empty($_SERVER['HTTP_X_FORWARDED_FOR'])) {
    $_SERVER['REMOTE_ADDR'] = trim(explode(',', $_SERVER['HTTP_X_FORWARDED_FOR'])[0]);
}
// A job that runs on the command line has no request: it takes the host from WP_HOME.
if (PHP_SAPI === 'cli' && empty($_SERVER['HTTP_HOST'])) {
    $_SERVER['HTTP_HOST'] = (string) parse_url((string) getenv('WP_HOME'), PHP_URL_HOST);
}

// The database is a file in a folder that stays between versions (the SQLite Database Integration plugin reads these two names).
define('FQDBDIR', rtrim((string) getenv('WP_DB_DIR'), '/') . '/');
define('FQDB', FQDBDIR . '.ht.sqlite');
define('DB_NAME', 'sqlite');
define('DB_USER', '');
define('DB_PASSWORD', '');
define('DB_HOST', '');
define('DB_CHARSET', 'utf8');
define('DB_COLLATE', '');

// The eight keys and salts are made from the one secret WP_SECRET, each under its own name.
$azrun_secret = (string) getenv('WP_SECRET');
foreach (['AUTH_KEY', 'SECURE_AUTH_KEY', 'LOGGED_IN_KEY', 'NONCE_KEY', 'AUTH_SALT', 'SECURE_AUTH_SALT', 'LOGGED_IN_SALT', 'NONCE_SALT'] as $azrun_name) {
    define($azrun_name, hash_hmac('sha256', $azrun_name, $azrun_secret));
}
unset($azrun_secret, $azrun_name);

$table_prefix = 'wp_';

define('WP_DEBUG', false);
define('DISALLOW_FILE_MODS', true);
define('AUTOMATIC_UPDATER_DISABLED', true);
define('WP_AUTO_UPDATE_CORE', false);
define('DISABLE_WP_CRON', true);
define('DISALLOW_UNFILTERED_HTML', true);
define('WP_HTTP_BLOCK_EXTERNAL', true);
define('WP_ACCESSIBLE_HOSTS', '');

if (!defined('ABSPATH')) {
    define('ABSPATH', __DIR__ . '/');
}
require_once ABSPATH . 'wp-settings.php';
