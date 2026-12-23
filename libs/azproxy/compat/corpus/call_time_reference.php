<?php
function add_one(&$x) { $x++; }
$n = 1;
add_one(&$n);
echo $n, "\n";
$list = array(3, 1, 2);
sort(&$list);
echo implode(' ', $list), "\n";
class RefCaller { function bump(&$a, $b) { $a += $b; } }
$c = new RefCaller();
$c->bump(&$n, 5);
echo $n & 3, ' ', $n, "\n";
$kept = array(&$n);
$n = 20;
echo $kept[0], "\n";
