<?php
class Page {
    function show($title, $body = '') { return "$title/$body"; }
    function log($line) { return $line; }
}
class NewsPage extends Page {
    function show() { return 'news'; }
    function log($line, $level) { return "$level $line"; }
}
class LongPage extends NewsPage {
    function show($title) { return "long $title"; }
}
$p = new NewsPage;
$q = new LongPage;
echo $p->show(), ' ', $p->log('text', 3), ' ', $q->show('t'), "\n";
