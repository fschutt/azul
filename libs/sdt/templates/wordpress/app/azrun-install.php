<?php
// Installs WordPress once. The job wp-install of sdt.toml runs this on the command line before the first version goes live, so that no
// visitor can reach the installer of WordPress. The admin gets a name and a password that are made here, and both go into the file
// /data/backup/admin-login.txt; the output names the file and prints neither value.
if (PHP_SAPI !== 'cli') {
    http_response_code(404);
    exit;
}

// WordPress ends a failed load with a page and the exit code 0, so the job ends with 1 unless it reaches its last line.
$finished = false;
register_shutdown_function(function () use (&$finished) {
    if (!$finished) {
        fwrite(STDERR, "the install did not finish\n");
        exit(1);
    }
});

// The folder of the database is exclusive: while this job runs, no request and no other job has the database open. SQLite locks the
// database in this engine with the folder <database>.lock, and a process that the runner ended leaves it behind, so the file that is here
// now is one of those and is removed (SQLite makes it as a folder).
$lock = rtrim((string) getenv('WP_DB_DIR'), '/') . '/.ht.sqlite.lock';
if (is_dir($lock) && rmdir($lock)) {
    echo "a lock that an ended process left on the database is removed\n";
}

define('WP_INSTALLING', true);
require __DIR__ . '/wp-load.php';
require_once ABSPATH . 'wp-admin/includes/upgrade.php';

// WordPress makes addresses with the post name only when the server rewrites them (Apache or nginx); azrun-router.php runs index.php for
// every path, so the site gets them once, and the owner can change them afterwards (the option azrun_permalinks says it was done).
function azrun_pretty_permalinks()
{
    global $wp_rewrite;
    if (get_option('azrun_permalinks') !== false) {
        return;
    }
    add_option('azrun_permalinks', '1', '', false);
    if (get_option('permalink_structure') === '') {
        $wp_rewrite->set_permalink_structure('/%postname%/');
        flush_rewrite_rules();
        echo "the addresses of the posts have the post name\n";
    }
}

if (is_blog_installed()) {
    azrun_pretty_permalinks();
    echo "WordPress is installed\n";
    $finished = true;
    exit(0);
}

$host = (string) parse_url((string) getenv('WP_HOME'), PHP_URL_HOST);
$title = (string) (getenv('WP_TITLE') ?: $host);
$email = (string) (getenv('WP_ADMIN_EMAIL') ?: 'admin@' . $host);
$name = 'owner-' . bin2hex(random_bytes(4));
$alphabet = 'abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789';
$password = '';
for ($at = 0; $at < 24; $at++) {
    $password .= $alphabet[random_int(0, strlen($alphabet) - 1)];
}

// The file is written first, so that a password that WordPress has taken is never lost. The folder of /data/backup is the folder that
// the runner made for the site, and the files in it get the mode that the umask of the runner gives.
$file = '/data/backup/admin-login.txt';
$text = 'url: ' . (string) getenv('WP_HOME') . "/wp-admin/\nuser: " . $name . "\npassword: " . $password . "\n";
if (file_put_contents($file, $text) !== strlen($text)) {
    fwrite(STDERR, "the login could not be written to $file, so WordPress is not installed\n");
    exit(1);
}

// No mail leaves the site.
add_filter('pre_wp_mail', '__return_true');

// The steps of wp_install() of WordPress, one after the other. wp_install() of the SQLite plugin is not called: it makes the tables with
// a second connection of its own (sqlite_make_db_sqlite()), which ends the engine with the error "uninitialized element". The tables
// are made here by make_db_current_silent(), as WordPress does.
wp_check_mysql_version();
wp_cache_flush();
make_db_current_silent();
foreach (['wp_version_check', 'wp_update_plugins', 'wp_update_themes'] as $hook) {
    wp_unschedule_hook($hook);
}
wp_schedule_event(time() + HOUR_IN_SECONDS, 'twicedaily', 'wp_version_check');
wp_schedule_event(time() + 1.5 * HOUR_IN_SECONDS, 'twicedaily', 'wp_update_plugins');
wp_schedule_event(time() + 2 * HOUR_IN_SECONDS, 'twicedaily', 'wp_update_themes');
populate_options();
populate_roles();
update_option('blogname', $title);
update_option('admin_email', $email);
update_option('blog_public', 1);
update_option('fresh_site', 1, false);
$url = wp_guess_url();
update_option('siteurl', $url);
$user_id = wp_create_user($name, $password, $email);
if (is_wp_error($user_id)) {
    fwrite(STDERR, 'the admin could not be made: ' . $user_id->get_error_message() . "\n");
    exit(1);
}
$user = new WP_User($user_id);
$user->set_role('administrator');
$user->user_url = $url;
wp_update_user($user);
wp_install_defaults($user_id);
wp_install_maybe_enable_pretty_permalinks();
azrun_pretty_permalinks();
flush_rewrite_rules();
wp_cache_flush();
do_action('wp_install', $user);

$account = get_user_by('login', $name);
if (!$account || !wp_check_password($password, $account->user_pass, $account->ID)) {
    fwrite(STDERR, "WordPress is installed, but the password in $file does not open the account\n");
    exit(1);
}
echo 'WordPress ' . get_bloginfo('version') . " is installed; the login of the admin is in $file\n";
$finished = true;
