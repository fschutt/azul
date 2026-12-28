//! Files in the folder of a person, over ssh: read, changed and signalled as that person, never as root.
//!
//! Who owns a folder can put a link in the place of any file in it, at any time. A program of root that opens, copies or moves
//! something there does it wherever the link leads. So a script that works for several users of a server has one way to their
//! files, the functions of [`AS_USER`]: they take the rights of the user first, and a link then leads to nothing the user could
//! not reach already. sshd reads the key files in the same way.
//!
//! Root itself touches only what [`AS_USER`]'s `whose` found to be root's all the way down from `/`, where nobody else can put anything.

/// Shell functions for the files and the programs of the users of a server. They need `SUDO` (see
/// [`crate::stalwart_plan::PRELUDE`]) and `ALL`: 1 when the script may act for every user, 0 when only for its own.
///
/// | Function | What it does |
/// |---|---|
/// | `can_switch` | whether this server has a program to take the rights of a user (`setpriv` or `runuser`, both in util-linux) |
/// | `as_user USER PROGRAM...` | runs the program as that user, for 30 seconds at most. The caller says what its input is |
/// | `user_reads USER UID FILE COPY` | writes the file into COPY and sets `ANSWER`: `known`, `not-there` (sshd finds no file either) or `not-known` |
/// | `user_writes USER UID FILE TEXT` | puts the file TEXT in the place of FILE, whole or not at all; the mode stays |
/// | `end_programs USER UID` | ends everything that runs as that user. Fails when something is left, or when nobody can say |
pub(crate) const AS_USER: &str = r#"PATH="$PATH:/usr/sbin:/sbin"; export PATH
LC_ALL=C; export LC_ALL
SWITCH=none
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
# only_root PATH KINDS: PATH and every folder above it belong to root, and nobody else can write there. What is not there yet
# counts for the folder above it. KINDS says what may be on the way: `files`, or `links` too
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
# whose USER UID FILE: sets HAND, the user that touches FILE, and AT, where it is. Fails for a file of root in a folder of somebody else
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
  # the last line says how it went: a file that was cut has none
  if as_user "$HAND" sh -c 'cd / || exit 1
F=$1
D=$F
while [ ! -e "$D" ] && [ ! -L "$D" ] && [ "$D" != / ]; do D=$(dirname -- "$D"); done
# a link that leads nowhere today can lead somewhere tomorrow
if [ -L "$D" ] && [ ! -e "$D" ]; then exit 1; fi
if [ "$D" != "$F" ]; then
  # a folder the user closed is one the user can open again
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
# the numbers of the programs of a user. Fails when the list does not even have this script in it
programs_of() {
  $SUDO ps -eo pid=,ppid=,uid=,ruid=,stat= </dev/null | awk -v who="$1" -v me="$$" '
    $1 == me { seen = 1 }
    ($3 == who || $4 == who) && $5 !~ /^Z/ { print $1 }
    END { exit !seen }'
}
end_programs() {
  for ROUND in TERM KILL KILL KILL KILL last; do
    NUMBERS=$(programs_of "$2") || return 1
    if [ -z "$NUMBERS" ]; then return 0; fi
    if [ "$ROUND" = last ]; then return 1; fi
    # as the user: a number that belongs to somebody else by now is refused by the system
    as_user "$1" kill -"$ROUND" $NUMBERS </dev/null >/dev/null 2>&1 || true
    sleep 1
  done
}
"#;

#[cfg(all(test, unix))]
#[path = "as_user_test.rs"]
mod as_user_test;
