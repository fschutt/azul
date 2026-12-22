#!/usr/bin/env bash
# Makes a Linux machine run the CI of a repository by itself: a clone, the line on azci's list, the services that look for new commits, and the
# nightly run in the crontab of this user. Run it again to change something or to take a new azci; it says what it did. It needs no root.
#
#   scripts/ci/own_machine.sh AZCI FOLDER [BRANCHES]
#
# AZCI: the program (an optimised build: a debug build takes minutes to hash a compiler). FOLDER: gets the clone. BRANCHES: a comma list, as
# `azci run --only` takes it (master,own-ci/*). The settings of the machine are read from FOLDER/machine.env, which is made when it is missing.
# Who can push to the repository can run any program here as this user: use an account that holds no key of its own.
set -euo pipefail

stop() { echo "own_machine: $*" >&2; exit 1; }

# The settings go into the environment of this script and from there to azci: never into a command line, which every user of a machine can read.
settings() {
  local line number=0
  while IFS= read -r line || [ -n "$line" ]; do
    number=$((number + 1))
    [[ $line =~ ^[[:space:]]*(#.*)?$ ]] && continue
    [[ $line =~ ^[A-Z_][A-Z0-9_]*=[^\'\"\$\`]*$ ]] || stop "$1, line $number is not NAME=VALUE (no export, no quotes, no \$)"
    export "${line?}"
  done < "$1"
}

# own_machine.sh --night FOLDER NAME: what the crontab starts. Whatever goes wrong has its line in nightly-NAME.txt.
if [ "${1:-}" = --night ]; then
  FOLDER=${2:?}; NAME=${3:?}; LOG=$FOLDER/nightly-$NAME.txt
  if [ -f "$LOG" ] && [ "$(stat -c %s "$LOG")" -gt 10000000 ]; then mv "$LOG" "$LOG.old"; fi
  exec >> "$LOG" 2>&1
  echo "== $(date '+%F %T') nightly run of $NAME"
  trap 'code=$?; [ $code = 0 ] || echo "== $(date "+%F %T") ended with exit $code"' EXIT
  settings "$FOLDER/machine.env"
  cd "$FOLDER/$NAME" || stop "not run: the clone is gone"
  git fetch -q origin master || stop "not run: the fetch failed"
  # the commit by its name: the watcher fetches in the same clone at the same time
  commit=$(git rev-parse --verify 'refs/remotes/origin/master^{commit}') || stop "not run: the clone has no master"
  "$FOLDER/azci" run .github/workflows/nightly.yml --native --ref "$commit" --as refs/heads/master
  exit
fi

AZCI=$(realpath "${1:?usage: own_machine.sh AZCI FOLDER [BRANCHES]}"); FOLDER=${2:?}; BRANCHES=${3:-master,own-ci/*}
REPOSITORY=${REPOSITORY:-fschutt/azul}; NAME=${REPOSITORY#*/}
[ -x "$AZCI" ] || stop "$AZCI is no program"
mkdir -p "$FOLDER"; FOLDER=$(realpath "$FOLDER"); CLONE=$FOLDER/$NAME
# cron, systemd and the shell each read a path in their own way
[[ $FOLDER$NAME =~ ^[A-Za-z0-9/._-]+$ ]] || stop "$FOLDER: take a folder of letters, digits, dots, - and _"
command -v crontab > /dev/null || stop "no crontab on this machine"

if [ ! -f "$FOLDER/machine.env" ]; then
  cat > "$FOLDER/machine.env" <<END
# Settings of this machine for its CI: NAME=VALUE, read by the services of azci and by the nightly run. After a change run own_machine.sh again.
# The folder of azci: its list, its places and its runs.
AZCI_HOME=${AZCI_HOME:-$FOLDER/home}
# How far the jobs give way to everything else here (0 to 19), and how many compilers run at once.
AZCI_NATIVE_NICE=19
CARGO_BUILD_JOBS=$(( ($(nproc) + 1) / 2 ))
# The most that azci may hold here in all, in MB: the compile cache, the build folders and the files of its jobs. "azci check" says how much it is.
AZCI_DISK_MAX_MB=45000
# The cache on the internet is not asked.
AZCI_CACHE_REMOTE=off
# Variables of this machine that reach the jobs.
AZCI_STEP_KEEP=CARGO_BUILD_JOBS
END
  for name in CARGO_HOME RUSTUP_HOME; do [ -z "${!name:-}" ] || echo "$name=${!name}" >> "$FOLDER/machine.env"; done
fi
settings "$FOLDER/machine.env"
[[ ${AZCI_HOME:-} == /* ]] || stop "$FOLDER/machine.env names no AZCI_HOME that begins with a slash"
mkdir -p "$AZCI_HOME"; chmod 700 "$AZCI_HOME"

# without this the services end with the last login of this user
who=$(id -un)
if command -v loginctl > /dev/null && [ "$(loginctl show-user "$who" -p Linger --value 2> /dev/null || echo no)" != yes ]; then
  loginctl enable-linger "$who" || stop "the services would end when you log out. An administrator types: loginctl enable-linger $who"
fi

[ -d "$CLONE/.git" ] || git clone -q "https://github.com/$REPOSITORY" "$CLONE"
[ "$AZCI" -ef "$FOLDER/azci" ] || ln -sfn "$AZCI" "$FOLDER/azci"
[ "$0" -ef "$FOLDER/own_machine.sh" ] || cp "$0" "$FOLDER/own_machine.sh"
"$AZCI" native allow repo "$REPOSITORY" --yes
cd "$CLONE"
# an older one of these scripts made one service for all files: each commit would run twice
if [ -f ~/.config/systemd/user/azci-watch-"$NAME"-origin-ci-push.service ]; then "$AZCI" uninstall --watcher ci:push; fi
# two services, which keep the settings that they are installed with: the quick jobs for each push, the whole run at most once an hour. A file of
# .github/workflows that a push to a branch starts and that stands in neither line would never run (scripts/test_own_ci.py looks)
"$AZCI" run ci:push --on-push --native --let-finish --only "$BRANCHES" --no-status --file push.yml --every 60
"$AZCI" run ci:push --on-push --native --let-finish --only "$BRANCHES" --no-status --file whole.yml --every 3600

mark="# own-ci-nightly $REPOSITORY"
said=$(mktemp)
if ! table=$(crontab -l 2> "$said"); then
  grep -qi 'no crontab' "$said" || stop "the crontab cannot be read, so it is not written: $(cat "$said")"
fi
rm -f "$said"
{ printf '%s\n' "$table" | awk -v end="$mark" 'NF && substr($0, length($0) - length(end) + 1) != end'; echo "30 1 * * * /bin/bash $FOLDER/own_machine.sh --night $FOLDER $NAME $mark"; } | crontab -
echo "every push to $BRANCHES runs here, and the nightly run at 01:30. Its runs: azci status, or AzWorkspace > Runners > Runs"
