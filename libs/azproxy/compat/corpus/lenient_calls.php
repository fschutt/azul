<?php
$none = null;
$text = 'abc';
echo count($none), count($text), count(array(1, 2)), "\n";
var_dump(@in_array('a', $none), @in_array('x', array(0)), in_array('x', array(0), true));
var_dump(@strlen(array(1)), strlen($text), @array_key_exists('a', $none), @implode(',', $none));
$glue = '-';
echo implode(array(1, 2), $glue), implode($glue, array(3, 4)), "\n";
