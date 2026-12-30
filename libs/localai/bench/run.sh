#!/usr/bin/env bash
# run.sh <mode>: the measurements of the on-device AI design, on a GitHub runner (scripts/remote.sh run <ref> ubuntu-22.04 'bash libs/localai/bench/run.sh <mode>').
# Modes: tokenizer | kev-file | candle-parity | candle-kev | kev-checks | kev-layers | apps-proof | runtime-kev | runtime-qwen-gguf | runtime-qwen-onnx | mail-kev | mail-qwen-0.6b | mail-qwen-1.7b | mail-qwen-4b | meet-<0.6b|1.7b|4b>
# Each STEP prints "STEP <name> exit <code>"; read those, not the workflow conclusion. Results are in libs/localai/bench/out.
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
  SUM=d828abdba8981fcc06b38001a682f7521c86580f0d9a5a246bb3853910654d90
  curl -sfL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$M/llama.tgz" "https://github.com/ggml-org/llama.cpp/releases/download/$TAG/llama-$TAG-bin-ubuntu-x64.tar.gz" || return 1
  echo "$SUM  $M/llama.tgz" | sha256sum -c - || return 1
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
  step parity_kev bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_TOKENIZER_JSON='$M/kevtok/tokenizer.json' AZUL_LOCALAI_TOKENIZER_REF='$OUT/tok_ref_kev.json' cargo test -p azlin-localai --features bench-inputs --release --lib tokenizer_parity -- --nocapture 2>&1 | tail -60"
  step parity_qwen bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_TOKENIZER_JSON='$M/qwen3/tokenizer.json' AZUL_LOCALAI_TOKENIZER_REF='$OUT/tok_ref_qwen.json' cargo test -p azlin-localai --features bench-inputs --release --lib tokenizer_parity -- --nocapture 2>&1 | tail -60"
  ;;
candle-parity)
  # LAI-4: the candle Generator (libs/localai-candle) against llama.cpp on 20 prompts, then its speed and memory.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/libs/localai-candle"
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
  step unit_loader bash -c "set -o pipefail; cd '$REPO' && cargo test -p azlin-localai --features loader --release --lib loader 2>&1 | tail -30"
  # the loader's own lints (a lint in another module's test file is not this check's business)
  step clippy_loader bash -c "cd '$REPO' && cargo clippy -p azlin-localai --features loader --all-targets --no-deps -- -D warnings > '$OUT/clippy_loader.txt' 2>&1; tail -5 '$OUT/clippy_loader.txt'; ! grep -n 'loader' '$OUT/clippy_loader.txt'"
  step loader_real bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_CANDLE_LIB='$CT/target/release/libazul_localai_candle.so' AZUL_LOCALAI_CANDLE_GGUF='$M/gguf/Qwen3-0.6B-Q4_K_M.gguf' AZUL_LOCALAI_CANDLE_TOKENIZER='$M/qwen3/tokenizer.json' cargo test -p azlin-localai --features loader,bench-inputs --release --lib loader_real -- --nocapture 2>&1 | tail -40"
  for g in Qwen3-0.6B-Q4_K_M Qwen3-0.6B-Q8_0 Qwen3-1.7B-Q4_K_M; do
    step "ref $g" python3 "$B/py/gen_ref.py" llama "$OUT/parity_prompts.json" "$M/llama/llama-server" "$M/gguf/$g.gguf" 32 "$OUT/ref_$g.json"
    step "candle $g" env RAYON_NUM_THREADS=4 "$CB" parity "$M/gguf/$g.gguf" "$M/qwen3/tokenizer.json" "$OUT/parity_prompts.json" 32 "$OUT/cand_$g.json" 1.0
    step "compare $g" python3 "$B/py/cmp_parity.py" "$OUT/ref_$g.json" "$OUT/cand_$g.json" 12
    step "forced $g" env RAYON_NUM_THREADS=4 "$CB" forced "$M/gguf/$g.gguf" "$M/qwen3/tokenizer.json" "$OUT/parity_prompts.json" "$OUT/ref_$g.json" "$OUT/forced_$g.json"
    step "cmp_forced $g" python3 "$B/py/cmp_forced.py" "$OUT/ref_$g.json" "$OUT/forced_$g.json" 0.25
  done
  # a control: llama.cpp against itself with the K and V caches in f32 and no flash attention, which is what candle computes
  g=Qwen3-0.6B-Q4_K_M
  step "ref f32kv $g" python3 "$B/py/gen_ref.py" llama "$OUT/parity_prompts.json" "$M/llama/llama-server" "$M/gguf/$g.gguf" 32 "$OUT/ref_f32kv_$g.json" -fa off -ctk f32 -ctv f32
  step "control llama default vs f32kv" python3 "$B/py/cmp_parity.py" "$OUT/ref_$g.json" "$OUT/ref_f32kv_$g.json" 12
  step "candle vs llama f32kv" python3 "$B/py/cmp_parity.py" "$OUT/ref_f32kv_$g.json" "$OUT/cand_$g.json" 12
  step "forced f32kv $g" env RAYON_NUM_THREADS=4 "$CB" forced "$M/gguf/$g.gguf" "$M/qwen3/tokenizer.json" "$OUT/parity_prompts.json" "$OUT/ref_f32kv_$g.json" "$OUT/forced_f32kv_$g.json"
  step "forced vs llama f32kv" python3 "$B/py/cmp_forced.py" "$OUT/ref_f32kv_$g.json" "$OUT/forced_f32kv_$g.json" 0.25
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
kev-file)
  # The Kev GGUF of the catalog and nothing else, from the pinned adapter and base model: models/kevgguf/kev-q4k.gguf. The same steps as
  # candle-kev below, without its measurements. scripts/publish_model.sh runs it and compares the file with the catalog.
  set -e
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/libs/localai-candle"
  (cd "$CT" && CARGO_TARGET_DIR="$CT/target" cargo build --locked --release --bin parity_gen)
  python3 -m venv "$M/venv"
  . "$M/venv/bin/activate"
  python3 -m pip install --quiet --disable-pip-version-check torch --index-url https://download.pytorch.org/whl/cpu
  python3 -m pip install --quiet --disable-pip-version-check safetensors gguf numpy
  K=jaredpalmer/kev-0.6b; KREV=dece6dba8d43f0f7ded45e9f5b9df12474d90843
  for f in adapter_model.safetensors adapter_config.json head.pt; do fetch $K $KREV $f "$M/kevsrc"; done
  for f in model.safetensors config.json; do fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd $f "$M/qwen3base"; done
  python3 "$B/py/kev_convert.py" "$M/kevsrc" "$M/qwen3base" "$M/kevgguf"
  "$CT/target/release/parity_gen" kev-pack "$M/kevgguf/kev-f16.gguf" "$M/kevgguf/kev-q4k.gguf" q4k
  ;;
