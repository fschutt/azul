//! Shell functions that read and change files in the home folder of a server user with the rights of that user.
//!
//! The owner of a folder can replace a file in it with a link at any time, and a program follows that link with its own rights. The functions
//! of [`AS_USER`] therefore switch to the user first. Example: `user_reads deploy 1001 /home/deploy/.ssh/authorized_keys copy` opens the
//! file as `deploy`, so a link only reaches files that `deploy` can open anyway. sshd reads key files the same way.
//!
//! Files for which every folder from `/` down belongs to root, such as `/etc/ssh/keys/deploy`, are read and changed as root. The function
//! `whose` decides this.

/// Shell functions for the files and the programs of the users of a server. They need `SUDO` (see
/// [`crate::stalwart_plan::PRELUDE`]) and `ALL`: 1 when the script may act for every user, 0 when only for its own.
///
/// | Function | What it does |
/// |---|---|
/// | `limited PROGRAM...` | runs the program with the rights of the script (root or sudo) for at most 30 seconds, without input and error text |
/// | `can_switch` | true when the server has `setpriv` or `runuser` (both in util-linux) to switch to another user |
/// | `as_user USER PROGRAM...` | runs the program as that user, for at most 30 seconds. It reads the standard input of the caller |
/// | `user_reads USER UID FILE COPY` | writes the file into COPY and sets `ANSWER`: `known`, `not-there` (the file does not exist) or `not-known` (reading failed) |
/// | `user_writes USER UID FILE TEXT` | replaces FILE with the content of TEXT in one step and keeps its mode |
/// | `end_programs USER UID` | ends all programs of that user. Fails when some keep running, or when the list of processes cannot be read |
pub(crate) const AS_USER: &str = r#"PATH="$PATH:/usr/sbin:/sbin"; export PATH
LC_ALL=C; export LC_ALL
# the echo of dash turns the \n in "CORP\nina" into a new line, and the name in the answer would be another one
echo() { printf '%s\n' "$*"; }
SWITCH=none
# without a limit, a systemctl that waits for a service would hold up the whole removal
limited() { $SUDO timeout -k 5 30 "$@" </dev/null 2>/dev/null; }
can_switch() {
  if [ "$ALL" = 0 ]; then return 0; fi
  # the setpriv of busybox cannot change the user
  if $SUDO setpriv --help 2>/dev/null </dev/null | grep -q -e '--reuid'; then SWITCH=setpriv
  elif command -v runuser >/dev/null 2>&1; then SWITCH=runuser
  else return 1; fi
}
as_user() {
  WHO=$1; shift
  if [ "$ALL" = 0 ]; then
    [ "$WHO" = "$(id -un)" ] || return 97
    timeout -k 5 30 "$@"
    return
  fi
  case "$SWITCH" in
    setpriv) $SUDO timeout -k 5 30 setpriv --reuid "$WHO" --regid "$(id -g "$WHO")" --init-groups --reset-env --no-new-privs -- "$@" ;;
    runuser) $SUDO timeout -k 5 30 runuser -u "$WHO" -- "$@" ;;
    *) return 97 ;;
  esac
}
# only_root PATH KINDS: true when PATH and every folder above it belong to root and only root can write there. Parts of PATH that do not
# exist yet are skipped. KINDS is files, or links to accept links that belong to root on the way
only_root() {
  $SUDO sh -c 'P=$1
while :; do
  if [ -e "$P" ] || [ -L "$P" ]; then
    KIND=$(stat -c "%u %A" -- "$P" 2>/dev/null) || exit 1
    case "$KIND" in
      "0 l"*) [ "$2" = links ] || exit 1 ;;
      "0 "[d-]????-??-?*) ;;
      *) exit 1 ;;
    esac
  fi
  case "$P" in / | [!/]*) break ;; esac
  P=$(dirname -- "$P")
