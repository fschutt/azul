# Fuzz targets (§16.4)

```sh
cargo install cargo-fuzz          # needs a nightly toolchain
cd iso/fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run needle -- -max_total_time=1800
```

`cargo check --manifest-path fuzz/Cargo.toml --bins --locked` builds every target; `cargo fuzz run` builds only
the target it is asked for. A crash input becomes a unit test in the crate that owns the parser.

This crate is outside the workspace and has a `Cargo.lock` of its own, made from the shipped one so tokio,
rustls and the rest stay at the versions the images use: after a change to the workspace's lock, regenerate
it with `cp iso/Cargo.lock iso/fuzz/Cargo.lock && cargo metadata --manifest-path iso/fuzz/Cargo.toml >/dev/null`.
It names no exact version of a crate the workspace pins (`tokio`, `s3s`): azinit's pin decides.

`init_parse` and `init_scrub` include init's parsers (`crates/azinit/src/init/parse.rs`) and the
log scrubber (`crates/azlin-proto/src/scrub.rs`) by path: both files are std only, and `azinit::init` is Linux-only, so
these two targets do not go through the azinit dependency.
The S3 front's targets link `azinit` with its `fuzzing` feature (`s3d::s3::stub`: the real s3s front with
`s3_config()` before a stub store and AWS's example key, no node):

| target | what |
|---|---|
| `s3_front` | any request (half of them signed with the stub key) through the router, path and key validation, SigV4 / presign checks, the POST form parser and the XML bodies |
| `s3_dto_xml` | s3s's `Delete` and `CompletedMultipartUpload` deserializers, and the handlers' batch caps |
| `s3_range` | `Range` parse / check, `read_range`, `content_range`, `datapath::chunks_for_range` |
| `s3_rules` | the prefix scope, the presigned-link test of the ban, the digest check, the quota sum, the per-client connection key |

The shard store's formats: `needle` decodes both needle headers (block pieces and map shards) and the
block table; `shard_rpc` the framed shard RPC bodies between servers, receipts, and the mapping of a
chunk range to its data shards.

The storage protocol azlin/1 (`libs/wire`):

| target | what |
|---|---|
| `wire_question` | the first bytes of a stream as a node reads them, the header of every verb, and the bodies that are written like a header: an error, or the same bytes when it is written again |
| `wire_answer` | every answer and every refusal as a client reads it from a node that may be taken over: the same |

AzDrive's client-side compression (azul's `libs/compress` and `libs/preflate`, by path from the azul checkout next to this one):

| target | what |
|---|---|
| `compress_decode` | any bytes as an AZC1 container: an error or the file, never a panic or more than the cap |
| `compress_roundtrip` | decode(encode(x)) == x under any options, with x as it is, behind a JPEG marker, or inside a real gzip file, PNG, ZIP member or PDF stream (so the deflate analysis, the JPEG scan and Lepton parse what the fuzzer chose) |
| `compress_records` | the record stream of both transforms (literal, Lepton, deflate, PNG IDAT, nested) decoded directly |
| `preflate_recreate` | the deflate rebuild from a real stream's plain text with damaged corrections: an error or at most the stated length |
| `preflate_analyze` | the deflate analysis of untrusted data: an error, or corrections that rebuild exactly the bytes it consumed |

The token server (`crates/azlin-token`):

| target | what |
|---|---|
| `token_router` | any request through `Service::handle` (routes' own words and ids mixed with the fuzzer's text, JSON bodies with the fields the routes read, the dev provider's webhook signed or not, the client's hello, any client address) over a control database without rows: an answer with an HTTP status, never a panic |
| `token_webhooks` | each payment provider's webhook check (Stripe, GoCardless, KOMOJU, dLocal, EBANX's notification), its body signed as the provider would sign it or not, so the parsers behind the signature see every input |
