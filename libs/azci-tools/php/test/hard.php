<?php
// hard.php ?what=NAME: one request that asks at once for far more than twice its memory_limit, in functions where PHP 8.3.38 itself ends the process. The request has to get PHP's error, the process has to live
// and to answer the next request right. No name: the list. ?what=right: an answer that uses much of the memory again
ini_set('memory_limit', '128M'); ini_set('display_errors', '1'); ini_set('html_errors', '0');
$c = ['sprintf' => fn() => sprintf('%0600000000d', 1), 'random_bytes' => fn() => random_bytes(600000000), 'openssl' => fn() => openssl_random_pseudo_bytes(600000000), 'hash_pbkdf2' => fn() => hash_pbkdf2('md5', 'a', 'b', 1, 600000000),
  'serialize' => fn() => serialize(array_fill(0, 60, str_repeat('x', 10000000))), 'sqlite' => fn() => (new PDO('sqlite::memory:'))->query('select zeroblob(600000000)')->fetchAll(), 'fgetcsv' => fn() => fgetcsv(fopen('php://memory', 'r'), PHP_INT_MAX - 1),
  'str_repeat' => fn() => str_repeat('x', 600000000), 'gd' => fn() => imagecreatetruecolor(30000, 30000), 'many small ones' => function () { $a = []; while (true) $a[] = str_repeat('x', 1000); },
  'in a fiber' => fn() => (new Fiber(fn() => random_bytes(600000000)))->start(), 'while an error is handled' => function () { set_error_handler(fn() => random_bytes(600000000)); echo $nothing; },
  'in a buffer' => function () { ob_start(fn($b) => $b . random_bytes(600000000)); echo 'x'; ob_end_flush(); }, 'in a session' => function () { session_start(); $_SESSION['a'] = 1; random_bytes(600000000); }, 'at the end' => function () { register_shutdown_function(fn() => random_bytes(600000000)); },
  'right' => function () { $s = serialize(range(1, 200000)); echo 'right ', md5($s), ' ', count(unserialize($s)), ' ', memory_get_usage() < 60000000 ? 'little memory' : memory_get_usage(); }];
if (!isset($_GET['what'])) { echo implode("\n", array_diff(array_keys($c), ['right'])), "\n"; exit; }
register_shutdown_function(function () { echo ' | the end ran'; }); $c[$_GET['what']]();
