<?php
// A copy of the database for the app runner. Run on the command line by the jobs db-backup and db-snapshot of azproxy.json:
//   php azrun-backup.php keep=14          a copy named db-DATE, and the 14 newest copies stay
//   php azrun-backup.php snapshot keep=3  a copy named snapshot-DATE, and the 3 newest stay
if (PHP_SAPI !== 'cli') {
    http_response_code(404);
    exit;
}
$keep = 14;
$prefix = 'db-';
foreach (array_slice($argv, 1) as $argument) {
    if ($argument === 'snapshot') {
        $prefix = 'snapshot-';
    } elseif (strpos($argument, 'keep=') === 0) {
        $keep = max(1, (int) substr($argument, 5));
    }
}
$database = rtrim((string) getenv('WP_DB_DIR'), '/') . '/.ht.sqlite';
$folder = '/data/backup';
if ((string) getenv('AZL_DB_HOST') !== '') {
    echo "the database of this site is on another server, and this job copies the SQLite file only\n";
    exit(0);
}
if (!is_file($database)) {
    echo "there is no database yet\n";
    exit(0);
}
$target = $folder . '/' . $prefix . gmdate('Ymd-His') . '.sqlite';
try {
    $pdo = new PDO('sqlite:' . $database);
    $pdo->exec("VACUUM INTO '" . str_replace("'", "''", $target) . "'");
} catch (Exception $error) {
    fwrite(STDERR, 'the copy failed: ' . $error->getMessage() . "\n");
    exit(1);
}
$copies = glob($folder . '/' . $prefix . '*.sqlite');
sort($copies);
foreach (array_slice($copies, 0, max(0, count($copies) - $keep)) as $old) {
    unlink($old);
}
echo 'wrote ' . $target . "\n";
