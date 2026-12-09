#!/usr/bin/env bash
# run.sh <mode>: the measurements of the on-device AI design, on a GitHub runner (scripts/remote.sh run <ref> ubuntu-22.04 'bash examples/azul-localai/bench/run.sh <mode>').
# Modes: tokenizer | candle-parity | candle-kev | runtime-kev | runtime-qwen-gguf | runtime-qwen-onnx | mail-kev | mail-qwen-0.6b | mail-qwen-1.7b | mail-qwen-4b | meet-<0.6b|1.7b|4b>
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
  mkdir -p "$M/llama" "$M/llama-x"
  TAG=b13099   # pinned: the build of 2026-12-09 (releases/latest points to a v1.x tag without binaries)
  curl -sL -o "$M/llama.tgz" "https://github.com/ggml-org/llama.cpp/releases/download/$TAG/llama-$TAG-bin-ubuntu-x64.tar.gz" || return 1
  echo "llama.cpp $TAG ubuntu-x64: $(sha256sum "$M/llama.tgz")" | tee -a "$OUT/fetched.jsonl"
  tar -xzf "$M/llama.tgz" -C "$M/llama-x" || return 1
  d=$(dirname "$(find "$M/llama-x" -name llama-bench -type f | head -1)"); cp -a "$d"/. "$M/llama/"; chmod +x "$M/llama/"*
  LD_LIBRARY_PATH="$M/llama" "$M/llama/llama-bench" --version 2>&1 | head -3 || true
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
    step "llama-bench $g" bash -c "set -o pipefail; LD_LIBRARY_PATH='$M/llama' '$M/llama/llama-bench' -m '$M/gguf/$g.gguf' -p 300 -n 64 -t 4 -r 3 -o json | tee '$OUT/llama_bench_$g.json'"
  done
  step build_candle bash -c "cd '$B' && cargo build --release --bin qwen_candle 2>&1 | tail -40"
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M; do
    step "candle $g" bash -c "RAYON_NUM_THREADS=4 '$CARGO_TARGET_DIR/release/qwen_candle' '$M/gguf/$g.gguf' '$OUT/qwen_prompt.json' 32 3 | tee '$OUT/candle_$g.jsonl'"
  done
  ls -l "$CARGO_TARGET_DIR/release/qwen_candle" | tee "$OUT/qwen_candle_size.txt"
  ;;
tokenizer)
  # LAI-3: the tokenizer of azul-localai against the `tokenizers` library, on the mails, the AMI transcripts, edge cases and fuzz.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  step pip pip_needs tokenizers numpy
  step tok_kev fetch jaredpalmer/kev-0.6b dece6dba8d43f0f7ded45e9f5b9df12474d90843 tokenizer.json "$M/kevtok"
  step tok_qwen fetch Qwen/Qwen3-0.6B main tokenizer.json "$M/qwen3"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step ami bash -c "curl -sL -o '$M/ami.zip' https://groups.inf.ed.ac.uk/ami/AMICorpusAnnotations/ami_public_manual_1.6.2.zip && echo 'b56e5babb2496b8795deeeda7e71178d7fbc9963f94276cf2a3f4b56ebbc9f9d  $M/ami.zip' | sha256sum -c -"
  step prep python3 -I "$B/py/meet_prep.py" "$M/ami.zip" 12 "$M/ami"
  step ref_kev python3 "$B/py/tok_ref.py" "$M/kevtok/tokenizer.json" "$OUT/tok_ref_kev.json" --mails "$OUT/mail_synth.jsonl" --ami "$M/ami"
  step ref_qwen python3 "$B/py/tok_ref.py" "$M/qwen3/tokenizer.json" "$OUT/tok_ref_qwen.json" --mails "$OUT/mail_synth.jsonl" --ami "$M/ami"
  step parity_kev bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_TOKENIZER_JSON='$M/kevtok/tokenizer.json' AZUL_LOCALAI_TOKENIZER_REF='$OUT/tok_ref_kev.json' cargo test -p azul-localai --release --lib tokenizer_parity -- --ignored --nocapture 2>&1 | tail -60"
  step parity_qwen bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_TOKENIZER_JSON='$M/qwen3/tokenizer.json' AZUL_LOCALAI_TOKENIZER_REF='$OUT/tok_ref_qwen.json' cargo test -p azul-localai --release --lib tokenizer_parity -- --ignored --nocapture 2>&1 | tail -60"
  ;;
