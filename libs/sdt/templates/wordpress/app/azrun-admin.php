<?php
// Tasks for the owner of the site, run on the command line inside the app:
//   php azrun-admin.php list-users
//   php azrun-admin.php reset-password USER NEW-PASSWORD
if (PHP_SAPI !== 'cli') {
    http_response_code(404);
    exit;
}
require __DIR__ . '/wp-load.php';
$command = $argv[1] ?? '';
if ($command === 'list-users') {
    foreach (get_users() as $user) {
        echo $user->user_login . ' ' . $user->user_email . "\n";
    }
} elseif ($command === 'reset-password' && isset($argv[2], $argv[3])) {
    $user = get_user_by('login', $argv[2]);
    if (!$user) {
        fwrite(STDERR, 'there is no user ' . $argv[2] . "\n");
        exit(1);
    }
    wp_set_password($argv[3], $user->ID);
    echo 'the password of ' . $argv[2] . " is changed\n";
} else {
    fwrite(STDERR, "the commands are list-users and reset-password USER NEW-PASSWORD\n");
    exit(2);
}
