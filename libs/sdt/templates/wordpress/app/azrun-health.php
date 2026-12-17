<?php
// The health check of the app runner: it loads WordPress without its plugins and themes, reads one row of the database and prints ok.
// It answers before the installer of WordPress has run.
define('SHORTINIT', true);
require __DIR__ . '/wp-load.php';
global $wpdb;
header('Content-Type: text/plain; charset=utf-8');
header('Cache-Control: no-store');
if (isset($wpdb) && (string) $wpdb->get_var('SELECT 1') === '1') {
    echo "ok\n";
} else {
    http_response_code(500);
    echo "the database does not answer\n";
}
