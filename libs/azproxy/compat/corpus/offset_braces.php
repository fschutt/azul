<?php
$s = 'abcdef';
$a = array('k' => 'xyz', 'l' => array('m' => 'nop'));
$i = 2;
echo $s{0}, $s{$i}, $s{strlen($s) - 1}, "\n";
echo $a['k']{1}, $a['l']['m']{0}, "\n";
echo "in text: {$s{1}} and {$a['k']{2}}\n";
echo <<<TEXT
here: {$s{3}}

TEXT;
class OffsetBox { var $name = 'box'; function first() { return $this->name{0}; } }
$b = new OffsetBox;
echo $b->first(), $b->name{2}, "\n";
if ($s{0} == 'a') { echo "block\n"; }
