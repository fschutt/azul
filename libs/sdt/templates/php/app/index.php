<?php
// The front page of the app: it prints the version of PHP that runs it.
header('Content-Type: text/plain; charset=utf-8');
echo 'PHP ' . phpversion() . " answers\n";
echo 'Method: ' . $_SERVER['REQUEST_METHOD'] . "\n";
echo 'Path: ' . parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH) . "\n";
