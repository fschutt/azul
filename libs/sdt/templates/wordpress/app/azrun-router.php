<?php
// The router of php -S for this site. A file that is not PHP is served as it is, a PHP file runs at its own path, and every other
// path runs index.php with the address of the request unchanged, as WordPress needs it for its permalinks.
// Not parse_url(): it reads `//config.inc` as the name of a host, and the server would send the file.
$path = rawurldecode(substr($_SERVER['REQUEST_URI'], 0, strcspn($_SERVER['REQUEST_URI'], '?#')));
$file = realpath('/app' . $path);
if ($file !== false && ($file === '/app' || str_starts_with($file, '/app/'))) {
    // For a folder the PHP server answers with the index file in it, so the rules below are asked about that file.
    foreach (is_dir($file) ? ['/index.php', '/index.html'] : [] as $index) {
        if (is_file($file . $index)) {
            $file = realpath($file . $index);
            break;
        }
    }
    if (is_file($file)) {
        // The PHP server would send the source of these as text.
        if (preg_match('#\.(php[3-9s]|phtml|pht|phar|inc)$|~$|\.(bak|old|orig|save?|sw[op])$#i', $file) === 1) {
            http_response_code(403);
            exit;
        }
        $private = preg_match('#^/app/wp-content/(uploads|database)/#', $file) === 1
            || (str_starts_with($file, '/app/wp-includes/') && basename($file) !== 'wp-tinymce.php');
        // In any case of its letters: the PHP server runs shell.PHP too.
        if ($private && preg_match('#\.php$#i', $file) === 1) {
            http_response_code(403);
            exit;
        }
        return false;
    }
}
$_SERVER['SCRIPT_NAME'] = '/index.php';
$_SERVER['PHP_SELF'] = '/index.php';
$_SERVER['SCRIPT_FILENAME'] = '/app/index.php';
require '/app/index.php';
