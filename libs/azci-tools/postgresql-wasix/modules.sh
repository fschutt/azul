#!/usr/bin/env bash
# modules.sh <top> <jobs>: compiles the modules named on stdin (<name>:<folder>, build.sh) in the PostgreSQL source folder and writes <top>/mods/objects, the list
# of their files, and <top>/mods/modules.inc, the table of what dlsym finds in them. The names that every module has get the module's name in front.
set -euo pipefail
TOP=$1 J=$2; M="$TOP/mods"; mkdir -p "$M"; : > "$M/objects"; : > "$M/decl"; : > "$M/libs"
COMMON="_PG_init _PG_output_plugin_init _PG_archive_module_init"
while IFS=: read -r name dir; do
  id="$(tr -c 'a-zA-Z0-9\n' _ <<< "$name")"; o="$M/$id"; mkdir -p "$o"; mf=Makefile; [ ! -f "$dir/GNUmakefile" ] || mf=GNUmakefile
  opt="-DPg_magic_func=${id}_Pg_magic_func"; for f in $COMMON; do opt+=" -D$f=$id$f"; done
  # uuid-ossp takes the functions of libuuid, which modules.c has
  [ "$name" != uuid-ossp ] || opt+=" -DHAVE_UUID_E2FS -DHAVE_UUID_UUID_H"
  if [ "$dir" = contrib/spi ]; then goal="$name.o"; list="$name.o"; else goal=azci-objs; list="$(make -s --no-print-directory -C "$dir" -f $mf -f "$TOP/objlist.mk" azci-list shlib= 2> "$o/list.log")"; fi
  make -j"$J" -C "$dir" -f $mf -f "$TOP/objs.mk" "$goal" shlib= COPT="$opt" > "$o/log" 2>&1 || { grep -m 20 -E 'error|Error' "$o/log" >&2; tail -n 5 "$o/log" >&2; echo "postgresql: module $name failed" >&2; exit 4; }
  names="$o/names"; : > "$names"
  for f in $list; do echo "$PWD/$dir/$f" >> "$M/objects"; wasixnm --defined-only "$dir/$f" 2>> "$o/nm.log" | awk '$2 ~ /[TD]/ { print $3 }' >> "$names"; done
  # a function that is announced and not there (btree_gist has one) is left out
  sed -n 's/^pg_finfo_//p' "$names" | sort -u | { grep -Fx -f "$names" || [ $? = 1 ]; } > "$o/functions"
  {
    echo "extern const Pg_magic_struct *${id}_Pg_magic_func(void);"
    if grep -qx "${id}_PG_init" "$names"; then echo "extern void ${id}_PG_init(void);"; fi
    if grep -qx "${id}_PG_output_plugin_init" "$names"; then echo "extern void ${id}_PG_output_plugin_init(OutputPluginCallbacks *);"; fi
    if grep -qx "${id}_PG_archive_module_init" "$names"; then echo "extern const ArchiveModuleCallbacks *${id}_PG_archive_module_init(void);"; fi
    sed 's/.*/FN(&);/' "$o/functions"
    echo "static const struct sym ${id}_syms[] = {{\"Pg_magic_func\", (void *) ${id}_Pg_magic_func},"
    for f in $COMMON; do if grep -qx "$id$f" "$names"; then echo "  {\"$f\", (void *) $id$f},"; fi; done
    sed 's/.*/  ROW(&),/' "$o/functions"
    echo "  {NULL, NULL}};"
  } >> "$M/decl"
  echo "  {\"$name.so\", ${id}_syms}," >> "$M/libs"
done
{ cat "$M/decl"; echo "static const struct lib libs[] = {"; cat "$M/libs"; echo "  {NULL, NULL}};"; } > "$M/modules.inc"
[ "$(wc -l < "$M/libs")" -ge 3 ] || { echo "postgresql: no modules" >&2; exit 4; }
echo "postgresql: $(wc -l < "$M/libs" | tr -d ' ') modules, $(grep -c '^  ROW' "$M/modules.inc") functions"
