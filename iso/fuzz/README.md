# Fuzz targets (§16.4)

```sh
cargo install cargo-fuzz          # needs a nightly toolchain
cd iso/fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run needle -- -max_total_time=1800
```

The nightly workflow (`iso-nightly.yml`) runs every target for 30 minutes and uploads any crash as an
artifact; a crash input becomes a unit test in the crate that owns the parser.

`init_parse` and `init_scrub` include init's parsers (`crates/azinit/src/init/parse.rs`) and the
log scrubber (`init/scrub.rs`) by path: both files are std only, so the fuzz crate needs no azinit
dependency.
