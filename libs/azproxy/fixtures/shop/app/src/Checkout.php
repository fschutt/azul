<?php
namespace Shop;

use Azl\Hook;
use Azl\Refused;

require_once __DIR__ . '/Cart.php';
require_once __DIR__ . '/Db.php';
require_once __DIR__ . '/Payments.php';

final class Checkout
{
    /** Makes an order of a cart and starts its payment. The price comes from the table of products and from nowhere else. */
    public static function begin(string $cart): array
    {
        $lines = (new Cart($cart))->lines();
        if ($lines === []) {
            throw new Refused('The cart is empty.');
        }
        $cents = self::sum($lines);
        $db = Db::pdo();
        $db->prepare("INSERT INTO orders (cart, cents, state) VALUES (?, ?, 'open')")->execute([$cart, $cents]);
        $order = (int) $db->lastInsertId();
        $payment = Payments::start($cents, $order);
        $db->prepare('UPDATE orders SET payment = ? WHERE id = ?')->execute([$payment['id'], $order]);
        return ['redirect' => $payment['url'], 'order_id' => $order];
    }

    private static function sum(array $lines): int
    {
        return array_sum(array_map(fn (array $line): int => $line['quantity'] * $line['cents'], $lines));
    }

    /** The payment company says that an order was paid. It may say so twice, and anybody may try to say so. */
    public static function paid(Hook $hook): array
    {
        if (!Payments::signed($hook->body, (string) $hook->header('Pay-Signature'))) {
            return ['status' => 400, 'body' => 'bad signature'];
        }
        $event = json_decode($hook->body, true, 8, JSON_THROW_ON_ERROR);
        $update = Db::pdo()->prepare("UPDATE orders SET state = 'paid' WHERE payment = ? AND cents = ? AND state = 'open'");
        $update->execute([$event['id'], $event['amount']]);
        return ['status' => 200, 'body' => $update->rowCount() === 1 ? 'paid' : 'nothing to do'];
    }
}
