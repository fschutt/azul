# azul-localai-candle

The runtime of the on-device AI layer, in pure Rust on candle.

- `CandleGenerator` writes text with a Qwen3 GGUF file. It implements `azul_localai::ask::Generator`.
- `CandleKev` answers yes or no questions with Kev, a decision model on Qwen3. It implements `azul_localai::ask::Classifier`.
- The token embedding stays quantized. A row is read and dequantized per token.
- The crate is its own workspace. candle and its crates stay out of the lockfile of the repository.
- It builds as a cdylib. An app loads it after the person turned the on-device AI on. The C surface is in `src/ffi.rs`. The safe loader is `azul_localai::loader` (feature `loader`).

## Build

Heavy builds run on a runner, not on a laptop:

    scripts/remote.sh run <ref> ubuntu-22.04 'bash examples/azul-localai/bench/run.sh candle-parity'

The x86-64 build needs AVX2 (`.cargo/config.toml` sets `target-cpu=x86-64-v3`). `azl_cpu_ok()` tells whether a CPU can run it.

## Kev files

`examples/azul-localai/bench/py/kev_convert.py` merges the published adapter into Qwen3-0.6B-Base and writes a GGUF file with the pointer head. `parity_gen kev-pack` makes the 8-bit and 4-bit files. The files are made and tested in one runner job. They are not uploaded.

## Checks

- `bench/run.sh candle-parity`: the first tokens against llama.cpp on 20 prompts, then speed and memory.
- `bench/run.sh candle-kev`: the logits against onnxruntime and against a plain fp32 forward, then the AUC per rule on the 360 synthetic mails.
