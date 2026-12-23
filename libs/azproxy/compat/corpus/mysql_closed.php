<?php
$link = mysql_connect(getenv('DB_HOST') . ':' . getenv('DB_PORT'), getenv('DB_USER'), getenv('DB_PASSWORD'));
mysql_select_db(getenv('DB_NAME'));
$r = mysql_query('SELECT 1 AS n UNION SELECT 2 UNION SELECT 3');
mysql_free_result($r);
var_dump(@mysql_fetch_row($r), @mysql_free_result($r));
$u = mysql_unbuffered_query('SELECT 1 AS n UNION SELECT 2 UNION SELECT 3');
$first = mysql_fetch_row($u);
var_dump($first[0], @mysql_data_seek($u, 0));
$again = mysql_query("SELECT 'a' AS `1`, 'b' AS `0`");
var_dump(mysql_result($again, 0, '1'), mysql_result($again, 0, 1));
// The site's own way with errors stays what it is.
$own = new mysqli_driver();
var_dump($own->report_mode === (MYSQLI_REPORT_ERROR | MYSQLI_REPORT_STRICT));
var_dump(mysql_close($link), @mysql_close($link), @mysql_error($link), @mysql_errno($link));
