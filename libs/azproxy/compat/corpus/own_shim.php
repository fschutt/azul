<?php
if (!function_exists('money_format')) {
    function money_format($f, $n) { return 'own ' . $n; }
}
function magic_quotes_runtime($a) { return "mine $a"; }
echo magic_quotes_runtime('xy'), "\n";