candle-parity)
  # LAI-4: the candle Generator (examples/azul-localai-candle) against llama.cpp on 20 prompts, then its speed and memory.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/examples/azul-localai-candle"
  step unit bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo test --release 2>&1 | tail -80"
  step clippy bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo clippy --release --all-targets -- -D warnings 2>&1 | tail -80"
  step build bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --bin parity_gen 2>&1 | tail -60"
  step pip pip_needs tokenizers numpy
  step llama llama_bins
  step tok fetch Qwen/Qwen3-0.6B main tokenizer.json "$M/qwen3"
  step q06k fetch unsloth/Qwen3-0.6B-GGUF main Qwen3-0.6B-Q4_K_M.gguf "$M/gguf"
  step q06q8 fetch Qwen/Qwen3-0.6B-GGUF main Qwen3-0.6B-Q8_0.gguf "$M/gguf"
  step q17k fetch unsloth/Qwen3-1.7B-GGUF main Qwen3-1.7B-Q4_K_M.gguf "$M/gguf"
  step q4bk fetch Qwen/Qwen3-4B-GGUF main Qwen3-4B-Q4_K_M.gguf "$M/gguf"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step ami bash -c "curl -sL -o '$M/ami.zip' https://groups.inf.ed.ac.uk/ami/AMICorpusAnnotations/ami_public_manual_1.6.2.zip && echo 'b56e5babb2496b8795deeeda7e71178d7fbc9963f94276cf2a3f4b56ebbc9f9d  $M/ami.zip' | sha256sum -c -"
  step prep python3 -I "$B/py/meet_prep.py" "$M/ami.zip" 12 "$M/ami"
  step prompts python3 "$B/py/gen_ref.py" prompts "$M/qwen3/tokenizer.json" "$OUT/mail_synth.jsonl" "$M/ami" "$OUT/parity_prompts.json"
  CB="$CT/target/release/parity_gen"
  step lib bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --lib 2>&1 | tail -20; ls -l '$CT/target/release/libazul_localai_candle.so'"
  step unit_loader bash -c "set -o pipefail; cd '$REPO' && cargo test -p azul-localai --features loader --release --lib loader 2>&1 | tail -30"
  # the loader's own lints (a lint in another module's test file is not this check's business)
  step clippy_loader bash -c "cd '$REPO' && cargo clippy -p azul-localai --features loader --all-targets --no-deps -- -D warnings > '$OUT/clippy_loader.txt' 2>&1; tail -5 '$OUT/clippy_loader.txt'; ! grep -n 'loader' '$OUT/clippy_loader.txt'"
  step loader_real bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_CANDLE_LIB='$CT/target/release/libazul_localai_candle.so' AZUL_LOCALAI_CANDLE_GGUF='$M/gguf/Qwen3-0.6B-Q4_K_M.gguf' AZUL_LOCALAI_CANDLE_TOKENIZER='$M/qwen3/tokenizer.json' cargo test -p azul-localai --features loader --release --lib loader_real -- --include-ignored --nocapture 2>&1 | tail -40"
  # the truth: the weights of the file, dequantized, in the plain fp32 torch model (see gguf_torch_ref.py), on the tokens llama.cpp wrote
  step pip_torch python3 -m pip install --quiet --disable-pip-version-check torch --index-url https://download.pytorch.org/whl/cpu
  step pip_truth pip_needs transformers safetensors gguf numpy
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M; do
    step "ref $g" python3 "$B/py/gen_ref.py" llama "$OUT/parity_prompts.json" "$M/llama/llama-server" "$M/gguf/$g.gguf" 32 "$OUT/ref_$g.json"
    step "candle $g" env RAYON_NUM_THREADS=4 "$CB" parity "$M/gguf/$g.gguf" "$M/qwen3/tokenizer.json" "$OUT/parity_prompts.json" 32 "$OUT/cand_$g.json" 1.0
    step "compare $g" python3 "$B/py/cmp_parity.py" "$OUT/ref_$g.json" "$OUT/cand_$g.json" 12
    step "forced $g" env RAYON_NUM_THREADS=4 "$CB" forced "$M/gguf/$g.gguf" "$M/qwen3/tokenizer.json" "$OUT/parity_prompts.json" "$OUT/ref_$g.json" "$OUT/forced_$g.json"
    step "cmp_forced $g" python3 "$B/py/cmp_forced.py" "$OUT/ref_$g.json" "$OUT/forced_$g.json" 0.25
    step "torch $g" python3 "$B/py/gguf_torch_ref.py" "$M/gguf/$g.gguf" "$OUT/parity_prompts.json" "$OUT/ref_$g.json" "$OUT/truth_$g.json"
    step "truth $g" python3 "$B/py/cmp_truth.py" "$OUT/ref_$g.json" "$OUT/forced_$g.json" "$OUT/truth_$g.json" 0.25
  done
  # a control: llama.cpp against itself with the K and V caches in f32 and no flash attention, which is what candle computes
  g=Qwen3-0.6B-Q4_K_M
  step "ref f32kv $g" python3 "$B/py/gen_ref.py" llama "$OUT/parity_prompts.json" "$M/llama/llama-server" "$M/gguf/$g.gguf" 32 "$OUT/ref_f32kv_$g.json" -fa off -ctk f32 -ctv f32
  step "control llama default vs f32kv" python3 "$B/py/cmp_parity.py" "$OUT/ref_$g.json" "$OUT/ref_f32kv_$g.json" 12
  step "candle vs llama f32kv" python3 "$B/py/cmp_parity.py" "$OUT/ref_f32kv_$g.json" "$OUT/cand_$g.json" 12
  step "forced f32kv $g" env RAYON_NUM_THREADS=4 "$CB" forced "$M/gguf/$g.gguf" "$M/qwen3/tokenizer.json" "$OUT/parity_prompts.json" "$OUT/ref_f32kv_$g.json" "$OUT/forced_f32kv_$g.json"
  step "forced vs llama f32kv" python3 "$B/py/cmp_forced.py" "$OUT/ref_f32kv_$g.json" "$OUT/forced_f32kv_$g.json" 0.25
  step "torch f32kv tokens $g" python3 "$B/py/gguf_torch_ref.py" "$M/gguf/$g.gguf" "$OUT/parity_prompts.json" "$OUT/ref_f32kv_$g.json" "$OUT/truth_f32kv_$g.json"
  step "truth f32kv $g" python3 "$B/py/cmp_truth.py" "$OUT/ref_f32kv_$g.json" "$OUT/forced_f32kv_$g.json" "$OUT/truth_f32kv_$g.json" 0.25
  step prompt python3 "$B/py/runtime_prep.py" qwen "$M/qwen3/tokenizer.json" "$OUT/qwen_prompt.json"
  step prompt3k python3 -c "import json; d = json.load(open('$OUT/qwen_prompt.json')); ids = (d['input_ids'] * 9)[:3000]; json.dump({'input_ids': ids}, open('$OUT/qwen_prompt_3k.json', 'w'))"
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M Qwen3-4B-Q4_K_M; do
    step "llama-bench $g" bash -c "set -o pipefail; LD_LIBRARY_PATH='$M/llama' '$M/llama/llama-bench' -m '$M/gguf/$g.gguf' -p 300 -n 64 -t 4 -r 3 -o json | tee '$OUT/llama_bench_$g.json'"
    step "speed3k $g" bash -c "set -o pipefail; RAYON_NUM_THREADS=4 '$CB' speed '$M/gguf/$g.gguf' '$OUT/qwen_prompt_3k.json' 32 1 | tee '$OUT/candle_speed3k_$g.jsonl'"
  done
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M Qwen3-4B-Q4_K_M; do
    step "speed $g" bash -c "set -o pipefail; RAYON_NUM_THREADS=4 '$CB' speed '$M/gguf/$g.gguf' '$OUT/qwen_prompt.json' 32 3 | tee '$OUT/candle_speed_$g.jsonl'"
  done
  ls -l "$CB" "$CT/target/release/libazul_localai_candle.so" 2>&1 | tee "$OUT/candle_sizes.txt"
  ;;
