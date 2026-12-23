<?php
setlocale(LC_ALL, 'C');
echo money_format('%i', 1234.567), '|', money_format('%.0n', 1234.567), '|', money_format('%12.2n', -5), '|', money_format('%(!.1n and 100%%', -2.26), "\n";
