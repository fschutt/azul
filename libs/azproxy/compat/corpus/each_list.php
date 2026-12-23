<?php
$a = array('one' => 1, 'two' => 2, 'three' => 3);
while (list($k, $v) = each($a)) {
    echo "$k=$v ";
}
reset($a);
$e = each($a);
echo $e['key'], $e['value'], $e[0], $e[1], "\n";