candle-truth)
  # only the truth check of candle-parity, for one or two models (env TRUTH_MODELS, default the 0.6B Q4_K_M): the same steps, a short job
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/examples/azul-localai-candle"
  step build bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --bin parity_gen 2>&1 | tail -60"
  CB="$CT/target/release/parity_gen"
  step pip pip_needs tokenizers numpy
  step llama llama_bins
  step tok fetch Qwen/Qwen3-0.6B main tokenizer.json "$M/qwen3"
  step q06k fetch unsloth/Qwen3-0.6B-GGUF main Qwen3-0.6B-Q4_K_M.gguf "$M/gguf"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step ami bash -c "curl -sL -o '$M/ami.zip' https://groups.inf.ed.ac.uk/ami/AMICorpusAnnotations/ami_public_manual_1.6.2.zip && echo 'b56e5babb2496b8795deeeda7e71178d7fbc9963f94276cf2a3f4b56ebbc9f9d  $M/ami.zip' | sha256sum -c -"
  step prep python3 -I "$B/py/meet_prep.py" "$M/ami.zip" 12 "$M/ami"
  step prompts python3 "$B/py/gen_ref.py" prompts "$M/qwen3/tokenizer.json" "$OUT/mail_synth.jsonl" "$M/ami" "$OUT/parity_prompts.json"
  step pip_torch python3 -m pip install --quiet --disable-pip-version-check torch --index-url https://download.pytorch.org/whl/cpu
  step pip_truth pip_needs transformers safetensors gguf numpy
  g=Qwen3-0.6B-Q4_K_M
  step "ref $g" python3 "$B/py/gen_ref.py" llama "$OUT/parity_prompts.json" "$M/llama/llama-server" "$M/gguf/$g.gguf" 32 "$OUT/ref_$g.json"
  step "forced $g" env RAYON_NUM_THREADS=4 "$CB" forced "$M/gguf/$g.gguf" "$M/qwen3/tokenizer.json" "$OUT/parity_prompts.json" "$OUT/ref_$g.json" "$OUT/forced_$g.json"
  step "torch $g" python3 "$B/py/gguf_torch_ref.py" "$M/gguf/$g.gguf" "$OUT/parity_prompts.json" "$OUT/ref_$g.json" "$OUT/truth_$g.json"
  step "truth $g" python3 "$B/py/cmp_truth.py" "$OUT/ref_$g.json" "$OUT/forced_$g.json" "$OUT/truth_$g.json" 0.25
  ;;
