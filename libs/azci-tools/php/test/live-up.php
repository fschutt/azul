<?php
// live-up.php: the page behind the upload and the counter of the session
if (isset($_GET['count'])) { session_start(); $_SESSION['n'] = ($_SESSION['n'] ?? 0) + 1; usleep(2000); echo $_SESSION['n']; exit; }
if (isset($_GET['limit'])) { ini_set('memory_limit', '64M'); $a = []; while (true) $a[] = str_repeat('x', 100000); }
$f = $_FILES['f'] ?? null; echo json_encode($f ? [$f['error'], $f['size'], hash_file('sha256', $f['tmp_name']), move_uploaded_file($f['tmp_name'], sys_get_temp_dir() . '/moved'), filesize(sys_get_temp_dir() . '/moved')] : ['no file', $_SERVER['REQUEST_METHOD']]), ' peak ', round(memory_get_peak_usage(true) / 1048576), " MiB\n";