candle-kev)
  # LAI-5: Kev on candle. Converts the published adapter and head to a GGUF file ON THE RUNNER (never uploaded: it stays under models/, which is
  # not in the artifacts), packs it to 8 and 4 bits, checks the logits against onnxruntime and against a plain fp32 torch forward, logs the
  # size and SHA-384 of the files, measures the speed, then the AUC per rule on the 360 mails against the onnxruntime numbers.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/libs/localai-candle"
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
  for v in q4k q8_0 f16; do
    step "kev $v" env RAYON_NUM_THREADS=4 "$CB" kev "$M/kevgguf/kev-$v.gguf" "$OUT/kev_ref.json" "$OUT/kev_cand_$v.json" "$M/kevsrc/tokenizer.json"
    step "cmp $v" python3 "$B/py/kev_cmp.py" scores "$OUT/kev_ref.json" "$OUT/kev_cand_$v.json" "$v"
  done
  step lib bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --lib 2>&1 | tail -20"
  step loader_real_kev bash -c "set -o pipefail; cd '$REPO' && AZUL_LOCALAI_CANDLE_LIB='$CT/target/release/libazul_localai_candle.so' AZUL_LOCALAI_CANDLE_KEV='$M/kevgguf/kev-q4k.gguf' AZUL_LOCALAI_CANDLE_TOKENIZER='$M/kevsrc/tokenizer.json' cargo test -p azlin-localai --features loader,bench-inputs --release --lib loader_real -- --nocapture 2>&1 | tail -40"
  for v in q4k q8_0; do
    step "speed $v" bash -c "set -o pipefail; RAYON_NUM_THREADS=4 '$CB' kev-speed '$M/kevgguf/kev-$v.gguf' '$M/kevsrc/tokenizer.json' '$OUT/mail_synth.jsonl' '$RULES' 8 2 | tee '$OUT/kev_speed_$v.jsonl'"
  done
  step onnx_eval python3 "$B/py/mail_eval.py" --mails "$OUT/mail_synth.jsonl" --rules "$RULES" --engine kev --model-dir "$M/kev" --variant q4 --out "$OUT/mail_kev_q4.json"
  for v in q4k q8_0; do
    step "mail $v" env RAYON_NUM_THREADS=4 "$CB" kev-mail "$M/kevgguf/kev-$v.gguf" "$M/kevsrc/tokenizer.json" "$OUT/mail_synth.jsonl" "$RULES" "$OUT/kev_mail_$v.json"
    step "auc $v" python3 "$B/py/kev_cmp.py" auc "$OUT/mail_synth.jsonl" "$RULES" "$OUT/kev_mail_$v.json" "$OUT/mail_kev_q4.json" "$v"
  done
  ;;
