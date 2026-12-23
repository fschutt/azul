<?php
@session_save_path(sys_get_temp_dir());
@session_start();
$HTTP_SESSION_VARS['user'] = 'ada';
function who() { global $HTTP_SESSION_VARS; return $HTTP_SESSION_VARS['user']; }
echo $_SESSION['user'], who(), "\n";
