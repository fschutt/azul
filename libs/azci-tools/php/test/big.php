<?php
// big.php DIR (from the command line): makes the pictures. As a page, ?f=NAME: what WordPress does with an upload: read it, scale it to 2560, make three sizes, write JPEG. A photo from a phone goes, what is made to be too large gets an error
if (PHP_SAPI === 'cli') {
  $d = $argv[1]; $chunk = fn($t, $b) => pack('N', strlen($b)) . $t . $b . pack('N', crc32($t . $b));
  $png = function ($name, $w, $h, $colour, $lace, $data) use ($d, $chunk) {   // $data: false writes the head and one byte
    $f = fopen("$d/$name", 'w'); fwrite($f, "\x89PNG\r\n\x1a\n" . $chunk('IHDR', pack('NNCCCCC', $w, $h, 8, $colour, 0, 0, $lace))); $z = deflate_init(ZLIB_ENCODING_DEFLATE); $n = $colour === 6 ? 4 : 3;
    foreach ($data ? ($lace ? [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]] : [[0, 0, 1, 1]]) : [] as [$x, $y, $dx, $dy]) { $row = "\0" . str_repeat("\x40", intdiv($w - $x + $dx - 1, $dx) * $n); for ($i = $y; $i < $h; $i += $dy) if ('' !== $c = deflate_add($z, $row, ZLIB_NO_FLUSH)) fwrite($f, $chunk('IDAT', $c)); }
    fwrite($f, $chunk('IDAT', deflate_add($z, $data ? '' : "\0", ZLIB_FINISH)) . $chunk('IEND', '')); fclose($f); };
  foreach (['photo-48.jpg' => [8064, 6048, Imagick::INTERLACE_NO], 'photo-50.jpg' => [8192, 6144, Imagick::INTERLACE_NO], 'progressive-24.jpg' => [6000, 4000, Imagick::INTERLACE_PLANE], 'progressive-48.jpg' => [8064, 6048, Imagick::INTERLACE_PLANE]] as $n => [$w, $h, $l]) {
    $i = new Imagick(); $i->newPseudoImage($w, $h, 'gradient:navy-orange'); $i->setImageCompressionQuality(85); $i->setInterlaceScheme($l); $i->setSamplingFactors(['2x2', '1x1', '1x1']); $i->writeImage("jpeg:$d/$n"); $i->clear(); }
  $png('claims-50000.png', 50000, 50000, 2, 0, false); $png('one-colour-134.png', 16000, 8388, 2, 0, true); $png('laced-50.png', 8192, 6144, 6, 1, true); $png('photo-24.png', 6000, 4000, 2, 0, true);
  file_put_contents("$d/claims-65500.jpg", "\xff\xd8\xff\xdb\0\x43\0" . str_repeat("\1", 64) . "\xff\xc2\0\x11\x08" . pack('nn', 65500, 65500) . "\3\1\x11\0\2\x11\0\3\x11\0" . "\xff\xd9"); file_put_contents("$d/claims-16000.jpg", "\xff\xd8\xff\xdb\0\x43\0" . str_repeat("\1", 64) . "\xff\xc2\0\x11\x08" . pack('nn', 16000, 16000) . "\3\1\x11\0\2\x11\0\3\x11\0" . "\xff\xd9");
  $l = "\x2f" . pack('V', 16382 | 16382 << 14 | 1 << 28) . str_repeat("\x55", 41); file_put_contents("$d/claims-16383.webp", 'RIFF' . pack('V', 12 + strlen($l)) . 'WEBPVP8L' . pack('V', strlen($l)) . $l);
  file_put_contents("$d/frames-300.gif", 'GIF89a' . pack('vv', 4000, 4000) . "\x80\0\0\0\0\0\xff\xff\xff" . str_repeat("\x2c\0\0\0\0" . pack('vv', 4000, 4000) . "\0\2\2\x44\1\0", 300) . ';'); exit("made\n");
}
$f = basename($_GET['f']); $t = hrtime(true); ob_start();
try {
  $i = new Imagick("/pictures/$f"); $s = $i->getImageWidth() . ' x ' . $i->getImageHeight(); $i->setIteratorIndex(0); $k = min(1, 2560 / max($i->getImageWidth(), $i->getImageHeight())); $i->resizeImage((int) round($i->getImageWidth() * $k), (int) round($i->getImageHeight() * $k), Imagick::FILTER_TRIANGLE, 1); $o = [];
  foreach ([1024, 300, 150] as $w) { $c = clone $i; $c->resizeImage($w, 0, Imagick::FILTER_TRIANGLE, 1); $c->setImageFormat('jpeg'); $o[] = strlen($c->getImageBlob()) > 300 ? $c->getImageWidth() . ' x ' . $c->getImageHeight() : 'empty'; $c->clear(); }
  echo "$f: $s, sizes ", implode(', ', $o);
} catch (ImagickException $e) { echo "$f: refused"; header('X-Why: ' . substr(preg_replace('/[^ -~]/', ' ', $e->getMessage()), 0, 150)); }
header('X-Ms: ' . round((hrtime(true) - $t) / 1e6));
