<?php
function clean($v) { return get_magic_quotes_gpc() ? stripslashes($v) : $v; }
set_magic_quotes_runtime(0);
echo clean("O\\'Neil"), ' ', (int) get_magic_quotes_runtime(), "\n";
