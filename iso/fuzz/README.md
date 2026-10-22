# Fuzz targets (§16.4)

```sh
cargo install cargo-fuzz          # needs a nightly toolchain
cd iso/fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run needle -- -max_total_time=1800
```

The nightly workflow (`iso-nightly.yml`) runs every target for 30 minutes and uploads any crash as an
artifact; azul-apps runs no CI, so it runs only by hand. A crash input becomes a unit test in the crate that
owns the parser.

`init_parse` and `init_scrub` include init's parsers (`crates/azinit/src/init/parse.rs`) and the
log scrubber (`util/scrub.rs`) by path: both files are std only, and `azinit::init` is Linux-only, so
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
