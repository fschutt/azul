<?php
// The page of the cart. It runs in the visitor's browser: the price it shows is for the eye, and the one that is paid is computed by
// Checkout::begin on the server.
use Shop\Cart;
use Shop\Checkout;

require __DIR__ . '/src/Cart.php';
require __DIR__ . '/src/Checkout.php';
require __DIR__ . '/src/money.php';

$cart = new Cart($_COOKIE['cart'] ?? 'demo');
if (($_SERVER['REQUEST_METHOD'] ?? '') === 'POST') {
    $answer = Checkout::begin($cart->id);
    header('Location: ' . $answer['redirect'], true, 303);
    exit;
}
?>
<!doctype html>
<title>Cart</title>
<ul>
<?php foreach ($cart->lines() as $line): ?>
  <li><?= htmlspecialchars($line['name']) ?>: <?= money($line['quantity'] * $line['cents']) ?></li>
<?php endforeach ?>
</ul>
<form method="post"><button>Pay</button></form>