candle-kev)
  # LAI-5: Kev on candle. Converts the published adapter and head to a GGUF file ON THE RUNNER (never uploaded: it stays under models/, which is
  # not in the artifacts), packs it to 8 and 4 bits, checks the logits against onnxruntime and against a plain fp32 torch forward, logs the
  # size and SHA-384 of the files, measures the speed, then the AUC per rule on the 360 mails against the onnxruntime numbers.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/examples/azul-localai-candle"
  RULES="$B/data/mail_rules.json"
  step build bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --bin parity_gen 2>&1 | tail -60"
  CB="$CT/target/release/parity_gen"
  step pip_torch python3 -m pip install --quiet --disable-pip-version-check torch --index-url https://download.pytorch.org/whl/cpu
  step pip pip_needs transformers safetensors gguf onnxruntime tokenizers numpy
  K=jaredpalmer/kev-0.6b; KREV=dece6dba8d43f0f7ded45e9f5b9df12474d90843
  for f in adapter_model.safetensors adapter_config.json head.pt tokenizer.json; do step "fetch $f" fetch $K $KREV $f "$M/kevsrc"; done
  step fetch_base fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd model.safetensors "$M/qwen3base"
  step fetch_base_cfg fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd config.json "$M/qwen3base"
  O=onnx-community/kev-0.6b-ONNX
  step f1 fetch $O main onnx/model_q4.onnx "$M/kev/onnx"
  step f2 fetch $O main onnx/model_q4.onnx_data "$M/kev/onnx"
  step f3 fetch $O main tokenizer.json "$M/kev"
  step convert python3 "$B/py/kev_convert.py" "$M/kevsrc" "$M/qwen3base" "$M/kevgguf"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step ref python3 "$B/py/kev_ref.py" "$OUT/mail_synth.jsonl" "$RULES" "$M/kev" "$M/kevgguf/merged" 50 "$OUT/kev_ref.json"
  step pack_q8 "$CB" kev-pack "$M/kevgguf/kev-f16.gguf" "$M/kevgguf/kev-q8_0.gguf" q8_0
  step pack_q4k "$CB" kev-pack "$M/kevgguf/kev-f16.gguf" "$M/kevgguf/kev-q4k.gguf" q4k
  step hashes bash -c "cd '$M/kevgguf' && ls -l kev-*.gguf && sha384sum kev-*.gguf | tee '$OUT/kev_gguf_sha384.txt' && sha256sum kev-*.gguf | tee -a '$OUT/kev_gguf_sha384.txt'"
  for v in q4k q8_0 f16 f32; do
    step "kev $v" env RAYON_NUM_THREADS=4 "$CB" kev "$M/kevgguf/kev-$v.gguf" "$OUT/kev_ref.json" "$OUT/kev_cand_$v.json" "$M/kevsrc/tokenizer.json"
    step "cmp $v" python3 "$B/py/kev_cmp.py" scores "$OUT/kev_ref.json" "$OUT/kev_cand_$v.json" "$v"
  done
  step lib bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --lib 2>&1 | tail -20"
  step loader_real_kev bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_CANDLE_LIB='$CT/target/release/libazul_localai_candle.so' AZUL_LOCALAI_CANDLE_KEV='$M/kevgguf/kev-q4k.gguf' AZUL_LOCALAI_CANDLE_TOKENIZER='$M/kevsrc/tokenizer.json' cargo test -p azul-localai --features loader --release --lib loader_real -- --include-ignored --nocapture 2>&1 | tail -40"
  for v in q4k q8_0; do
    step "speed $v" bash -c "set -o pipefail; RAYON_NUM_THREADS=4 '$CB' kev-speed '$M/kevgguf/kev-$v.gguf' '$M/kevsrc/tokenizer.json' '$OUT/mail_synth.jsonl' '$RULES' 8 2 | tee '$OUT/kev_speed_$v.jsonl'"
  done
  step worst_q4k bash -c "set -o pipefail; RAYON_NUM_THREADS=4 '$CB' kev-worst '$M/kevgguf/kev-q4k.gguf' '$M/kevsrc/tokenizer.json' '$RULES' | tee '$OUT/kev_worst_q4k.jsonl'"
  step onnx_eval python3 "$B/py/mail_eval.py" --mails "$OUT/mail_synth.jsonl" --rules "$RULES" --engine kev --model-dir "$M/kev" --variant q4 --out "$OUT/mail_kev_q4.json"
  for v in q4k q8_0 f32; do
    step "mail $v" env RAYON_NUM_THREADS=4 "$CB" kev-mail "$M/kevgguf/kev-$v.gguf" "$M/kevsrc/tokenizer.json" "$OUT/mail_synth.jsonl" "$RULES" "$OUT/kev_mail_$v.json"
    step "auc $v" python3 "$B/py/kev_cmp.py" auc "$OUT/mail_synth.jsonl" "$RULES" "$OUT/kev_mail_$v.json" "$OUT/mail_kev_q4.json" "$v"
  done
  ;;
