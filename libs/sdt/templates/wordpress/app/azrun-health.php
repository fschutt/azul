<?php
// The health check of the app runner: PHP runs, the files of the site are there and the folder of the database can be written. It answers
// before the installer of WordPress has run. It does not open the database: a process of the engine that has opened the database file
// keeps the size that the file had then, and answers "database disk image is malformed" when another process (the job wp-install) has
// made the file larger, until the process starts again.
header('Content-Type: text/plain; charset=utf-8');
header('Cache-Control: no-store');
$folder = rtrim((string) getenv('WP_DB_DIR'), '/');
if (is_file(__DIR__ . '/wp-load.php') && $folder !== '' && is_dir($folder) && is_writable($folder)) {
    echo "ok\n";
} else {
    http_response_code(500);
    echo "the folder of the database cannot be written\n";
}
