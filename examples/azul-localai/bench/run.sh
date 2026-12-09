#!/usr/bin/env bash
# run.sh <mode>: the measurements of the on-device AI design, on a GitHub runner (scripts/remote.sh run <ref> ubuntu-22.04 'bash examples/azul-localai/bench/run.sh <mode>').
# Modes: runtime-kev | runtime-qwen-gguf | runtime-qwen-onnx | mail-kev | mail-qwen-0.6b | mail-qwen-1.7b | mail-qwen-4b | meet-<0.6b|1.7b|4b>
# Each STEP prints "STEP <name> exit <code>"; read those, not the workflow conclusion. Results are in examples/azul-localai/bench/out.
set -u
B="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT="$B/out"; M="$B/models"; mkdir -p "$OUT" "$M"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$B/target}"
export PATH="$HOME/.local/bin:$PATH"
step() { n="$1"; shift; echo "---- STEP $n"; "$@"; c=$?; echo "STEP $n exit $c"; return 0; }
fetch() { python3 -I "$B/py/hf_fetch.py" "$@" | tee -a "$OUT/fetched.jsonl"; }
pip_needs() { python3 -m pip install --quiet --disable-pip-version-check "$@"; }
llama_bins() {
  [ -x "$M/llama/llama-bench" ] && return 0
  mkdir -p "$M/llama"
  rel=$(curl -s ${GH_TOKEN:+-H "Authorization: Bearer $GH_TOKEN"} https://api.github.com/repos/ggml-org/llama.cpp/releases/latest)
  url=$(python3 -I -c "import sys,json; d=json.load(sys.stdin); print(next(a['browser_download_url'] for a in d['assets'] if 'ubuntu-x64' in a['name'] and not any(x in a['name'] for x in ('vulkan','rocm','openvino','sycl','cuda','hip'))))" <<<"$rel") || return 1
  echo "llama.cpp asset: $url" | tee -a "$OUT/fetched.jsonl"
  curl -sL -o "$M/llama.pkg" "$url" || return 1
  case "$url" in *.zip) unzip -q -o "$M/llama.pkg" -d "$M/llama-x";; *) mkdir -p "$M/llama-x"; tar -xzf "$M/llama.pkg" -C "$M/llama-x";; esac
  d=$(dirname "$(find "$M/llama-x" -name llama-bench -type f | head -1)"); cp -a "$d"/. "$M/llama/"; chmod +x "$M/llama/"*
  "$M/llama/llama-bench" --version 2>&1 | head -2 || true
}
qwen_gguf() { # <repo> <file>
  fetch "$1" main "$2" "$M/gguf"
}
cpuinfo() { { grep -m1 'model name' /proc/cpuinfo; nproc; free -m | head -2; } | tee "$OUT/machine.txt"; }

case "${1:-}" in
runtime-kev)
  cpuinfo
  step pip pip_needs onnxruntime onnx tokenizers numpy
  K=onnx-community/kev-0.6b-ONNX
  for f in onnx/model_q4.onnx onnx/model_q4.onnx_data onnx/model_q4f16.onnx onnx/model_q4f16.onnx_data tokenizer.json config.json; do step "fetch $f" fetch $K main "$f" "$M/kev/$(dirname "$f" | sed 's/^\.$//')"; done
  # fetch puts files by basename: the onnx files go to kev/onnx, the rest to kev
  step ops python3 "$B/py/ops_hist.py" "$M/kev/onnx/model_q4.onnx" "$M/kev/onnx/model_q4f16.onnx"
  step prep_q4 python3 "$B/py/runtime_prep.py" kev "$M/kev" q4 "$OUT/kev_cases_q4.json"
  step prep_q4f16 python3 "$B/py/runtime_prep.py" kev "$M/kev" q4f16 "$OUT/kev_cases_q4f16.json"
  step build_tract bash -c "cd '$B' && cargo build --release --bin kev_tract 2>&1 | tail -40"
  step tract_q4_t4 "$CARGO_TARGET_DIR/release/kev_tract" "$M/kev/onnx/model_q4.onnx" "$OUT/kev_cases_q4.json" 4
  step tract_q4_t1 "$CARGO_TARGET_DIR/release/kev_tract" "$M/kev/onnx/model_q4.onnx" "$OUT/kev_cases_q4.json" 1
  step tract_q4f16_t4 "$CARGO_TARGET_DIR/release/kev_tract" "$M/kev/onnx/model_q4f16.onnx" "$OUT/kev_cases_q4f16.json" 4
  ls -l "$CARGO_TARGET_DIR/release/kev_tract" | tee "$OUT/kev_tract_size.txt"
  ;;
