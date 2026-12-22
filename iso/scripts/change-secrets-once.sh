#!/usr/bin/env bash
# Changes every secret of one environment once: the keys that secrets are sealed to become P-384 with
# ML-KEM-1024, and what azctl makes itself gets a new value. docs/CHANGE-SECRETS.md says what each step
# is and lists the secrets a provider makes, which are changed there by hand.
#
#   iso/scripts/change-secrets-once.sh trial            shows every step's plan, changes nothing
#   iso/scripts/change-secrets-once.sh trial --run      the same steps, each asked before it runs
#
# A step that fails ends the run. Run it again: a step that is done does nothing.
set -euo pipefail
env=${1:-}
case $env in trial | live) ;; *) sed -n '2,11p' "$0"; exit 2 ;; esac
run=${2:-}
case $run in '' | --run) ;; *) sed -n '2,11p' "$0"; exit 2 ;; esac
azctl=${AZCTL:-azctl}
# an empty list is an unset one for the bash of a Mac (3.2) under `set -u`: ${plan[@]+..}
plan=(--dry-run)
[ "$run" = --run ] && plan=()

step() {
  printf '\n== %s\n' "$1"
  shift
  "$azctl" --env "$env" "$@"
}
step "1. This computer's key to the secrets repo" secrets rotate identity ${plan[@]+"${plan[@]}"}
step "2. The keys of the servers, the blocks and the operator" secrets rotate box-keys ${plan[@]+"${plan[@]}"}
step "3. The token master" secrets rotate token-master ${plan[@]+"${plan[@]}"}
step "4. The servers' admin tokens" secrets rotate node-admin --all ${plan[@]+"${plan[@]}"}
step "5. This year's issuer keys" secrets issuer-keys ${plan[@]+"${plan[@]}"}
step "6. The token server gets them" secrets push token-server ${plan[@]+"${plan[@]}"}
printf '\nNow the secrets a provider makes: docs/CHANGE-SECRETS.md, "At the providers".\n'
