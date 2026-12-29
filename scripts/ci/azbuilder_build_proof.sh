#!/usr/bin/env bash
# azbuilder_build_proof.sh: AzBuilder built the way the demos run builds it (its own static libazul with the debug server,
# [lib.desktop-debug] of scripts/demo_apps.toml, linked into the executable) and started with nothing set: scripts/ci/azbuilder_proof.py.
# One job on one Linux runner, for the work on the app and its library; the demos run does the same in its own jobs (demos.yml: Editor proof).
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/azbuilder_build_proof.sh' --codegen --artifacts 'azbuilder-proof/*.png
#   azbuilder-proof/*.json
#   azbuilder-proof/*.md
#   azbuilder-proof/*/stderr.txt
#   azbuilder-proof/*.html
#   azbuilder-proof/*.txt
#   demo-out/libs/*/libazul.info.json'
#
# About 25 minutes for the library, a minute for the app, two for the proof. Nothing built here is published.
set -euxo pipefail
leg=linux
variant=desktop-debug

if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL /usr/local/lib/android 2>/dev/null || true
  sudo apt-get update -qq || true
  sudo apt-get install -y clang libgl1-mesa-dev libx11-dev libv4l-dev xvfb libgl1-mesa-dri fonts-dejavu-core x11-apps imagemagick tesseract-ocr
  python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || exit 1
fi

mkdir -p demo-out/libs demo-out/apps demo-out/results
python3 scripts/demo_apps.py plan --only AzBuilder | tee demo-out/plan.txt
IFS='|' read -r lib_file target plan_apps < <(python3 - "$leg" "$variant" <<'PY'
import json, sys
leg, variant = sys.argv[1:]
plan = {}
for line in open("demo-out/plan.txt"):
    key, _, value = line.rstrip("\n").partition("=")
    plan[key] = value
for e in json.loads(plan["apps_linux"])["include"]:
    if e["leg"] == leg and e["lib_artifact"] == f"demolib-{leg}-{variant}":
        print("|".join(["libazul.a", e["target"], e["apps"]]))
        sys.exit(0)
sys.exit("the plan has no AzBuilder group for " + leg)
PY
)
features="$(python3 scripts/demo_apps.py features "$leg" "$variant")"
echo "== $variant ($leg): $features"
start=$(date +%s)
bash scripts/demo_lib.sh desktop "$target" "$features" "demo-out/libs/demolib-$leg-$variant"
echo "LIB $variant SECONDS: $(( $(date +%s) - start ))"

start=$(date +%s)
args=(desktop --leg "$leg" --apps "$plan_apps" --lib "demo-out/libs/demolib-$leg-$variant/$lib_file" --out demo-out/apps --results demo-out/results)
[ -n "$target" ] && args+=(--target "$target")
python3 scripts/demo_build.py "${args[@]}"
echo "APPS SECONDS: $(( $(date +%s) - start ))"
ls -la demo-out/apps demo-out/libs/*
python3 -c 'import json,sys; r=json.load(open("demo-out/results/AzBuilder.linux.result.json")); print(r["status"], r.get("size"), r.get("shipped_size"), r.get("seconds"), (r.get("first_error") or "")[:300]); sys.exit(0 if r["status"]=="built" else 1)'

python3 scripts/ci/azbuilder_proof.py --app demo-out/apps/AzBuilder-linux --out azbuilder-proof
