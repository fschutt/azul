<?php
function fib($n) { return $n < 2 ? $n : fib($n - 1) + fib($n - 2); }
$a = fib(32);
$s = 0;
for ($i = 0; $i < 10000000; $i++) { $s += ($i * $i) % 7; }
$d = [];
for ($i = 0; $i < 500000; $i++) { $d["k" . $i] = $i; }
echo $a, " ", $s, " ", count($d), "\n";
