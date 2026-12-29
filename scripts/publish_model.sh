#!/usr/bin/env bash
# publish_model.sh [FILE]: makes the mail sorter's model file (Kev-0.6B, GGUF, 4 bits) as the apps' catalog pins it, writes its
# model card, and prints what the owner uploads and the line to change. It uploads nothing and signs in nowhere.
#
#   scripts/publish_model.sh                     makes the file (Linux, x86-64 with AVX2; about 8 GB of disk)
#   scripts/publish_model.sh kev-0.6b-q4k.gguf   takes a file that was made before
#
# Result: target/model-kev-0.6b/{kev-0.6b-q4k.gguf,README.md,LICENSE}
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CATALOG="$ROOT/libs/localai/src/catalog.rs"
OUT="$ROOT/target/model-kev-0.6b"
NAME=kev-0.6b-q4k.gguf
LICENCE_SHA256=cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30

note() { printf '%s\n' "$*"; }
stop() { printf 'publish_model: %s\n' "$*" >&2; exit 1; }

if [ $# -gt 1 ]; then stop "usage: publish_model.sh [FILE]"; fi
if [ $# -eq 1 ]; then
  FILE=$1
else
  [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || stop "the file is made on Linux x86-64; name a file that was made there"
  bash "$ROOT/libs/localai/bench/run.sh" kev-file
  FILE="$ROOT/libs/localai/bench/models/kevgguf/kev-q4k.gguf"
fi
[ -f "$FILE" ] || stop "$FILE: no such file"

# The size and the pin of the catalog are the only judge: a file made another way is another model to every app.
python3 -I - "$CATALOG" "$FILE" "$NAME" <<'PY'
import hashlib, re, sys
catalog, path, name = sys.argv[1:4]
text = open(catalog, encoding="utf-8").read()
found = re.search(r'name: "%s",\s*url: [^,]+,\s*bytes: ([0-9_]+),\s*pin: "33:([0-9a-f]{96})",\s*upstream_sha256: "([0-9a-f]{64})"' % re.escape(name), text)
if not found:
    sys.exit(f"publish_model: the catalog has no {name}")
size, pin, sha256 = int(found[1].replace("_", "")), found[2], found[3]
a, b, n = hashlib.sha384(), hashlib.sha256(), 0
with open(path, "rb") as f:
    while block := f.read(1 << 20):
        a.update(block); b.update(block); n += len(block)
wrong = [what for what, ok in (("size", n == size), ("SHA-384", a.hexdigest() == pin), ("SHA-256", b.hexdigest() == sha256)) if not ok]
if wrong:
    sys.exit(f"publish_model: {path} is not the file of the catalog ({', '.join(wrong)}): {n} bytes, 33:{a.hexdigest()}")
print(f"the file is the one of the catalog: {n} bytes, 33:{pin}")
PY

mkdir -p "$OUT"
[ "$FILE" -ef "$OUT/$NAME" ] || cp "$FILE" "$OUT/$NAME"
# The text of the licence travels with the weights (section 4a).
curl -fsS --proto '=https' --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$OUT/LICENSE" https://www.apache.org/licenses/LICENSE-2.0.txt
python3 -I - "$OUT/LICENSE" "$LICENCE_SHA256" <<'PY'
import hashlib, sys
path, want = sys.argv[1:3]
got = hashlib.sha256(open(path, "rb").read()).hexdigest()
if got != want:
    sys.exit(f"publish_model: {path} is not the text of the Apache License 2.0 (SHA-256 {got})")
PY
cat > "$OUT/README.md" <<'CARD'
---
license: apache-2.0
language:
- en
base_model:
- jaredpalmer/kev-0.6b
- Qwen/Qwen3-0.6B-Base
tags:
- gguf
- text-classification
---
# Kev-0.6B, GGUF, 4 bits

Answers yes-or-no questions about a text with a probability. AzMail uses it to sort mail on the device.
It does not write text.

## Source

- The adapter and the pointer head: [jaredpalmer/kev-0.6b](https://huggingface.co/jaredpalmer/kev-0.6b)
  at `dece6dba8d43f0f7ded45e9f5b9df12474d90843`, Apache-2.0.
- The base model: [Qwen/Qwen3-0.6B-Base](https://huggingface.co/Qwen/Qwen3-0.6B-Base)
  at `da87bfb608c14b7cf20ba1ce41287e8de496c0cd`, Apache-2.0.

## Changes

The LoRA adapter (r = 16, alpha = 32) is merged into the base weights in 32-bit floats. The matrices are packed
to 4 bits (Q4_K), the norms and the head stay in 32-bit floats. The metadata keys `kev.*` hold the head's size, its
scale, the temperature and the five separator tokens. The scripts are in the azul repository:
`libs/localai/bench/run.sh kev-file` makes the same bytes again.

## Language

English. It was trained with English text only.

## Measured

On 360 synthetic English mails, the area under the ROC curve for each rule (4-bit weights): invoice 1.00, newsletter
1.00, meeting 1.00, needs a reply 0.75, personal 0.75. On 800 mails of the Apache SpamAssassin corpus the newsletter
rule reaches 0.85. Peak memory 849 MB and 2.3 seconds for a mail with five questions on a server with 4 virtual cores.

## Limits

The probabilities are calibrated on English mail and on nothing else. A decision about a person needs a person who looks.
CARD

note
note "ready: $OUT"
note "1. upload the three files, for example to a Hugging Face repository of yours (sign in first: hf auth login):"
note "     hf upload <account>/kev-0.6b-gguf '$OUT' ."
note "2. put the address of $NAME into KEV_GGUF_URL in libs/localai/src/catalog.rs, pinned to the commit of the upload:"
note "     https://huggingface.co/<account>/kev-0.6b-gguf/resolve/<commit>/$NAME"
