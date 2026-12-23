<?php
$l = array('a', 'b', 'c');
echo implode($l, '-'), ' ', implode(', ', $l), ' ', join($l, "+"), ' ', implode($l), "\n";
echo implode(explode(';', implode(array('x;y', 'z'), ';')), '|'), "\n";
echo implode($l, PHP_EOL), "\n";
