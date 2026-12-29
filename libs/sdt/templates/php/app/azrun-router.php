<?php
// The router of php -S for this site: PHP asks it before it answers. The PHP server runs what ends in .php and sends every other file as it is,
// so this file says 404 to what is no page: the source of a program under another name, its settings, copies of an editor, and every
// file or folder that begins with a dot. Keep it, and add your own addresses at the end.
$azPath = (string) $_SERVER['REQUEST_URI'];
$azPath = rawurldecode(substr($azPath, 0, strcspn($azPath, '?')));
if (strpbrk($azPath, "#\\\0") !== false
    || preg_match('#/\.(?!well-known(/|$))#', $azPath) === 1
    || preg_match('#~(/|$)#', $azPath) === 1
    || preg_match('#\.(php[3-9s]|phtml|pht|phar|inc|env|ini|conf|cnf|cfg|sql|sqlite|db|sh|ya?ml|toml|bak|backup|old|orig|save?|sw[op])[0-9]*(/|$)#i', $azPath) === 1
    || preg_match('#\.php[_-][^/]*(/|$)#i', $azPath) === 1
    || strncmp(ltrim($azPath, '/'), 'azrun-', 6) === 0) {
    http_response_code(404);
    header('Content-Type: text/plain; charset=utf-8');
    echo "404\n";
    return true;
}
unset($azPath);
return false;
