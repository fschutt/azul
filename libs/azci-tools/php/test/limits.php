<?php
// limits.php: what is too large or too deep gives an error, and nothing is written where it does not belong
function say(string $what, $got) { echo $what, ': ', is_string($got) ? $got : json_encode($got), "\n"; }
function may(callable $f) { try { return $f(); } catch (Throwable $e) { return get_class($e) . ' ' . preg_replace('/\d+ bytes/', 'N bytes', substr($e->getMessage(), 0, 70)); } }
foreach (['php://memory', 'php://temp'] as $n) {
  $m = fopen($n, 'w+'); fwrite($m, '0123456789abcdef');
  $r = [fseek($m, 4294967280), @fwrite($m, str_repeat('X', 32)), fseek($m, 0), stream_get_contents($m) === '0123456789abcdef' . str_repeat('X', 32) ?: 'other'];
  $m = fopen($n, 'w+'); fwrite($m, '0123456789abcdef'); foreach ([[4294967296, SEEK_SET], [4294967296, SEEK_CUR], [4294967296, SEEK_END], [2147483647, SEEK_END], [-17, SEEK_END], [-1, SEEK_SET]] as [$o, $w]) $r[] = fseek($m, $o, $w);
  $r[] = fseek($m, 20); $r[] = ftell($m); $r[] = fwrite($m, 'Y'); rewind($m); $r[] = bin2hex(substr(stream_get_contents($m), 14)); say("$n beyond 4 GiB", $r);
}
$f = tempnam(sys_get_temp_dir(), 'l'); file_put_contents($f, 'twelve bytes'); $h = fopen($f, 'r+');
say('ftruncate to 3 GB', [@ftruncate($h, 3000000000), error_get_last()['message'] ?? '', fstat($h)['size']]); say('ftruncate to 6', [ftruncate($h, 6), fstat($h)['size']]);
$s = new SplFileObject($f, 'r+'); error_clear_last(); say('SplFileObject to 5 GB', [@$s->ftruncate(5000000000), error_get_last() !== null, $s->fstat()['size']]); unlink($f);
// A recursion through functions of C needs the stack; one of PHP alone does not
$depth = 0; $deep = function ($x) use (&$deep, &$depth) { $depth++; return array_map($deep, [$x]); };
$sort = function ($a, $b) use (&$sort, &$depth) { $depth++; $l = [1, 2]; usort($l, $sort); return 0; };
$end = function (callable $f) use (&$depth) { $depth = 0; $r = may($f); return [$r, $depth > 500 ? 'deep enough' : $depth]; };
say('array_map in itself', $end(fn() => $deep(1))); say('usort in itself', $end(fn() => $sort(1, 2)));
class S { public $n; function __serialize(): array { global $depth; $depth++; return [serialize(new S)]; } } say('serialize in itself', $end(fn() => serialize(new S)));
if (!isset($_GET['fibers'])) {   // ?fibers=no: without them
  say('in a fiber', $end(function () use ($deep) { (new Fiber(fn() => $deep(1)))->start(); }));
  say('in a fiber, caught there', $end(function () use ($deep) { $f = new Fiber(fn() => may(fn() => $deep(1))); $f->start(); return $f->getReturn(); }));
  say('fibers after it', may(function () { $s = 0; for ($i = 0; $i < 50; $i++) { $f = new Fiber(function ($x) { $y = Fiber::suspend($x + 1); return $y * 2; }); $s += $f->start($i); $f->resume($i); $s += $f->getReturn(); } return $s; }));
}
$plain = function (int $n) use (&$plain) { return $n ? 1 + $plain($n - 1) : 0; }; say('100000 calls of PHP alone', $plain(100000)); say('1000 deep through array_map', may(function () { $f = function ($n) use (&$f) { return $n ? array_map($f, [$n - 1]) : 'end'; }; $r = $f(1000); $d = 0; while (is_array($r)) { $r = $r[0]; $d++; } return [$d, $r]; }));
say('a pattern that backtracks', [preg_match('/^(a+)+$/', str_repeat('a', 60) . 'b'), preg_last_error_msg()]); say('json 600 deep', [json_decode(str_repeat('[', 600) . str_repeat(']', 600)), json_last_error_msg()]);
