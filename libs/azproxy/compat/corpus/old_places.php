<?php
function word() { return 'xyz'; }
class Holder { static $l = array(3, 1, 2); var $s = 'abc'; }
$o = new Holder;
echo word(){1}, "abc"{1}, $o->{'s'}{2}, "\n";
sort(&Holder::$l);
echo implode(Holder::$l, ' '), "\n";
function add_to(&$n, $m) { $n += $m; }
$n = 1;
call_user_func('add_to', &$n, 4);
echo $n, "\n";
parse_str('a=1&b[]=2&b[]=3');
echo $a, count($b), "\n";
$row = array('name' => 'Ada');
echo "${row[name]}\n";
function local_one() { $HTTP_SESSION_VARS = array('x' => 1); return count($HTTP_SESSION_VARS); }
$_SESSION['keep'] = 1;
echo local_one(), count($_SESSION), "\n";
