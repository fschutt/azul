<?php
$f = create_function('$a, $b', 'return $a * $b; // done');
echo $f(6, 7), "\n";
$names = array('b', 'a', 'c');
usort($names, create_function('$x,$y', 'return strcmp($x, $y);'));
echo implode('', $names), "\n";
echo implode(',', array_map(create_function('$v', 'return $v + 1;'), array(1, 2))), "\n";
$g = create_function('&$n', '$n++;');
$n = 1;
$g($n);
echo $n, "\n";
