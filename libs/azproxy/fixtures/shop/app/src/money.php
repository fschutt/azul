<?php
/** Cents as a price: 1999 is "19.99 EUR". */
function money(int $cents): string
{
    return number_format($cents / 100, 2, '.', '') . ' EUR';
}
