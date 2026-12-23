<?php
function from_form() { global $HTTP_POST_VARS, $HTTP_GET_VARS; return count($HTTP_POST_VARS) + count($HTTP_GET_VARS); }
$_POST['a'] = 1;
$_GET['b'] = 2;
echo from_form(), $HTTP_POST_VARS['a'], $HTTP_GET_VARS['b'], "\n";
