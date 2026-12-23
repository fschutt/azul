<?php
// fibers-page.php: one request with a thousand fibers alive at once, and one that is never finished; the answer is the sum and what PHP holds at the start of the request
$at = memory_get_usage(); $n = 0; $l = [];
for ($i = 0; $i < 1000; $i++) { $l[$i] = new Fiber(function () use ($i, &$n) { $n += Fiber::suspend($i); }); $l[$i]->start(); }
foreach ($l as $f) { $f->resume(2); }
unset($l, $f); $left = new Fiber(function () { Fiber::suspend(); echo 'never'; }); $left->start(); echo $n, ' ', $at < 2 << 20 ? 'small' : $at, "\n";
