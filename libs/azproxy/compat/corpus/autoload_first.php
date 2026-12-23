<?php
$x = new FoundLate();
echo get_class($x), "\n";
if (!function_exists('__autoload')) { function __autoload($c) { } }
function __autoload($class) { eval("class $class { }"); }
