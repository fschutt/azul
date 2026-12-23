<?php
class ByRef { var $n = 0; function ByRef($n = 5) { $this->n = $n; } }
$a =& new ByRef(3);
$b = & new ByRef;
$list = array(&new ByRef(9));
echo $a->n, $b->n, $list[0]->n, "\n";
