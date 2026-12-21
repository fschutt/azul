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
var_dump(is_string($f), isset(array('x' => 1)[$f]));
$h = create_function('$r', 'return $r{0} . $r[1];');
echo $h('yz'), "\n";
var_dump(@create_function('$a', 'return (;'));
