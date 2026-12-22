<?php
namespace Shop;

require_once __DIR__ . '/Db.php';

final class Cart
{
    public function __construct(public readonly string $id)
    {
    }

    /** The lines of the cart with the price of each product today. */
    public function lines(): array
    {
        $find = Db::pdo()->prepare('SELECT p.name, p.cents, l.quantity FROM cart_lines l JOIN products p ON p.id = l.product WHERE l.cart = ?');
        $find->execute([$this->id]);
        return $find->fetchAll();
    }
}
