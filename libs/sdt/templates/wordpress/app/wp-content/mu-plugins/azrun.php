<?php
/**
 * Plugin Name: Azrun
 * Description: The settings of this site for its app runner: the folder of the uploads, the file types, and the signal that tells the proxy a page changed.
 * License: GPL-2.0-or-later
 * License URI: https://www.gnu.org/licenses/gpl-2.0.html
 */

if (!defined('ABSPATH')) {
    exit;
}

// The files of a version cannot be written, so the uploads go to the folder that stays between versions.
add_filter('upload_dir', function ($dirs) {
    $base = rtrim((string) getenv('WP_UPLOADS_DIR'), '/');
    $url = rtrim((string) getenv('WP_HOME'), '/') . '/wp-content/uploads';
    $sub = $dirs['subdir'];
    return array_merge($dirs, ['path' => $base . $sub, 'url' => $url . $sub, 'basedir' => $base, 'baseurl' => $url, 'error' => false]);
});

// The file types that can be uploaded.
add_filter('upload_mimes', function () {
    return [
        'jpg|jpeg|jpe' => 'image/jpeg',
        'png' => 'image/png',
        'gif' => 'image/gif',
        'webp' => 'image/webp',
        'avif' => 'image/avif',
        'pdf' => 'application/pdf',
        'mp4' => 'video/mp4',
        'webm' => 'video/webm',
        'mp3' => 'audio/mpeg',
        'ogg' => 'audio/ogg',
        'txt' => 'text/plain',
    ];
});

// The runner writes this file when the folder of the uploads is over its quota.
add_filter('wp_handle_upload_prefilter', function ($file) {
    if (file_exists(rtrim((string) getenv('WP_UPLOADS_DIR'), '/') . '/.azrun-full')) {
        $file['error'] = 'The folder of the uploads is full.';
    }
    return $file;
});

add_filter('xmlrpc_enabled', '__return_false');
add_filter('pings_open', '__return_false');

// A visitor who is not logged in cannot list the users.
add_filter('rest_endpoints', function ($endpoints) {
    if (!is_user_logged_in()) {
        foreach (array_keys($endpoints) as $route) {
            if (strpos($route, '/wp/v2/users') === 0) {
                unset($endpoints[$route]);
            }
        }
    }
    return $endpoints;
});

// A page changed: write a line to the purge file, which the proxy reads to drop the answers it keeps.
function azrun_purge($what)
{
    $dir = '/data/cache';
    if (is_dir($dir) && is_writable($dir)) {
        file_put_contents($dir . '/purge', $what . "\n", FILE_APPEND | LOCK_EX);
    }
}

foreach (['save_post', 'deleted_post', 'trashed_post', 'comment_post', 'edit_comment', 'delete_comment', 'switch_theme', 'wp_update_nav_menu', 'customize_save_after', 'update_option_blogname', 'update_option_blogdescription'] as $azrun_hook) {
    add_action($azrun_hook, function () {
        azrun_purge('all');
    });
}
