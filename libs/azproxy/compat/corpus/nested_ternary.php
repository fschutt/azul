<?php
function size($n) { return $n == 1 ? 'one' : $n == 2 ? 'two' : 'many'; }
echo size(1), size(2), size(3), "\n";
$a = true ? 'a' : false ? 'b' : true ? 'c' : 'd';
echo $a, "\n";
$b = null;
echo $b ?: 0 ?: 'last', ' ', (1 ? (0 ? 'x' : 'y') : 'z'), "\n";
