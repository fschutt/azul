<?php
// leftover.php: no picture shows what was in the memory before it. The memory is filled with pictures of one colour, then every format that the package reads is read cut off at several places,
// small (its pixels come from malloc) and large (they lie in the one piece of limits.patch), with imagick and with gd. Then the same with another colour: what comes out has to be the same.
// "made larger" is the check of this check: ImageMagick writes nothing into the new room there, a package without the clearing shows the colour.
$fill = function (array $c) {
  $p = new ImagickPixel('rgb(' . implode(',', $c) . ')'); $keep = [];   // all alive at once, so that no gap is left out
  for ($n = 0; $n < 68; $n++) { $i = new Imagick(); $n < 60 ? $i->newImage(380, 300 + $n % 5, $p) : $i->newImage(1200, 1000, $p); if ($n % 2) $i->setImageAlphaChannel(Imagick::ALPHACHANNEL_OPAQUE); $keep[] = $i; } foreach ($keep as $i) $i->clear();
  $keep = []; for ($n = 0; $n < 8; $n++) { $g = imagecreatetruecolor(700, 500); imagefill($g, 0, 0, $c[0] << 16 | $c[1] << 8 | $c[2]); $keep[] = $g; } $keep = str_repeat(pack('C3', ...$c), 3000000); unset($keep);
};
$sum = function (Imagick $i): string {
  $h = hash_init('md5'); foreach ($i as $f) { [$w, $y1] = [$f->getImageWidth(), $f->getImageHeight()]; hash_update($h, "$w x $y1,");
    for ($y = 0; $y < $y1; $y += 64) hash_update($h, pack('C*', ...$f->exportImagePixels(0, $y, $w, min(64, $y1 - $y), 'RGBA', Imagick::PIXEL_CHAR))); }
  return hash_final($h); };
$sumgd = function (GdImage $g): string { $h = hash_init('md5'); for ($y = 0, $y1 = imagesy($g), $x1 = imagesx($g); $y < $y1; $y++) { $a = []; for ($x = 0; $x < $x1; $x++) $a[] = imagecolorat($g, $x, $y); hash_update($h, pack('V*', ...$a)); } return hash_final($h); };

$files = []; mt_srand(7);
foreach (['small' => [200, 150], 'large' => [520, 400]] as $size => [$w, $h]) {
  $a = []; for ($k = $w * $h * 3; $k > 0; $k--) $a[] = mt_rand(0, 100); $noise = new Imagick(); $noise->newImage($w, $h, 'black'); $noise->importImagePixels(0, 0, $w, $h, 'RGB', Imagick::PIXEL_CHAR, $a); unset($a);
  foreach (['jpeg' => ['jpeg', 0, 0], 'jpeg progressive' => ['jpeg', Imagick::INTERLACE_PLANE, 0], 'png' => ['png', 0, 0], 'png interlaced' => ['png', Imagick::INTERLACE_PLANE, 0], 'png with alpha' => ['png', 0, 1], 'png of 256 colours' => ['png8', 0, 0],
      'gif' => ['gif', 0, 0], 'gif interlaced' => ['gif', Imagick::INTERLACE_GIF, 0], 'gif of 3 frames' => ['gif', 0, 3], 'webp' => ['webp', 0, 0], 'webp lossless' => ['webp', 0, 2]] as $name => [$format, $lace, $kind]) {
    $i = clone $noise; if ($lace) $i->setInterlaceScheme($lace); if ($kind === 1) { $i->setImageAlphaChannel(Imagick::ALPHACHANNEL_SET); $i->evaluateImage(Imagick::EVALUATE_MULTIPLY, 0.5, Imagick::CHANNEL_ALPHA); }
    if ($kind === 2) $i->setOption('webp:lossless', 'true'); if ($format === 'gif' || $format === 'png8') $i->quantizeImage(64, Imagick::COLORSPACE_SRGB, 0, false, false);
    if ($kind === 3) { $one = $i; $i = new Imagick(); for ($n = 0; $n < 3; $n++) $i->addImage(clone $one); }
    foreach ($i as $f) $f->setImageFormat($format); $i->setFormat($format); $files["$size $name"] = $kind === 3 ? $i->getImagesBlob() : $i->getImageBlob(); }
}
$count = ['whole' => 0, 'part of a picture' => 0, 'no picture' => 0]; $gd = ['picture' => 0, 'no picture' => 0]; $bad = 0;
$read = function (string $cut) use ($sum): array { $i = new Imagick(); $why = null; try { $i->readImageBlob($cut); } catch (ImagickException $e) { $why = $e->getMessage(); }
  try { return [$i->getNumberImages() ? $sum($i) : null, $why]; } catch (ImagickException $e) { return [null, $e->getMessage()]; } };
foreach ($files as $name => $b) foreach ([1000, 990, 900, 700, 500, 300, 100] as $part) {
  $cut = substr($b, 0, intdiv(strlen($b) * $part, 1000)); $all = [];
  foreach ([[241, 5, 227], [18, 250, 9]] as $colour) { $fill($colour); $one = $read($cut); $g = @imagecreatefromstring($cut); $all[] = [$one, $g ? $sumgd($g) : null]; }
  $count[$all[0][0][0] === null ? 'no picture' : ($part === 1000 ? 'whole' : 'part of a picture')]++; $gd[$all[0][1] ? 'picture' : 'no picture']++;
  if ($part === 1000 && $all[0][0][1] !== null) { $bad++; echo "$name, whole: {$all[0][0][1]}\n"; }
  if ($all[0][0] !== $all[1][0]) { $bad++; echo "$name, $part of 1000: shows the memory before\n"; }
  if ($all[0][1] !== $all[1][1]) { $bad++; echo "$name, $part of 1000, gd: shows the memory before\n"; }
}
foreach (['only its size was read' => fn($i) => $i->pingImageBlob($files['large png']), 'made larger, small' => function ($i) use ($files) { $i->readImageBlob($files['small png']); $i->setImageExtent(300, 250); },
    'made larger, large' => function ($i) use ($files) { $i->readImageBlob($files['large png']); $i->setImageExtent(900, 700); }] as $name => $do) {
  $all = []; foreach ([[241, 5, 227], [18, 250, 9]] as $colour) { $fill($colour); $i = new Imagick(); try { $do($i); $all[] = $sum($i); } catch (ImagickException $e) { $all[] = 'refused'; } $i->clear(); }
  if ($all[0] !== $all[1]) { $bad++; echo "$name: shows the memory before\n"; } }
echo 'cut-off pictures, imagick: ', json_encode($count), ', gd: ', json_encode($gd), "\n", $bad ? "$bad PICTURES SHOW THE MEMORY BEFORE\n" : "no picture shows the memory before\n";