kev-checks)
  # LAI-5: is the forward pass of Kev on candle exact? The f16 file is read by the runtime; torch gets the SAME weights (every matrix of the
  # merged model rounded to float16 and back) and the same block-causal layout. What is left between the two scores is the runtime's own
  # arithmetic. The yardstick is a float64 run of the same weights (rotary tables in float64 too): float32 arithmetic has an error of its
  # own, so the bars are on the error against float64: no score further than 1e-3, a mean under 1e-4, no decision that flips (the f16
  # weights move a score by about 0.04). Hugging Face's float32 run is printed next to it. No onnxruntime, no ONNX file. `kev-checks exact-only` stops after that check.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/libs/localai-candle"
  RULES="$B/data/mail_rules.json"
  step build bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --bin parity_gen 2>&1 | tail -30"
  CB="$CT/target/release/parity_gen"
  step pip_torch python3 -m pip install --quiet --disable-pip-version-check torch --index-url https://download.pytorch.org/whl/cpu
  step pip pip_needs transformers safetensors gguf tokenizers numpy
  K=jaredpalmer/kev-0.6b; KREV=dece6dba8d43f0f7ded45e9f5b9df12474d90843
  for f in adapter_model.safetensors adapter_config.json head.pt tokenizer.json; do step "fetch $f" fetch $K $KREV $f "$M/kevsrc"; done
  step fetch_base fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd model.safetensors "$M/qwen3base"
  step fetch_base_cfg fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd config.json "$M/qwen3base"
  step convert python3 "$B/py/kev_convert.py" "$M/kevsrc" "$M/qwen3base" "$M/kevgguf"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step ref python3 "$B/py/kev_ref.py" "$OUT/mail_synth.jsonl" "$RULES" - "$M/kevgguf/merged" 24 "$OUT/kev_ref_exact.json" "$M/kevsrc" f64
  step kev_f16 env RAYON_NUM_THREADS=4 "$CB" kev "$M/kevgguf/kev-f16.gguf" "$OUT/kev_ref_exact.json" "$OUT/kev_cand_f16_exact.json" "$M/kevsrc/tokenizer.json"
  step exact python3 "$B/py/kev_cmp.py" exact "$OUT/kev_ref_exact.json" "$OUT/kev_cand_f16_exact.json" f16
  # what each file costs against the merged model in float32 (no bar): f16, Q8_0 and the shipped Q4K
  step pack_q8 "$CB" kev-pack "$M/kevgguf/kev-f16.gguf" "$M/kevgguf/kev-q8_0.gguf" q8_0
  step pack_q4k "$CB" kev-pack "$M/kevgguf/kev-f16.gguf" "$M/kevgguf/kev-q4k.gguf" q4k
  step fp32_f16 python3 "$B/py/kev_cmp.py" fp32 "$OUT/kev_ref_exact.json" "$OUT/kev_cand_f16_exact.json" f16
  for v in q8_0 q4k; do
    step "kev_$v" env RAYON_NUM_THREADS=4 "$CB" kev "$M/kevgguf/kev-$v.gguf" "$OUT/kev_ref_exact.json" "$OUT/kev_cand_${v}_exact.json" "$M/kevsrc/tokenizer.json"
    step "fp32_$v" python3 "$B/py/kev_cmp.py" fp32 "$OUT/kev_ref_exact.json" "$OUT/kev_cand_${v}_exact.json" $v
  done
  if [ "${2:-}" = "exact-only" ]; then echo "ALL DONE"; exit 0; fi
  # LAI-10, the public part: the shipped file (Q4K) on real mail text of the Apache SpamAssassin public corpus (spam against ham; see the
  # top of py/corpus_eval.py for what it can and cannot say). The mail text stays under models/, which is not in the artifacts.
  step corpus_fetch bash -c ". '$B/../../azci-tools/fetch.sh' && fetch https://spamassassin.apache.org/old/publiccorpus/20030228_spam_2.tar.bz2 40bc444c596ff3e71505ae334f115b16f9b946786ee68f09b921b6b99217fd00 '$M/corpus_spam.tar.bz2' && fetch https://spamassassin.apache.org/old/publiccorpus/20030228_easy_ham_2.tar.bz2 b4bd3dc5ae5b40f38e99a0e41ad7d16b428b56e818e3a6ffa07330d62004dd38 '$M/corpus_ham.tar.bz2'"
  step corpus_prep python3 -I "$B/py/corpus_eval.py" prep "$M/corpus_spam.tar.bz2" "$M/corpus_ham.tar.bz2" "$M/corpus.jsonl" 400
  step corpus_kev env RAYON_NUM_THREADS=4 "$CB" kev-mail "$M/kevgguf/kev-q4k.gguf" "$M/kevsrc/tokenizer.json" "$M/corpus.jsonl" "$RULES" "$OUT/kev_corpus_q4k.json"
  step corpus_eval python3 -I "$B/py/corpus_eval.py" eval "$M/corpus.jsonl" "$OUT/kev_corpus_q4k.json"
  ;;
