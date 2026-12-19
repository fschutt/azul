<?php
// The smallest repro of "RuntimeError: uninitialized element" in php/php-64 8.3.2102 (SQLite 3.48.0, SQLITE_WASI):
// any SQLite temp file on disk. Here a sort that spills to a temp file. Stock webc: trap, exit 45. Patched webc: "done".
// run: wasmer run --volume $PWD:/m php.webc --entrypoint php -- /m/repro.php
$db = new PDO('sqlite::memory:');
$db->exec('PRAGMA temp_store = FILE');
$db->exec('PRAGMA cache_size = 2');
$db->exec('CREATE TABLE t(x)');
$db->exec('WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM c WHERE i<20000) INSERT INTO t SELECT randomblob(200) FROM c');
$db->query('SELECT x FROM t ORDER BY x')->fetchAll();
echo "done\n";
