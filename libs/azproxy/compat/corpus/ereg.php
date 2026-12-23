<?php
if (ereg('^([0-9]{4})-([0-9]{1,2})-([0-9]{1,2})$', '2009-07-04', $regs)) {
    echo "$regs[3].$regs[2].$regs[1]\n";
}
var_dump(ereg('b+', 'abbbc'), ereg('b+', 'abbbc', $r), ereg('x', 'abc'), eregi('ABC', 'xabcx'));
var_dump(ereg('a/b~c', 'xa/b~cx'), ereg('[[:digit:]]+', 'ab12'), ereg('^[a-z0-9._-]+@[a-z0-9.-]+$', 'me@example.org'));
var_dump(ereg('[\\.]', 'a\\b'), ereg('(a)|(b)', 'b', $q), $q);
