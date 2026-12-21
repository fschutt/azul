<?php
/* $s{0} in a comment, (real) too */
// $row[name]
$s = 'text $s{0} (real) $row[name] =& new X';
$t = "price: \$5 {no} $s[0]{x}";
function plain(array $list = array(), $ref = null) { return isset($list['a']) ? $list['a'] : 'none'; }
$f = function ($x) use (&$s) { return $x; };
foreach (array(1, 2) as $i => $n) { if ($n == 2) { echo $i; } }
echo $s, $t, plain(), $f(1), "\n";
