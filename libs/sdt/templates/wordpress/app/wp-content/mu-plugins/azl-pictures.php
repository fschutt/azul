<?php
/**
 * Plugin Name: Azl Pictures
 * Description: Makes a WebP copy of each uploaded picture. The app runner sends it at the address of the picture to browsers that know WebP.
 * License: GPL-2.0-or-later
 * License URI: https://www.gnu.org/licenses/gpl-2.0.html
 */

if (!defined('ABSPATH')) {
    exit;
}

// The copies are made by the cron job of the site, never while somebody waits. The pictures stay as they are.
// The mark of an upload says what became of its files; "begun" stays when PHP stopped in the middle of it.
const AZL_PICTURES_MARK = '_azl_pictures';

enum AzlPicture: string
{
    case Made = 'made';
    case AlreadyMade = 'already made';
    case NotSmaller = 'not smaller';
    case TooLarge = 'left: too large';
    case Colours = 'left: colours beyond sRGB';
    case Moves = 'left: moves';
    case Turned = 'left: a note in the file may turn it';
    case Missing = 'left: the file is not there';
    case NotUnderstood = 'not understood';
    case Failed = 'failed';
}

add_filter('wp_generate_attachment_metadata', function ($meta, $id) {
    delete_post_meta($id, AZL_PICTURES_MARK);
    wp_schedule_single_event(time(), 'azl_pictures_new');
    return $meta;
}, 99, 2);

add_action('init', function () {
    if (!wp_next_scheduled('azl_pictures')) {
        wp_schedule_event(time(), 'hourly', 'azl_pictures');
    }
});

add_action('azl_pictures', 'azl_pictures_run');
add_action('azl_pictures_new', 'azl_pictures_run');

add_action('delete_attachment', function ($id) {
    foreach (azl_pictures_files($id) as $name) {
        wp_delete_file(azl_pictures_copy($name));
    }
});

function azl_pictures_copy(string $name): string
{
    return wp_get_upload_dir()['basedir'] . '/.azl-pic/webp/' . $name;
}

// The files that pages show of one picture, below the folder of the uploads.
function azl_pictures_files(int $id): array
{
    $main = (string) get_post_meta($id, '_wp_attached_file', true);
    if ($main === '' || validate_file($main) !== 0) {
        return [];
    }
    $folder = dirname($main) === '.' ? '' : dirname($main) . '/';
    $meta = wp_get_attachment_metadata($id);
    $names = [$main];
    foreach (is_array($meta) ? ($meta['sizes'] ?? []) : [] as $size) {
        $names[] = $folder . wp_basename((string) ($size['file'] ?? ''));
    }
    return array_values(array_unique(preg_grep('/\.(jpe?g|png)$/i', $names)));
}

function azl_pictures_run(): void
{
    if (!function_exists('imagewebp')) {
        error_log('azl-pictures: this PHP cannot write WebP, uploaded pictures get no copies');
        return;
    }
    $end = microtime(true) + 25;
    $ids = get_posts([
        'post_type' => 'attachment',
        'post_status' => 'any',
        'post_mime_type' => ['image/jpeg', 'image/png'],
        'meta_query' => [['key' => AZL_PICTURES_MARK, 'compare' => 'NOT EXISTS']],
        'numberposts' => 50,
        'orderby' => 'ID',
        'order' => 'DESC',
        'fields' => 'ids',
        'suppress_filters' => true,
    ]);
    $all = [];
    $stopped = null;
    foreach ($ids as $id) {
        // The mark comes first: a picture that stops PHP is not tried again and does not hold up the others.
        update_post_meta($id, AZL_PICTURES_MARK, 'begun');
        $marks = [];
        foreach (azl_pictures_files($id) as $name) {
            $full = file_exists(wp_get_upload_dir()['basedir'] . '/.azrun-full');
            if ($full || microtime(true) > $end) {
                delete_post_meta($id, AZL_PICTURES_MARK);
                if (!$full) {
                    wp_schedule_single_event(time() + 60, 'azl_pictures_new');
                }
                $stopped = $full ? 'the folder of the uploads is full' : 'the rest is made in a minute';
                break 2;
            }
            $marks[] = azl_pictures_make($name)->value;
        }
        update_post_meta($id, AZL_PICTURES_MARK, azl_pictures_counts($marks));
        array_push($all, ...$marks);
    }
    if ($all || $stopped) {
        error_log('azl-pictures: ' . azl_pictures_counts($all) . ($stopped ? "; $stopped" : ''));
    }
}

function azl_pictures_counts(array $marks): string
{
    $parts = [];
    foreach (array_count_values($marks) as $mark => $count) {
        $parts[] = "$count $mark";
    }
    return $parts ? implode(', ', $parts) : 'no pictures';
}

function azl_pictures_make(string $name): AzlPicture
{
    $from = wp_get_upload_dir()['basedir'] . '/' . $name;
    $to = azl_pictures_copy($name);
    if (!is_file($from)) {
        return AzlPicture::Missing;
    }
    // The copy gets the time of the picture that it was made of, taken before the picture is read: one that is replaced meanwhile has another.
    $time = filemtime($from);
    if (is_file($to) && filemtime($to) === $time) {
        return AzlPicture::AlreadyMade;
    }
    $info = @getimagesize($from);
    $bytes = $info ? file_get_contents($from) : false;
    if (!$info || $bytes === false) {
        return AzlPicture::NotUnderstood;
    }
    if ($info[0] * $info[1] > 24000000) {
        return AzlPicture::TooLarge;
    }
    $jpeg = $info[2] === IMAGETYPE_JPEG;
    // What the copy would lose: colours beyond sRGB, movement, and a turn that the file only names.
    $head = substr($bytes, 0, 262144);
    if (str_contains($head, $jpeg ? 'ICC_PROFILE' : 'iCCP') && !str_contains($head, 'sRGB')) {
        return AzlPicture::Colours;
    }
    if (str_contains($head, 'acTL')) {
        return AzlPicture::Moves;
    }
    if ($jpeg && str_contains($head, "Exif\0\0")) {
        $notes = function_exists('exif_read_data') ? @exif_read_data($from) : false;
        if ($notes === false || (int) ($notes['Orientation'] ?? 1) > 1) {
            return AzlPicture::Turned;
        }
    }
    $picture = @imagecreatefromstring($bytes);
    if (!$picture) {
        return AzlPicture::NotUnderstood;
    }
    imagepalettetotruecolor($picture);
    imagealphablending($picture, false);
    imagesavealpha($picture, true);
    // Nobody is given a file that ends with .part; the next try writes over it.
    $part = $to . '.part';
    if (!wp_mkdir_p(dirname($to)) || !imagewebp($picture, $part, $jpeg ? 90 : IMG_WEBP_LOSSLESS)) {
        return AzlPicture::Failed;
    }
    if (filesize($part) * 10 > strlen($bytes) * 9) {
        unlink($part);
        return AzlPicture::NotSmaller;
    }
    return $time !== false && touch($part, $time) && rename($part, $to) ? AzlPicture::Made : AzlPicture::Failed;
}
