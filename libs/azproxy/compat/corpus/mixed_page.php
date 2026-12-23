<html><? $title = 'Old page'; ?>
<h1><?= $title ?></h1>
<?php
class Counter
{
    var $total;
    function Counter() { $this->total = 0; }
    function add($n) { $this->total += $n; return $this; }
}
$c =& new Counter();
$words = split(' ', 'one two three');
while (list(, $w) = each($words)) {
    $c->add((real) strlen($w));
}
echo $c->total, $words[0]{0}, "\n";
?>
</html>
