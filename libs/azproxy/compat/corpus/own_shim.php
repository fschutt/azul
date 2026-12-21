<?php
if (!function_exists('money_format')) {
    function money_format($f, $n) { return 'own ' . $n; }
}
function spliti($a, $b) { return "mine $a$b"; }
echo spliti('x', 'y'), "\n";
