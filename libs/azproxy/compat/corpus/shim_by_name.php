<?php
$f = 'split';
echo implode('+', $f(',', 'a,b')), ' ', implode('', array_map('mysql_escape_string', array("it's"))), "\n";
echo function_exists('ereg') ? 'yes' : 'no', "\n";
