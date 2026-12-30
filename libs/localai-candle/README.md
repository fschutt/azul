# azlin-localai-candle

The runtime of the on-device AI layer, in pure Rust on candle.

- `CandleGenerator` writes text with a Qwen3 GGUF file. It implements `azul_localai::ask::Generator`.
- `CandleKev` answers yes or no questions with Kev, a decision model on Qwen3. It implements `azul_localai::ask::Classifier`.
- The token embedding stays quantized. A row is read and dequantized per token.
- The crate is its own workspace. candle and its crates stay out of the lockfile of the repository. Its own `Cargo.lock` is tracked (see "The lock").
- It builds as a cdylib. An app loads it after the person turned the on-device AI on. The C surface is in `src/ffi.rs`. The safe loader is `azul_localai::loader` (feature `loader`).

## Build

Heavy builds run on a runner, not on a laptop:

    scripts/remote.sh run <ref> ubuntu-22.04 'bash libs/localai/bench/run.sh candle-parity'

The x86-64 build needs AVX2 (`.cargo/config.toml` sets `target-cpu=x86-64-v3`). `azl_cpu_ok()` tells whether a CPU can run it.

## The lock

The library that ships is built from `Cargo.lock` and from nothing else: `scripts/ci/localai_runtime.sh` runs `cargo build --locked` and stops when the lock is missing or not tracked by git. The same lock is read by every supply-chain gate:

- the 14-day floor of `scripts/supply-chain/lockfile_guard.py` (it reads every tracked `Cargo.lock`),
- `cargo vet --locked` with the store in `supply-chain/` (exemptions, as in the root store),
- the build-script policy and the environment guard (the crates are vendored with `cargo vendor --sync`),
- the justifications of `scripts/dependency-justifications.toml` (the `Dependency tree` job).

To change the lock, work on a runner (`scripts/remote.sh`), in this order:

    cargo update --manifest-path libs/localai-candle/Cargo.toml
    python3 scripts/supply-chain/hold_back_young.py --manifest-path libs/localai-candle/Cargo.toml
    (cd libs/localai-candle && cargo vet regenerate exemptions && cargo vet regenerate imports)

Then add the new crate names to `scripts/dependency-justifications.toml` and re-pin the build scripts that changed (`scan_build_scripts.py --update`, after reading the diff).

## Kev files

`libs/localai/bench/py/kev_convert.py` merges the published adapter into Qwen3-0.6B-Base and writes a GGUF file with the pointer head. `parity_gen kev-pack` makes the 8-bit and 4-bit files. The files are made and tested in one runner job. They are not uploaded.

## How the apps find it

The library ships with every app that offers on-device AI (`local_ai = true` in `scripts/demo_apps.toml`; AzMail and AzMeet). `scripts/ci/localai_runtime.sh <column> <out>` builds it for one platform and checks it. The jobs of `demos.yml` run that script, and `scripts/ci/check_localai_bundle.py` fails a publication whose bundle of such an app does not hold it:

- Desktop: in `runtime/` next to the program, in the `.tar.gz` of the app; beside the program in a macOS `.app` (`libazul_localai_candle.so`, `libazul_localai_candle.dylib` or `azul_localai_candle.dll`).
- Android: `lib/<abi>/libazul_localai_candle.so` in the APK. The app opens it by its name, so the loader finds it in the library folder of the app.
- iOS: `Frameworks/libazul_localai_candle.dylib` in the `.app`. iOS loads code from there. A static link was not tried: the engine archive (`libazul.a`) carries its own copy of the Rust standard library, so a second Rust archive would repeat its symbols.

`azul_localai::local` (feature `loader`) looks for the file in `runtime/` next to the executable (in a macOS `.app` next to the executable itself), then in `Frameworks/` next to the executable, and on Android in the library folder of the app. The folder of the models is not searched. A build with the feature `bench-inputs` looks at the path in the variable `AZLIN_LOCALAI_RUNTIME` first. When it is nowhere, the person reads which places were searched, in the language of the app (`ai-error-runtime-missing`).

AzMail loads Kev for the sorting pass and AzMeet loads the largest installed Qwen3 writer that fits in the free memory for "Write notes". A model is loaded at the first question and freed at the end of the pass. No model file is in git. The writers come from the Download button of the On-device AI page. The Kev GGUF is not published (ledger LAI-14): `bench/run.sh apps-proof` makes it on a runner and installs it with `azul_localai::fetch::CopyFetch`, which checks every file against the SHA-384 pin of the catalog.

## Checks

- `bench/run.sh candle-parity`: the first tokens against llama.cpp on 20 prompts, then speed and memory.
- `bench/run.sh candle-kev`: the logits against onnxruntime and against a plain fp32 forward, then the AUC per rule on the 360 synthetic mails.
- `bench/run.sh kev-checks`: the forward pass of Kev against a float64 run of the same weights (the check of exactness, with bars), what the f16, Q8_0 and Q4K files cost against the float32 model, then the shipped file on real mail text of a public corpus. `kev-checks exact-only` stops after the numbers of the files.
- `bench/run.sh kev-layers`: where the forward pass leaves the exact numbers, if it ever does: the hidden states of every layer, and the steps inside layers 0 and 1, against Hugging Face in float32 and float64 (`parity_gen kev-trace`, `kev-trace-layer`, `py/kev_layers.py`).
- `bench/run.sh apps-proof`: the AzMail sorting pass and the AzMeet notes with the real models on small fixtures.
