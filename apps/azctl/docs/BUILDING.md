# Building AzCtl

AzCtl's release is one executable with libazul linked into it. AzCtl holds the release signing
flow (the Keychain-held release key, the approvals), so it has to run on its own on the
operator's machine, and a signature covers one file: a `libazul.dylib` loaded beside it would be
a second, unsigned piece of code inside the signing process. `otool -L AzCtl` (Linux: `ldd`)
shows no libazul.

## How it links

azul links whatever `AZ_LINK_PATH` names (azul's `dll/build_link.rs`): a static archive
(`libazul.a`) is linked in, a shared library or a folder holding one is loaded at run time. One
build of azul gives both: `cargo build -r -p azul-dll --features build-dll` writes
`target/release/libazul.dylib` (`.so` on Linux) and `target/release/libazul.a`, with the feature
set every azul app is tested against. AzCtl's release takes the archive; azul's `link-static`
feature (the engine compiled again inside AzCtl's build) would build the same code a second time
with another feature set, and in this workspace it would turn every member's azul into the full
engine (the root `Cargo.toml` keeps `link-dynamic` for that reason).

`apps/azctl/build.rs` enforces it: a release build stops unless `AZ_LINK_PATH` names a static
archive. A debug build may load the shared library (a quick relink while working on AzCtl), and
so may a release built with `--features dynamic-dev` (never one that is signed and shipped).

## Building it here

azul's checkout sits next to this one (`../azul`, as the root `Cargo.toml` expects):

```sh
# 1. libazul from azul's checkout, with the bindings it was generated with
cd ../azul
cargo run -r -p azul-doc codegen all
cargo build -r -p azul-dll --features build-dll   # target/release/libazul.{dylib,a}

# 2. AzCtl, libazul linked in
cd ../azul-apps
AZ_LINK_PATH=$PWD/../azul/target/release/libazul.a cargo build -r -p AzCtl
otool -L target/release/AzCtl | grep -i libazul   # prints nothing
```

While working on AzCtl, a debug build against the shared library relinks in seconds:
`AZ_LINK_PATH=$PWD/../azul/target/azul-lib cargo build -p AzCtl` (the folder azul's README
copies `libazul.dylib` into). Add `--features dev` for the local test environment (below).

## The dev feature: the local test environment, never shipped

AzCtl builds without azctl's `dev` feature unless it is named (`default = []`). A dev build runs
the local test environment (`dev up`, and the servers it starts as `AzCtl --cli`: the load
balancer, the fault proxy, the mock CA, the payment sandbox), and it trusts the local dev release
key and the run key as release keys. What is signed and shipped is built as above, without it.
Every build that runs the local stack names it:

```sh
AZ_LINK_PATH=$PWD/../azul/target/release/libazul.a cargo build -r -p AzCtl --features dev
AZ_LINK_PATH=$PWD/../azul/target/azul-lib cargo build -p AzCtl --features dev   # debug, quick relink
```

`AzCtl --cli version` says which one it is: `(host, dev)` for a dev build, `(host)` for the
release.

The archive and the bindings have to come from the same azul commit: AzCtl's calls are checked
against the bindings at compile time and resolved against the archive at link time, so an
archive from another commit fails to link (a function it lacks) or, worse, links with a
different layout. Build both in one checkout, as above.

What the linker says: two `duplicate symbol` lines (`_rust_eh_personality` and blake3's
`_blake3_compress_in_place_portable`). libazul.a carries its own copy of Rust's standard library
and of blake3's C code next to AzCtl's; the linker keeps one of each, and both copies do the same.
azul's static link also copies the archive into azul-dll's rlib in AzCtl's target folder (about
1 GB under `target/release/deps/libazul.rlib`).

On macOS the linker keeps one of each. On Linux lld stops with `duplicate symbol: rust_eh_personality`
while it links azul-dll: build with `RUSTFLAGS='-C link-arg=-Wl,--allow-multiple-definition'` (the
workflow does), and use the same flags for `cargo test`, or cargo builds everything again.

## In CI

`.github/workflows/azctl-standalone.yml` builds the same way on macOS and Linux and uploads the
executable. It runs only when started by hand (Actions > AzCtl standalone > Run workflow; azul-apps'
CI stays off otherwise), with no input: libazul is built from the azul commit `iso/AZUL_CONTRACT`
names, so the signing app speaks the contract the nodes and the token server were built for (the job
checks it first: `cargo test -p azlin-proto rf12_pin_azul_contract`). Its signing and notarization step
stays off until the Apple Developer ID exists (about 2026-11-21); until then the artifact is
unsigned.
