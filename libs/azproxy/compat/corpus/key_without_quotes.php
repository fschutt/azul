<?php
define('REAL_KEY', 'k2');
$row = array('name' => 'Ada', 'id' => 7, 'k2' => 'by constant', 'REAL' => 'caps', 'list' => array('x' => 'deep'));
echo $row[name], ' ', $row[id], ' ', $row[REAL_KEY], ' ', $row[REAL], ' ', $row['list'][x], "\n";
echo "hello {$row[name]} and $row[name]\n";
$row[added] = 1;
echo implode(',', array_keys($row)), "\n";
