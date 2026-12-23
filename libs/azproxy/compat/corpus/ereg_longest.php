<?php
ereg('a|ab', 'ab', $r);
echo $r[0], ' ', ereg_replace('jpg|jpgx', 'X', 'a.jpgx'), ' ', implode(',', split('a|ab', '1ab2')), "\n";
ereg('(a*)(ab)*', 'aab', $r);
echo $r[0], ' ', $r[1], "\n";
var_dump(@ereg('a+?', 'aaa'), @split('', 'ab'), @ereg('', 'x'), @ereg('(?i)a', 'A'));
