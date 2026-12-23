<?php
class Tools {
    function upper($s) { return strtoupper($s); }
    function both($s) { return self::upper($s) . Tools::upper('!'); }
}
echo Tools::upper('abc'), Tools::both('x'), "\n";
$t = new Tools;
echo $t->upper('def'), "\n";
