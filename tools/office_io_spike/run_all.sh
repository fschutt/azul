#!/usr/bin/env bash
# run_all.sh: the whole spike on one runner (ubuntu-22.04). Output: office-io-out/ (summary.md and the TSV files).
#   FEATURES names the features to build (default: silurus oxide docxrs docxrust calamine xlsxwriter umya ironcalc pptxrs; the heavy ones: 'ooxmlsdk betteroffice bo_pptx_parse')
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash tools/office_io_spike/run_all.sh' --artifacts $'office-io-out/*.tsv\noffice-io-out/*.md\noffice-io-out/*.txt\noffice-io-out/samples/**'
# Every step logs its own result; a step that fails does not stop the ones after it.
set -uo pipefail
ROOT="$PWD"
SPIKE="$ROOT/tools/office_io_spike"
OUT="$ROOT/office-io-out"
WORK="$ROOT/office-io-work"
BIN="$WORK/bin"
mkdir -p "$OUT/samples" "$WORK" "$BIN"

echo "=== packages"
if [ -z "${NO_LO:-}" ]; then
  ( sudo apt-get update -qq || true; sudo apt-get install -y -qq libreoffice-writer libreoffice-calc libreoffice-impress poppler-utils time >"$WORK/apt.log" 2>&1; echo "apt exit $?" >>"$WORK/apt.log" ) &
  APT=$!
else
  APT=""
fi

echo "=== corpus"
bash "$SPIKE/fetch_corpus.sh" "$WORK/corpus" 2>&1 | tee "$OUT/corpus.txt" | tail -20
python3 "$SPIKE/make_hostile.py" "$WORK/hostile" 2>&1 | tee -a "$OUT/corpus.txt"

echo "=== build"
cd "$SPIKE" || exit 1
export CARGO_TARGET_DIR="$WORK/target"
: > "$OUT/build.tsv"
printf 'feature\tbuild_s\tbinary_bytes\tunique_crates\tresult\n' > "$OUT/build.tsv"
for f in base ${FEATURES:-silurus oxide docxrs docxrust calamine xlsxwriter umya ironcalc pptxrs}; do
  start=$(date +%s)
  if cargo build --release --features "$f" >"$WORK/build_$f.log" 2>&1; then res=ok; else res=FAILED; fi
  secs=$(( $(date +%s) - start ))
  if [ "$res" = ok ]; then cp "$CARGO_TARGET_DIR/release/probe" "$BIN/probe_$f"; fi
  size=$(stat -c %s "$BIN/probe_$f" 2>/dev/null || echo 0)
  crates=$(cargo tree --features "$f" -e normal --prefix none 2>/dev/null | sort -u | wc -l)
  printf '%s\t%s\t%s\t%s\t%s\n' "$f" "$secs" "$size" "$crates" "$res" >> "$OUT/build.tsv"
  [ "$res" = ok ] || { echo "--- build $f failed:"; grep -E '^(error|warning: unused)' -A6 "$WORK/build_$f.log" | head -40; cp "$WORK/build_$f.log" "$OUT/build_$f.log"; }
done
cat "$OUT/build.tsv"
cd "$ROOT" || exit 1

echo "=== probes"
python3 "$SPIKE/run_probes.py" "$BIN" "$WORK/corpus" "$WORK/hostile" "$OUT" --roundtrip 2>&1 | tail -5

python3 "$SPIKE/cmp_xlsx.py" "$BIN" "$WORK/corpus" "$OUT" 2>&1 | tail -3
python3 "$SPIKE/xlsx_loss.py" "$WORK/corpus" "$OUT" 2>&1 | tail -3

echo "=== samples"
for spec in "oxide:oxide_docx:docx" "oxide:oxide_xlsx:xlsx" "oxide:oxide_pptx:pptx" "docxrs:docxrs_docx:docx" "xlsxwriter:xlsxwriter_xlsx:xlsx" "ironcalc:ironcalc_xlsx:xlsx" "pptxrs:pptxrs_pptx:pptx"; do
  IFS=: read -r feat lib ext <<<"$spec"
  [ -x "$BIN/probe_$feat" ] || continue
  echo "x" > "$WORK/empty.in"
  "$BIN/probe_$feat" "$lib" sample "$WORK/empty.in" "$OUT/samples/${lib}.$ext" | tee -a "$OUT/samples.log"
done

echo "=== libreoffice"
if [ -z "${NO_LO:-}" ]; then
  wait $APT; cat "$WORK/apt.log" | tail -2
  python3 "$SPIKE/lo_checks.py" "$WORK" "$OUT" 2>&1 | tail -20
fi
# the HTML a docx becomes in office_oxide, for a look
[ -x "$BIN/probe_oxide" ] && "$BIN/probe_oxide" oxide_docx html "$(ls "$WORK/corpus/docx/"* | head -1)" "$OUT/sample_oxide.html" | tee -a "$OUT/samples.log"

echo "=== dumps"
mkdir -p "$OUT/dumps"
for fmt in docx xlsx pptx; do
  # the five smallest real files that are over 20 KB: enough to have formatting in them
  for f in $(find "$WORK/corpus/$fmt" -type f -size +20k -size -300k | sort | head -5); do
    b=$(basename "$f")
    [ -x "$BIN/probe_silurus" ] && "$BIN/probe_silurus" "silurus_$fmt" dump "$f" "$OUT/dumps/silurus__$b.json" >/dev/null
    [ -x "$BIN/probe_oxide" ] && "$BIN/probe_oxide" "oxide_$fmt" dump "$f" "$OUT/dumps/oxide__$b.json" >/dev/null
  done
done
ls "$OUT/dumps" | head -40

echo "=== summary"
python3 "$SPIKE/summarize.py" "$OUT" > "$OUT/summary.md" 2>"$OUT/summary.err"
cat "$OUT/summary.md" | head -150
echo "=== done"
