<?php
class Shape {
    var $name;
    function Shape($name, $sides = 4) { $this->name = $name; $this->sides = $sides; }
    function tell() { return $this->name . ':' . $this->sides; }
}
class Square extends Shape {
    function square() { $this->Shape('square'); }
}
class Triangle extends Shape {
    function Triangle() { parent::Shape('triangle', 3); }
}
class Hexagon extends Shape {
    function Hexagon() { Shape::Shape('hexagon', 6); }
}
class Plain extends Triangle { }
foreach (array(new Shape('one'), new Square, new Triangle(), new Hexagon(), new Plain()) as $s) {
    echo $s->tell(), "\n";
}
class Both { function __construct() { echo "new way\n"; } function Both() { echo "never\n"; } }
new Both;