pins)
  cpuinfo
  step pins python3 -I "$B/py/pins.py" "$B/../src/catalog.rs" "$OUT/pins.json"
  cat "$OUT/pins.json" 2>/dev/null
  ;;
kev-graph)
  cpuinfo
  step pip pip_needs onnx
  step f1 fetch onnx-community/kev-0.6b-ONNX main onnx/model_q4.onnx "$M/kev/onnx"
  step graph python3 "$B/py/kev_graph.py" "$M/kev/onnx/model_q4.onnx"
  ;;
runtime-llama)
  cpuinfo
  step llama llama_bins
  step q06k fetch unsloth/Qwen3-0.6B-GGUF main Qwen3-0.6B-Q4_K_M.gguf "$M/gguf"
  step q06q8 fetch Qwen/Qwen3-0.6B-GGUF main Qwen3-0.6B-Q8_0.gguf "$M/gguf"
  step q17k fetch unsloth/Qwen3-1.7B-GGUF main Qwen3-1.7B-Q4_K_M.gguf "$M/gguf"
  step q4bk fetch Qwen/Qwen3-4B-GGUF main Qwen3-4B-Q4_K_M.gguf "$M/gguf"
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M Qwen3-4B-Q4_K_M; do
    step "llama-bench $g" bash -c "set -o pipefail; LD_LIBRARY_PATH='$M/llama' '$M/llama/llama-bench' -m '$M/gguf/$g.gguf' -p 300 -n 64 -t 4 -r 3 -o json | tee '$OUT/llama_bench_$g.json'"
  done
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
mail-kev)
  cpuinfo
  step pip pip_needs onnxruntime tokenizers numpy
  K=onnx-community/kev-0.6b-ONNX
  step f1 fetch $K main onnx/model_q4.onnx "$M/kev/onnx"
  step f2 fetch $K main onnx/model_q4.onnx_data "$M/kev/onnx"
  step f3 fetch $K main tokenizer.json "$M/kev"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step eval_q4 python3 "$B/py/mail_eval.py" --mails "$OUT/mail_synth.jsonl" --rules "$B/data/mail_rules.json" --engine kev --model-dir "$M/kev" --variant q4 --out "$OUT/mail_kev_q4.json"
  ;;
