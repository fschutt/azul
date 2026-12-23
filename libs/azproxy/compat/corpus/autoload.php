<?php
function __autoload($class) {
    echo "asked for $class\n";
    eval("class $class { }");
}
$x = new LoadedLater();
echo get_class($x), "\n";
