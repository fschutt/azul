Test RSA keys and vectors (never used outside tests and the local payment sandbox; nothing here is secret):

- `notify-test-key.pem` / `notify-test-pub.pem`: what the payment sandbox's EBANX stand-in signs its notifications
  with (RSA-SHA1, as EBANX does), and the public key the local token server checks them with.
- `jws-test-key.pem` / `jws-test-pub.pem`: the local token server's JWS key for EBANX requests (RS256, b64 false,
  detached), and the public key the stand-in checks them with (EBANX registers a merchant's public key).
- `notify-message.txt` + `notify-signature-sha1.b64`: a notification body and its RSASSA-PKCS1-v1_5 SHA-1 signature
  under the notify key; `jws-signing-input.txt` + `jws-signature-sha256.b64`: a JWS signing input
  (`BASE64URL(header).body`) and its RS256 signature under the JWS key. Made with openssl (`openssl dgst -sha1|-sha256
  -sign`); PKCS#1 v1.5 is deterministic, so every implementation must produce exactly these bytes.

The payment sandbox (azul's public `examples/azul-pay-sandbox`) carries the same four DER keys and vectors in its own
`fixtures/rsa`; azlin-token's adapter tests verify the sandbox's EBANX signatures with these, so the copies cannot drift.
