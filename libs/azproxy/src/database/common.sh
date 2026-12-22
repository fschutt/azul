# What the steps and the backup of the night share. A site has a file sites/HOST.conf: its database here, the one from before the last
# restore, its user (also the name of its first database), the user and the folder of the azproxy that it belongs to.
BASE=/var/lib/azproxy-database
LIB=/usr/local/lib/azproxy-database
DATA=/var/lib/mysql
fail() { echo "AZ-ERROR=$1" >&2; exit "$2"; }
sql() { mariadb --protocol=socket -N -B; }
ask() { mariadb --protocol=socket -N -B -e "$1"; }
escaped() { printf '%s' "$1" | sed 's/_/\\_/g'; }
put() { # MODE FILE: the standard input, whole or not at all; says "changed" when it was another text
  cat > "$2.part" || fail disk 41
  if cmp -s "$2.part" "$2"; then rm -f "$2.part"; else chmod "$1" "$2.part" && mv -f "$2.part" "$2" && echo changed; fi
}

read_conf() { # HOST: DB, BEFORE, USER, GROUP and OWNER_ROOT from its file
  line() { sed -n "s#^$1=\($2\)\$#\1#p" "$BASE/sites/$HOST.conf" | head -n 1; }
  DB=$(line database '[a-z0-9_]*'); BEFORE=$(line before '[a-z0-9_]*'); USER=$(line user '[a-z0-9_]*'); GROUP=$(line group '[a-z0-9_-]*'); OWNER_ROOT=$(line root '/[A-Za-z0-9/_.-]*')
  [ -n "$DB" ] && [ -n "$USER" ] && [ -n "$GROUP" ] && [ -n "$OWNER_ROOT" ]
}
live() { # the database here that the relay of the site uses, by the relay's own configuration; nothing when the site uses another one
  CONFIG=$(runuser -u "$GROUP" -- cat "$OWNER_ROOT/sites/$HOST/relay/config.toml" 2>/dev/null) || return 0
  printf '%s\n' "$CONFIG" | grep -q '^tls = "disabled"$' || return 0
  printf '%s\n' "$CONFIG" | sed -n 's#^address = "mysql://[a-z0-9_]*@127\.0\.0\.1:3306/\([a-z0-9_]*\)"$#\1#p' | grep -x "$USER\(_r[0-9][0-9]*\)\{0,1\}"
}
record() { # DATABASE BEFORE
  { echo "database=$1"; echo "user=$USER"; echo "group=$GROUP"; echo "root=${OWNER_ROOT:-$ROOT}"; [ -z "$2" ] || echo "before=$2"; } | put 0644 "$BASE/sites/$HOST.conf" > /dev/null || exit 41
}
open() { # HOST: its file, put right first when a restore or its undoing broke off between the move of the site and the note of it. What the
  # site uses is what counts: the other one is the database from before.
  read_conf || fail conf 54
  [ -z "${ROOT:-}" ] || [ "$ROOT" = "$OWNER_ROOT" ] || fail other-proxy 55
  MOVED=0; NOW=$(live)
  if [ -n "$NOW" ] && [ "$NOW" != "$DB" ] && [ "$(ask "SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME='$NOW'")" = 1 ]; then
    record "$NOW" "$DB"; BEFORE=$DB; DB=$NOW; MOVED=1
  fi
}
