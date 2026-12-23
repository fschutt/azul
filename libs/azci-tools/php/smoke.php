<?php
// smoke.php: what the row `php` of tools.json asks of the package before it goes into the store. The last line is "done".
$bad = [];
$want = ['Core', 'date', 'libxml', 'openssl', 'pcre', 'sqlite3', 'zlib', 'ctype', 'curl', 'dom', 'fileinfo', 'filter', 'ftp', 'gd', 'hash', 'iconv', 'intl', 'json', 'mbstring', 'SPL', 'PDO', 'session', 'posix', 'exif', 'bcmath', 'standard',
    'SimpleXML', 'pdo_sqlite', 'Phar', 'random', 'Reflection', 'soap', 'sodium', 'tokenizer', 'xml', 'xmlreader', 'xmlwriter', 'zip', 'igbinary', 'imagick', 'mysqlnd', 'mysqli', 'pdo_mysql', 'pgsql', 'pdo_pgsql', 'Zend OPcache'];
foreach (array_diff($want, get_loaded_extensions()) as $gone) { $bad[] = "no extension $gone"; }
if (str_contains(OPENSSL_VERSION_TEXT, 'dev')) { $bad[] = OPENSSL_VERSION_TEXT; }
// PHP's own memory manager: without it a page takes half as long again
ob_start(); phpinfo(INFO_GENERAL); if (!preg_match('/Zend Memory Manager => enabled/', ob_get_clean())) { $bad[] = 'the memory manager is off'; }
// a second handle on a locked file has to wait
$file = tempnam(sys_get_temp_dir(), 'smoke'); $one = fopen($file, 'c+'); $two = fopen($file, 'c+');
if (!flock($one, LOCK_EX) || flock($two, LOCK_EX | LOCK_NB)) { $bad[] = 'flock does not hold inside one process'; }
fclose($one); fclose($two); unlink($file);
// an empty name is no file: chmod must not take the current folder for it
mkdir($file); chdir($file); if (@chmod('', 0) || (fileperms($file) & 0777) === 0) { $bad[] = 'chmod with an empty name'; } chdir('/'); rmdir($file);
// a sort that spills to a file: SQLite's temporary files (wasix-org/php issue 22 of the package before)
$db = new PDO('sqlite::memory:'); $db->exec('PRAGMA temp_store = FILE'); $db->exec('PRAGMA cache_size = 2'); $db->exec('CREATE TABLE t(x)');
$db->exec('WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM c WHERE i<20000) INSERT INTO t SELECT randomblob(200) FROM c');
if (count($db->query('SELECT x FROM t ORDER BY x')->fetchAll()) !== 20000) { $bad[] = 'the sort of SQLite'; }
// a fiber stops in the middle, a second one runs meanwhile, both go on, one of them deep in calls
$deep = function (int $n) use (&$deep) { return $n ? $deep($n - 1) + 1 : Fiber::suspend('deep'); };
$one = new Fiber(fn($x) => Fiber::suspend($x * 2) + 1); $two = new Fiber(fn() => $deep(200));
if ($one->start(4) !== 8 || $two->start() !== 'deep' || $one->resume(10) !== null || $one->getReturn() !== 11 || $two->resume(1) !== null || $two->getReturn() !== 201) { $bad[] = 'fibers'; }
// language, 64 bits, pictures
if ((new NumberFormatter('de_DE', NumberFormatter::DECIMAL))->format(1234.5) !== '1.234,5') { $bad[] = 'the tables of ICU'; }
if (PHP_INT_SIZE !== 8 || intdiv(PHP_INT_MAX, 3) !== 3074457345618258602) { $bad[] = 'whole numbers have no 64 bits'; }
if (array_diff(['GIF', 'JPEG', 'PNG', 'WEBP'], Imagick::queryFormats())) { $bad[] = 'the picture formats'; }
if (array_intersect(['MSL', 'MVG', 'MSVG', 'SVG', 'PS', 'EPS', 'PDF', 'URL', 'HTTPS', 'TEXT', 'PICT'], Imagick::queryFormats())) { $bad[] = 'picture formats that are programs or read other files'; }
if (Imagick::getResourceLimit(Imagick::RESOURCETYPE_MEMORY) != 512 * 1024 * 1024) { $bad[] = 'the limits of ImageMagick'; }
echo implode("\n", $bad), $bad ? "\n" : '', $bad ? 'bad' : 'done', "\n"; exit($bad ? 1 : 0);