kev-layers)
  # LAI-5: where does the candle forward pass of Kev leave the exact numbers? The f16 file is run by candle (hidden states after the
  # embedding, every layer and the final norm, `parity_gen kev-trace`) and by Hugging Face in float32 and in float64 with the same weights;
  # py/kev_layers.py prints the distance to the float64 run per stage. The stage where candle leaves the noise of float32 is the answer.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/libs/localai-candle"
  RULES="$B/data/mail_rules.json"
  step build bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --bin parity_gen 2>&1 | tail -30"
  CB="$CT/target/release/parity_gen"
  step test_candle bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo test --release --lib 2>&1 | tail -15"
  step pip_torch python3 -m pip install --quiet --disable-pip-version-check torch --index-url https://download.pytorch.org/whl/cpu
  step pip pip_needs transformers safetensors gguf tokenizers numpy
  K=jaredpalmer/kev-0.6b; KREV=dece6dba8d43f0f7ded45e9f5b9df12474d90843
  for f in adapter_model.safetensors adapter_config.json head.pt tokenizer.json; do step "fetch $f" fetch $K $KREV $f "$M/kevsrc"; done
  step fetch_base fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd model.safetensors "$M/qwen3base"
  step fetch_base_cfg fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd config.json "$M/qwen3base"
  step convert python3 "$B/py/kev_convert.py" "$M/kevsrc" "$M/qwen3base" "$M/kevgguf"
  step gen python3 -I "$B/py/gen_mail.py" 360 20261209 "$OUT/mail_synth.jsonl"
  step ref python3 "$B/py/kev_ref.py" "$OUT/mail_synth.jsonl" "$RULES" - "$M/kevgguf/merged" 2 "$OUT/kev_ref_layers.json" "$M/kevsrc"
  for i in 0 1; do
    step "trace$i" env RAYON_NUM_THREADS=4 "$CB" kev-trace "$M/kevgguf/kev-f16.gguf" "$OUT/kev_ref_layers.json" $i "$M/kev_trace$i.bin" "$M/kevsrc/tokenizer.json"
    step "trace_layer0_$i" env RAYON_NUM_THREADS=4 "$CB" kev-trace-layer "$M/kevgguf/kev-f16.gguf" "$OUT/kev_ref_layers.json" $i 0 "$M/kev_inner0_$i.bin" "$M/kevsrc/tokenizer.json"
    step "layers$i" python3 "$B/py/kev_layers.py" "$M/kevgguf/merged" "$OUT/kev_ref_layers.json" $i "$M/kev_trace$i.bin" "$OUT/kev_layers$i.json" 0 "$M/kev_inner0_$i.bin"
  done
  step trace_layer1 env RAYON_NUM_THREADS=4 "$CB" kev-trace-layer "$M/kevgguf/kev-f16.gguf" "$OUT/kev_ref_layers.json" 0 1 "$M/kev_inner1_0.bin" "$M/kevsrc/tokenizer.json"
  step layer1 python3 "$B/py/kev_layers.py" "$M/kevgguf/merged" "$OUT/kev_ref_layers.json" 0 "$M/kev_trace0.bin" "$OUT/kev_layers0_inner1.json" 1 "$M/kev_inner1_0.bin"
  ;;
