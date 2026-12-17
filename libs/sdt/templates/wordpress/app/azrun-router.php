<?php
// The router of php -S for this site. A file that is not PHP is served as it is, a PHP file runs at its own path, and every other
// path runs index.php with the address of the request unchanged, as WordPress needs it for its permalinks.
$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
$path = is_string($path) ? rawurldecode($path) : '/';
// The uploads are in a folder of the site that stays when a new version is served (/data/uploads): it answers /wp-content/uploads/.
if (strncmp($path, '/wp-content/uploads/', 20) === 0) {
    $upload = realpath('/data/uploads/' . substr($path, 20));
    if ($upload !== false && strncmp($upload, '/data/uploads/', 14) === 0 && is_file($upload)) {
        if (preg_match('/\.(php\d?|phtml|phar)$/i', $upload) === 1) {
            http_response_code(403);
            exit;
        }
        $types = ['png' => 'image/png', 'jpg' => 'image/jpeg', 'jpeg' => 'image/jpeg', 'gif' => 'image/gif', 'webp' => 'image/webp', 'avif' => 'image/avif', 'ico' => 'image/x-icon', 'pdf' => 'application/pdf', 'txt' => 'text/plain; charset=utf-8', 'mp4' => 'video/mp4', 'webm' => 'video/webm', 'mp3' => 'audio/mpeg', 'ogg' => 'audio/ogg', 'wav' => 'audio/wav', 'zip' => 'application/zip'];
        header('Content-Type: ' . ($types[strtolower(pathinfo($upload, PATHINFO_EXTENSION))] ?? 'application/octet-stream'));
        header('X-Content-Type-Options: nosniff');
        header('Content-Length: ' . filesize($upload));
        readfile($upload);
        exit;
    }
}
$file = realpath('/app' . $path);
if ($file !== false && strncmp($file, '/app', 4) === 0) {
    if (is_dir($file) && (is_file($file . '/index.php') || is_file($file . '/index.html'))) {
        return false;
    }
    if (is_file($file)) {
        $private = preg_match('#^/app/wp-content/(uploads|database)/#', $file) === 1
            || (strncmp($file, '/app/wp-includes/', 17) === 0 && basename($file) !== 'wp-tinymce.php');
        if ($private && substr($file, -4) === '.php') {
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