runtime-qwen-gguf)
  cpuinfo
  step pip pip_needs tokenizers numpy
  step llama llama_bins
  step tok fetch Qwen/Qwen3-0.6B main tokenizer.json "$M/qwen3"
  step q06k fetch unsloth/Qwen3-0.6B-GGUF main Qwen3-0.6B-Q4_K_M.gguf "$M/gguf"
  step q06q8 fetch Qwen/Qwen3-0.6B-GGUF main Qwen3-0.6B-Q8_0.gguf "$M/gguf"
  step q17k fetch unsloth/Qwen3-1.7B-GGUF main Qwen3-1.7B-Q4_K_M.gguf "$M/gguf"
  step q4bk fetch Qwen/Qwen3-4B-GGUF main Qwen3-4B-Q4_K_M.gguf "$M/gguf"
  step prompt python3 "$B/py/runtime_prep.py" qwen "$M/qwen3/tokenizer.json" "$OUT/qwen_prompt.json"
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M Qwen3-4B-Q4_K_M; do
    step "llama-bench $g" bash -c "LD_LIBRARY_PATH='$M/llama' '$M/llama/llama-bench' -m '$M/gguf/$g.gguf' -p 300 -n 64 -t 4 -r 3 -o json | tee '$OUT/llama_bench_$g.json'"
  done
  step build_candle bash -c "cd '$B' && cargo build --release --bin qwen_candle 2>&1 | tail -40"
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M; do
    step "candle $g" bash -c "RAYON_NUM_THREADS=4 '$CARGO_TARGET_DIR/release/qwen_candle' '$M/gguf/$g.gguf' '$OUT/qwen_prompt.json' 32 3 | tee '$OUT/candle_$g.jsonl'"
  done
  ls -l "$CARGO_TARGET_DIR/release/qwen_candle" | tee "$OUT/qwen_candle_size.txt"
  ;;
runtime-qwen-onnx)
  cpuinfo
  step pip pip_needs onnxruntime onnx tokenizers numpy
  step tok fetch Qwen/Qwen3-0.6B main tokenizer.json "$M/qwen3"
  Q=onnx-community/Qwen3-0.6B-ONNX
  step f_q4f16 fetch $Q main onnx/model_q4f16.onnx "$M/qonnx"
  step f_q4 fetch $Q main onnx/model_q4.onnx "$M/qonnx"
  step f_cpuint4 fetch $Q main onnxruntime/cpu_and_mobile/cpu-int4-kld-block-128/model.onnx "$M/qonnx-cpu"
  step ops python3 "$B/py/ops_hist.py" "$M/qonnx/model_q4f16.onnx" "$M/qonnx/model_q4.onnx" "$M/qonnx-cpu/model.onnx"
  step prompt python3 "$B/py/runtime_prep.py" qwen "$M/qwen3/tokenizer.json" "$OUT/qwen_prompt.json"
  step ort_q4f16 python3 "$B/py/qwen_ort.py" "$M/qonnx/model_q4f16.onnx" "$OUT/qwen_prompt.json" 32 8 128 "$OUT/ort_q4f16.json"
  step ort_q4 python3 "$B/py/qwen_ort.py" "$M/qonnx/model_q4.onnx" "$OUT/qwen_prompt.json" 32 8 128 "$OUT/ort_q4.json"
  step build_tract bash -c "cd '$B' && cargo build --release --bin qwen_tract 2>&1 | tail -40"
  step tract_q4f16 "$CARGO_TARGET_DIR/release/qwen_tract" "$M/qonnx/model_q4f16.onnx" "$OUT/qwen_prompt.json" 32 4 8 128 f16 "$OUT/tract_q4f16.json"
  step tract_q4 "$CARGO_TARGET_DIR/release/qwen_tract" "$M/qonnx/model_q4.onnx" "$OUT/qwen_prompt.json" 32 4 8 128 f32 "$OUT/tract_q4.json"
  ls -l "$CARGO_TARGET_DIR/release/qwen_tract" | tee "$OUT/qwen_tract_size.txt"
  ;;
*)
  echo "unknown mode ${1:-}"; exit 2;;
esac
echo "ALL DONE"
