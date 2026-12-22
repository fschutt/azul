<?php
namespace Shop;

/** The company that takes the money. Its key is a secret of the shop. */
final class Payments
{
    /** Starts a payment and returns its number and the address where the buyer pays. */
    public static function start(int $cents, int $order): array
    {
        $curl = curl_init(getenv('PAY_URL') . '/v1/sessions');
        curl_setopt_array($curl, [
            CURLOPT_POST => true,
            CURLOPT_POSTFIELDS => http_build_query(['amount' => $cents, 'reference' => $order]),
            CURLOPT_HTTPHEADER => ['Authorization: Bearer ' . getenv('PAY_KEY')],
            CURLOPT_RETURNTRANSFER => true,
            CURLOPT_FOLLOWLOCATION => true,
            CURLOPT_TIMEOUT => 8,
        ] + (is_file(__DIR__ . '/pay-ca.pem') ? [CURLOPT_CAINFO => __DIR__ . '/pay-ca.pem'] : []));
        $answer = curl_exec($curl);
        if ($answer === false || curl_getinfo($curl, CURLINFO_RESPONSE_CODE) !== 200) {
            throw new \RuntimeException('the payment company does not answer: ' . curl_error($curl));
        }
        return json_decode($answer, true, 8, JSON_THROW_ON_ERROR);
    }

    /** Whether a message is from the company: a keyed digest over the bytes of its body. */
    public static function signed(string $body, string $signature): bool
    {
        return hash_equals(hash_hmac('sha256', $body, getenv('PAY_HOOK_KEY')), $signature);
    }
}
