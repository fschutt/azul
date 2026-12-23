<?php
class Keeper { var $n = 'ok'; function a1() { return self::b(); } function b() { return $this->n; } }
class Below extends Keeper { function g() { return Keeper::a1(); } }
$b = new Below;
$k = new Keeper;
echo $b->g(), $k->a1(), "\n";
class BasePage { function display() { return 'base'; } }
class FullPage extends BasePage { function display() { return 'page + ' . parent::display(); } }
class Display { var $x; function Display() { $this->x = 1; } }
$p = new FullPage;
$d = new Display;
echo $p->display(), $d->x, "\n";
class One { function One() { echo 'A '; } }
class Two extends One { function Two() { echo 'B '; } }
class Three extends Two { function Three() { parent::One(); echo "C\n"; } }
new Three;