done
[ "$P" = / ]' sh "$1" "$2" </dev/null
}
# whose USER UID FILE: sets HAND to the user that opens FILE, and AT to its path. Fails for a key file of root in a folder of another user
whose() {
  HAND=$1; AT=$3
  if [ "$ALL" = 0 ]; then return 0; fi
  if only_root "$3" files; then HAND=root; return 0; fi
  if [ "$2" != 0 ]; then return 0; fi
  only_root "$3" links || return 1
  AT=$($SUDO readlink -f -- "$3") || return 1
  only_root "$AT" files
}
user_reads() {
  ANSWER=not-known
  : > "$4"
  whose "$1" "$2" "$3" || return 0
  # the last line of the output is the result (known or not-there). It is missing when the output was cut off
  if as_user "$HAND" sh -c 'cd / || exit 1
F=$1
D=$F
while [ ! -e "$D" ] && [ ! -L "$D" ] && [ "$D" != / ]; do D=$(dirname -- "$D"); done
# a link to a missing file counts as not known, because the file can appear later
if [ -L "$D" ] && [ ! -e "$D" ]; then exit 1; fi
if [ "$D" != "$F" ]; then
  # a folder that its owner made inaccessible counts as not known, because the owner can open it again
  if [ -d "$D" ] && [ ! -x "$D" ] && [ -O "$D" ]; then exit 1; fi
  echo not-there; exit 0
fi
if [ ! -f "$F" ]; then echo not-there; exit 0; fi
cat -- "$F" || exit 1
if [ -n "$(tail -c 1 -- "$F")" ]; then echo; fi
echo known' sh "$AT" </dev/null 2>/dev/null | timeout 40 head -c 4194304 > "$4.read"; then
    case "$(tail -n 1 "$4.read")" in
      known) sed '$d' "$4.read" > "$4"; ANSWER=known ;;
      not-there) ANSWER=not-there ;;
      *) ;;
    esac
  fi
}
user_writes() {
  whose "$1" "$2" "$3" || return 1
  as_user "$HAND" sh -c 'set -eu
cd /
umask 077
F=$(readlink -f -- "$1")
[ -f "$F" ]
N=$(mktemp "$F.azlin-XXXXXX")
trap "rm -f -- \"\$N\"" EXIT
cp -p -- "$F" "$N"
if [ -w "$N" ]; then cat > "$N"; else chmod u+w -- "$N"; cat > "$N"; chmod u-w -- "$N"; fi
mv -f -- "$N" "$F"' sh "$AT" < "$4" >/dev/null 2>&1
}
# table: prints one line "PID PPID UID REAL-UID STATE NAME" for each process, for example "4711 1 1001 1001 S node". It reads /proc itself, because
# a small server can lack ps. Fails when the list does not contain this script, so the list could not be read
table() {
  $SUDO sh -c 'cat /proc/[0-9]*/status 2>/dev/null' </dev/null | awk -v me="$$" '
    /^Name:/ { name = $2; state = "?"; pid = ""; up = 0 }
    /^State:/ { state = $2 }
    /^Pid:/ { pid = $2; if (pid == me) seen = 1 }
    /^PPid:/ { up = $2 }
    /^Uid:/ && pid != "" { print pid, up, $3, $2, state, name }
    END { exit !seen }'
}
# programs_of UID: prints the process ids of the user. Fails when table fails
programs_of() {
  LIST=$(table) || return 1
  printf '%s\n' "$LIST" | awk -v who="$1" '($3 == who || $4 == who) && $5 !~ /^Z/ { print $1 }'
}
# the kill of the shell itself: "sh -c "$SEND" sh TERM 4711". The program kill is part of a package that can be missing. It ends with 1 when one of
# the processes has ended by itself. busybox would end with the number of such processes
SEND='S=$1; shift; kill -"$S" "$@" || exit 1'
end_programs() {
  for ROUND in TERM KILL KILL KILL KILL last; do
    NUMBERS=$(programs_of "$2") || return 1
    if [ -z "$NUMBERS" ]; then return 0; fi
    if [ "$ROUND" = last ]; then return 1; fi
    # sent as the user: if a process id was reused by another user in the meantime, the system refuses the signal
    # 1: one of the programs has ended by itself. Any other error means that no signal was sent
    as_user "$1" sh -c "$SEND" sh "$ROUND" $NUMBERS </dev/null >/dev/null 2>&1 || [ $? = 1 ] || return 1
    sleep 1
  done
}
"#;

#[cfg(all(test, unix))]
#[path = "as_user_test.rs"]
mod as_user_test;