mail-qwen-*)
  size="${1#mail-qwen-}"
  cpuinfo
  step llama llama_bins
  case "$size" in
    0.6b) R=unsloth/Qwen3-0.6B-GGUF; F=Qwen3-0.6B-Q4_K_M.gguf; LIM=0;;
    1.7b) R=unsloth/Qwen3-1.7B-GGUF; F=Qwen3-1.7B-Q4_K_M.gguf; LIM=0;;
    4b) R=Qwen/Qwen3-4B-GGUF; F=Qwen3-4B-Q4_K_M.gguf; LIM=200;;
  esac
  step fetch fetch $R main $F "$M/gguf"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step eval timeout 100m python3 "$B/py/mail_eval.py" --mails "$OUT/mail_synth.jsonl" --rules "$B/data/mail_rules.json" --engine llama --server "$M/llama/llama-server" --gguf "$M/gguf/$F" --limit $LIM --out "$OUT/mail_qwen_$size.json"
  ;;
meet-*)
  size="${1#meet-}"
  cpuinfo
  step llama llama_bins
  case "$size" in
    0.6b) R=unsloth/Qwen3-0.6B-GGUF; F=Qwen3-0.6B-Q4_K_M.gguf; N=12;;
    1.7b) R=unsloth/Qwen3-1.7B-GGUF; F=Qwen3-1.7B-Q4_K_M.gguf; N=12;;
    4b) R=Qwen/Qwen3-4B-GGUF; F=Qwen3-4B-Q4_K_M.gguf; N=6;;
    none) R=""; F=none; N=12;;
  esac
  [ -n "$R" ] && step fetch fetch $R main $F "$M/gguf"
  step ami bash -c "curl -sL -o '$M/ami.zip' https://groups.inf.ed.ac.uk/ami/AMICorpusAnnotations/ami_public_manual_1.6.2.zip && echo 'b56e5babb2496b8795deeeda7e71178d7fbc9963f94276cf2a3f4b56ebbc9f9d  $M/ami.zip' | sha256sum -c -"
  step prep python3 -I "$B/py/meet_prep.py" "$M/ami.zip" 12 "$M/ami"
  G="$M/gguf/$F"; [ "$F" = none ] && G=none
  step eval timeout 105m python3 "$B/py/meet_eval.py" --meetings "$M/ami" --server "$M/llama/llama-server" --gguf "$G" --count $N --out "$OUT/meet_$size.json"
  ;;
*)
  echo "unknown mode ${1:-}"; exit 2;;
esac
echo "ALL DONE"