apps-proof)
  # LAI-15: the apps with the REAL models on small fixtures. The AzMail sorting pass (Kev) and the AzMeet notes (Qwen3) go through the
  # runtime library the way an app does: the files are installed into a models folder with the store (every file is checked against the
  # SHA-384 pin of the catalog), the runtime is found by AZLIN_LOCALAI_RUNTIME, the apps' own functions run. The Kev GGUF is converted on
  # this runner from the public adapter and the public base model and is never uploaded. Run with scripts/remote.sh --codegen: the apps
  # link the real libazul. Read the STEP lines and the "test result:" lines, not the workflow conclusion.
  cpuinfo
  REPO="$(cd "$B/../../.." && pwd)"
  CT="$REPO/libs/localai-candle"
  S="$M/proofsrc"; STORE="$M/proofstore"
  step unit_localai bash -c "set -o pipefail; cd '$REPO' && env -u CARGO_TARGET_DIR cargo test -p azlin-localai 2>&1 | tail -12"
  step unit_localai_loader bash -c "set -o pipefail; cd '$REPO' && env -u CARGO_TARGET_DIR cargo test -p azlin-localai --features loader 2>&1 | tail -12"
  step clippy_localai bash -c "set -o pipefail; cd '$REPO' && env -u CARGO_TARGET_DIR cargo clippy -p azlin-localai --all-targets --no-deps -- -D warnings 2>&1 | tail -30"
  step clippy_localai_loader bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo clippy -p azlin-localai --features loader --all-targets --no-deps -- -D warnings > '$OUT/clippy_localai_loader.txt' 2>&1; echo \"clippy exit \$?\"; tail -25 '$OUT/clippy_localai_loader.txt'"
  step check_appkit bash -c "set -o pipefail; cd '$REPO' && env -u CARGO_TARGET_DIR cargo check -p azlin-appkit --features azul --tests 2>&1 | tail -30"
  step build_pack bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --bin parity_gen 2>&1 | tail -20"
  CB="$CT/target/release/parity_gen"
  step build_runtime bash -c "set -o pipefail; cd '$CT' && CARGO_TARGET_DIR='$CT/target' cargo build --release --lib 2>&1 | tail -20; ls -l '$CT/target/release/libazul_localai_candle.so'"
  step pip_torch python3 -m pip install --quiet --disable-pip-version-check torch --index-url https://download.pytorch.org/whl/cpu
  step pip pip_needs transformers safetensors gguf onnxruntime tokenizers numpy
  K=jaredpalmer/kev-0.6b; KREV=dece6dba8d43f0f7ded45e9f5b9df12474d90843
  for f in adapter_model.safetensors adapter_config.json head.pt tokenizer.json; do step "fetch $f" fetch $K $KREV $f "$M/kevsrc"; done
  step fetch_base fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd model.safetensors "$M/qwen3base"
  step fetch_base_cfg fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd config.json "$M/qwen3base"
  step convert python3 "$B/py/kev_convert.py" "$M/kevsrc" "$M/qwen3base" "$M/kevgguf"
  step pack_q4k "$CB" kev-pack "$M/kevgguf/kev-f16.gguf" "$M/kevgguf/kev-q4k.gguf" q4k
  step kev_sizes bash -c "ls -l '$M/kevgguf/kev-q4k.gguf' && sha384sum '$M/kevgguf/kev-q4k.gguf'"
  # the writers and the tokenizer at the commits of the catalog (what the Download button fetches)
  step fetch_tok fetch Qwen/Qwen3-0.6B c1899de289a04d12100db370d81485cdf75e47ca tokenizer.json "$M/proof/tok"
  step fetch_w06 fetch unsloth/Qwen3-0.6B-GGUF 50968a4468ef4233ed78cd7c3de230dd1d61a56b Qwen3-0.6B-Q4_K_M.gguf "$M/proof/w06"
  step fetch_w17 fetch unsloth/Qwen3-1.7B-GGUF d7f544eead698dbd1f15126ef60b45a1e1933222 Qwen3-1.7B-Q4_K_M.gguf "$M/proof/w17"
  step tokenizers_same bash -c "sha256sum '$M/kevsrc/tokenizer.json' '$M/proof/tok/tokenizer.json'"
  proof_layout() (
    set -e
    mkdir -p "$S/kev-0.6b-gguf" "$S/qwen3-0.6b" "$S/qwen3-1.7b"
    ln -sf "$M/kevgguf/kev-q4k.gguf" "$S/kev-0.6b-gguf/kev-0.6b-q4k.gguf"
    ln -sf "$M/proof/w06/Qwen3-0.6B-Q4_K_M.gguf" "$S/qwen3-0.6b/Qwen3-0.6B-Q4_K_M.gguf"
    ln -sf "$M/proof/w17/Qwen3-1.7B-Q4_K_M.gguf" "$S/qwen3-1.7b/Qwen3-1.7B-Q4_K_M.gguf"
    for d in kev-0.6b-gguf qwen3-0.6b qwen3-1.7b; do ln -sf "$M/proof/tok/tokenizer.json" "$S/$d/tokenizer.json"; done
    ls -lR "$S"
  )
  step layout proof_layout
  export AZLIN_PROOF_SOURCE="$S" AZLIN_LOCALAI_PROOF_MODELS="$STORE" AZLIN_LOCALAI_RUNTIME="$CT/target/release/libazul_localai_candle.so"
  step install bash -c "set -o pipefail; cd '$REPO' && env -u CARGO_TARGET_DIR cargo test -p azlin-localai --features loader --release --lib proof_install -- --ignored --nocapture 2>&1 | tail -30"
  step store_listing bash -c "ls -lR '$STORE' | head -40"
  step libazul bash -c "set -o pipefail; cd '$REPO' && env -u CARGO_TARGET_DIR cargo build -p azul-dll --features build-dll 2>&1 | tail -15"
  export AZ_LINK_PATH="$REPO/target/debug" LD_LIBRARY_PATH="$REPO/target/debug"
  step mail_test bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo test -p azlin-mail --lib > '$OUT/mail.txt' 2>&1; c=\$?; tail -6 '$OUT/mail.txt'; grep -E '^test .* FAILED|panicked|^error' -A4 '$OUT/mail.txt' | head -60; exit \$c"
  step mail_proof bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo test -p azlin-mail --lib the_kev_model_sorts -- --ignored --nocapture > '$OUT/mail_proof.txt' 2>&1; c=\$?; sed -n '/^running /,\$p' '$OUT/mail_proof.txt' | head -80; exit \$c"
  step meet_test bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo test -p azlin-meet --lib > '$OUT/meet.txt' 2>&1; c=\$?; tail -6 '$OUT/meet.txt'; grep -E '^test .* FAILED|panicked|^error' -A4 '$OUT/meet.txt' | head -60; exit \$c"
  step meet_proof bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo test -p azlin-meet --lib write_notes_local_test -- --ignored --nocapture --test-threads=1 > '$OUT/meet_proof.txt' 2>&1; c=\$?; sed -n '/^running /,\$p' '$OUT/meet_proof.txt' | head -150; exit \$c"
  MINE='ai_page\.rs|ai_remote\.rs|local\.rs|local_test\.rs|fetch\.rs|copy_fetch_test\.rs|ai_local_test\.rs|write_notes|azul-mail/src/lib\.rs'
  step clippy_appkit bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo clippy -p azlin-appkit --features azul --all-targets --no-deps -- -D warnings > '$OUT/clippy_appkit.txt' 2>&1; echo \"clippy exit \$?\"; grep -c '^warning\\|^error' '$OUT/clippy_appkit.txt'; grep -E '^ +--> .*($MINE)' '$OUT/clippy_appkit.txt' | head -20"
  step clippy_mail bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo clippy -p azlin-mail --all-targets --no-deps -- -D warnings > '$OUT/clippy_mail.txt' 2>&1; echo \"clippy exit \$?\"; grep -c '^warning\\|^error' '$OUT/clippy_mail.txt'; grep -E '^ +--> .*($MINE)' '$OUT/clippy_mail.txt' | head -20"
  step clippy_meet bash -c "cd '$REPO' && env -u CARGO_TARGET_DIR cargo clippy -p azlin-meet --all-targets --no-deps -- -D warnings > '$OUT/clippy_meet.txt' 2>&1; echo \"clippy exit \$?\"; grep -c '^warning\\|^error' '$OUT/clippy_meet.txt'; grep -E '^ +--> .*($MINE)' '$OUT/clippy_meet.txt' | head -20"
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
