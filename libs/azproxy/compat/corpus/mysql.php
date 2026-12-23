<?php
$link = mysql_connect(getenv('DB_HOST') . ':' . getenv('DB_PORT'), getenv('DB_USER'), getenv('DB_PASSWORD')) or die('no: ' . mysql_error());
mysql_select_db(getenv('DB_NAME')) or die(mysql_error());
mysql_query('DROP TABLE IF EXISTS azl_people');
mysql_query("CREATE TABLE azl_people (id INT NOT NULL AUTO_INCREMENT PRIMARY KEY, name VARCHAR(40) NOT NULL, born DATE, weight DOUBLE)") or die(mysql_error());
$name = mysql_real_escape_string("O'Neil");
mysql_query("INSERT INTO azl_people (name, born, weight) VALUES ('$name', '1950-01-02', 80.5), ('Ada', NULL, 60)");
echo mysql_affected_rows(), ' ', mysql_insert_id(), "\n";
$r = mysql_query('SELECT id, name, born, weight FROM azl_people ORDER BY id', $link);
echo mysql_num_rows($r), mysql_num_fields($r), ' ', mysql_field_name($r, 1), ' ', mysql_field_type($r, 0), ' ', mysql_field_type($r, 2), ' ', mysql_field_type($r, 3), ' ', mysql_field_flags($r, 0), "\n";
while ($row = mysql_fetch_array($r)) { echo $row[0], $row[name], "\n"; }
var_dump(mysql_fetch_row($r));
echo mysql_result($r, 1, 'name'), ' ', mysql_result($r, 0, 'azl_people.weight'), ' ', mysql_result($r, 0), "\n";
mysql_data_seek($r, 0);
$o = mysql_fetch_object($r);
echo $o->name, ' ', mysql_fetch_assoc($r) == array('id' => 2, 'name' => 'Ada', 'born' => null, 'weight' => 60) ? 'same' : 'other', "\n";
var_dump(@mysql_query('SELECT nothing FROM azl_none'), mysql_errno(), mysql_error() != '');
echo mysql_connect(getenv('DB_HOST') . ':' . getenv('DB_PORT'), getenv('DB_USER'), getenv('DB_PASSWORD')) === $link ? 'one link' : 'two links', "\n";
mysql_free_result($r);
mysql_query('DROP TABLE azl_people');
var_dump(mysql_close(), @mysql_connect(getenv('DB_HOST') . ':1', 'nobody', 'x'), mysql_error() != '');
