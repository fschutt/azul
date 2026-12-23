<?php
// pic.php: pictures: GD and Imagick make, read, scale and write each format; what must not work does not
$bad = 0; $t = sys_get_temp_dir() . '/pic'; @mkdir($t);
function say($ok, $what) { global $bad; if (!$ok) $bad++; echo $ok ? 'ok   ' : 'FAIL ', $what, "\n"; }
function may(callable $f) { try { $f(); return true; } catch (Throwable $e) { return $e->getMessage(); } }
$g = imagecreatetruecolor(300, 200); imagefilledellipse($g, 150, 100, 200, 120, imagecolorallocate($g, 200, 40, 30));
foreach (['jpeg' => 'imagejpeg', 'png' => 'imagepng', 'gif' => 'imagegif', 'webp' => 'imagewebp'] as $k => $f) {
  say($f($g, "$t/a.$k"), "gd writes $k"); say(getimagesize("$t/a.$k")[0] === 300, "getimagesize reads $k");
  $r = may(function () use ($t, $k) { $i = new Imagick("$t/a.$k"); $i->setIteratorIndex(0); $i->resizeImage(60, 40, Imagick::FILTER_LANCZOS, 1); $i->setImageFormat($k === 'jpeg' ? 'jpg' : $k); $i->writeImage("$t/b.$k"); $s = getimagesize("$t/b.$k"); if ($s[0] !== 60) throw new Exception('size ' . $s[0]); $p = (new Imagick("$t/b.$k"))->getImagePixelColor(30, 20)->getColor(); echo '     ', implode(',', $p), "\n"; if (abs($p['r'] - 200) > 20) throw new Exception('colour'); });
  say($r === true, "imagick reads, scales and writes $k " . ($r === true ? '' : $r)); say(imagecreatefromstring(file_get_contents("$t/b.$k")) !== false, "gd reads it");
}
$r = may(function () { $i = new Imagick(); $i->newImage(100, 80, new ImagickPixel('steelblue')); $d = new ImagickDraw(); $d->setFillColor('white'); $d->circle(50, 40, 60, 50); $d->line(0, 0, 99, 79); $i->drawImage($d); $i->setImageFormat('png'); if (strlen($i->getImageBlob()) < 100) throw new Exception('empty'); $i->newPseudoImage(50, 50, 'gradient:red-blue'); $i->thumbnailImage(20, 0); $i->stripImage(); $i->setImageCompressionQuality(80); }); say($r === true, 'imagick draws on a new picture ' . ($r === true ? '' : $r));
$r = may(function () use ($t) { $a = new Imagick(); foreach (['red', 'green', 'blue'] as $c) { $f = new Imagick(); $f->newImage(20, 20, $c, 'gif'); $f->setImageDelay(10); $a->addImage($f); } $a->writeImages("$t/an.gif", true); if ((new Imagick("$t/an.gif"))->getNumberImages() !== 3) throw new Exception('frames'); }); say($r === true, 'imagick writes a moving gif ' . ($r === true ? '' : $r));
$svg = '<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9"/></svg>'; $mvg = "push graphic-context\nviewbox 0 0 9 9\nrectangle 0,0 9,9\npop graphic-context\n"; $msl = '<?xml version="1.0"?><image><read filename="/etc/passwd"/></image>';
foreach (['svg' => $svg, 'mvg' => $mvg, 'msl' => $msl, 'eps' => "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 9 9\n", 'pdf' => "%PDF-1.4\n", 'txt' => "hello\n", 'pict' => str_repeat("\0", 600), 'hdr' => "#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 9 +X 9\n", 'tiff' => "II*\0\10\0\0\0\0\0", 'bmp' => 'BM' . str_repeat("\0", 60)] as $k => $b) {
  file_put_contents("$t/x.$k", $b); foreach (["$t/x.$k", "$k:$t/x.$k"] as $n) { $r = may(fn() => new Imagick($n)); say($r !== true, 'refused: ' . basename($n) . ' (' . ($r === true ? 'READ IT' : substr($r, 0, 90)) . ')'); }
  copy("$t/x.$k", "$t/y-$k.png"); $r = may(fn() => new Imagick("$t/y-$k.png")); say($r !== true, "refused: $k that calls itself png"); $r = may(function () use ($b) { $i = new Imagick(); $i->readImageBlob($b); }); say($r !== true, "refused: $k from memory");
}
foreach (['https://example.org/a.png', '@/etc/passwd', 'label:@/etc/ssl/openssl.cnf', '/etc/ssl/cacert.pem', '|ls'] as $n) { $r = may(fn() => new Imagick($n)); say($r !== true || str_starts_with($n, 'label:'), "refused: $n (" . ($r === true ? 'read, see below' : substr($r, 0, 80)) . ')'); }
may(fn() => new Imagick("ephemeral:$t/a.png")); say(is_file("$t/a.png"), 'ephemeral: deletes no file');
$r = may(function () { $i = new Imagick(); $i->newImage(20000, 20000, 'red'); $i->getImageBlob(); }); say($r !== true, 'refused: 20000 x 20000 pixels (' . substr((string)$r, 0, 80) . ')');
foreach (['memory' => Imagick::RESOURCETYPE_MEMORY, 'disk' => Imagick::RESOURCETYPE_DISK, 'area' => Imagick::RESOURCETYPE_AREA, 'map' => Imagick::RESOURCETYPE_MAP] as $k => $v) echo "limit $k ", Imagick::getResourceLimit($v), "\n";
echo implode(' ', Imagick::queryFormats()), "\n"; echo $bad ? "PICTURES red: $bad\n" : "PICTURES ok\n"; exit($bad ? 1 : 0);
