<?php
echo ereg_replace('( )is', '\\1was', 'This is a test'), "\n";
echo eregi_replace('<BR[[:space:]]*/?>', '|', 'a<br>b<Br />c'), "\n";
echo ereg_replace('[^A-Za-z0-9]', '', 'a-b_c!9'), ' ', ereg_replace('b', '$0', 'abc'), "\n";
echo ereg_replace('(a)(b)?', '[\\2\\1\\0]', 'xax'), ' ', sql_regcase('Foo 1'), "\n";
