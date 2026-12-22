Certificates for `src/trust_test.rs`, made with OpenSSL on 22 December 2026, valid for a hundred years. Their keys were thrown away.

- `root-a`, `root-b`: two authorities.
- `middle-by-a`, `middle-by-b`: one intermediate (one key), signed by both of them.
- `other-by-a`: another intermediate of `root-a`.
- `server-by-middle`, `server-by-other`: a server `store.example` under each intermediate.
- `root-c`, `root-d`, `short-by-c`, `short-by-d-compressed`, `server-by-short`: one intermediate signed by two authorities, its key in the
  long form in the first certificate and in the compressed form in the second.
- `root-version-1`: a root of X.509 version 1, as the oldest public roots were.
