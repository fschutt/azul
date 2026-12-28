#!/bin/bash
# Builds the kernel of the small machine of a job: build.sh x86|arm64 TREE OUT [JOBS]
# TREE: the unpacked sources of linux-6.18.71.tar.xz, sha256 d11c81147c62c5e79497a5b21c53e157cc76ffca768b677f52d8433664896536 (kernel.org; the line with
# long support that Firecracker tests its guests with). OUT: the folder for `kernel` and `kernel.config`. CONFIG_ONLY=1 ends before the compiler.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ $# -ge 3 ] || { echo "build.sh x86|arm64 TREE OUT [JOBS]" >&2; exit 2; }
kind="$1" tree="$2" out="$3" jobs="${4:-3}"
case "$kind" in
  x86) arch=x86_64 machine=x86_64 image=vmlinux ;;
  arm64) arch=arm64 machine=aarch64 image=Image ;;
  *) echo "x86 or arm64" >&2; exit 2 ;;
esac
cross=""
[ "$(uname -m)" = "$machine" ] || cross="$machine-linux-gnu-"
export SOURCE_DATE_EPOCH=0 KBUILD_BUILD_TIMESTAMP=@0 KBUILD_BUILD_USER=azlin KBUILD_BUILD_HOST=build KBUILD_BUILD_VERSION=1 TZ=UTC LC_ALL=C.UTF-8
object="$out/object-$kind"
mkdir -p "$object"
# one line for each option: the last file wins
cat "$here/../common.config" "$here/../$kind.config" "$here/job.config" | grep -E '^CONFIG_[A-Z0-9_]+=' | awk -F= '{ line[$1] = $0; if (!($1 in at)) { at[$1] = ++count; name[count] = $1 } } END { for (i = 1; i <= count; i++) print line[name[i]] }' > "$object/fragments.config"
echo 'CONFIG_CMDLINE_BOOL=n' >> "$object/fragments.config"
sed -i '/^CONFIG_CMDLINE_BOOL=y$/d; /^CONFIG_CMDLINE_OVERRIDE=/d' "$object/fragments.config"
make -C "$tree" O="$object" ARCH="$arch" ${cross:+CROSS_COMPILE=$cross} KCONFIG_ALLCONFIG="$object/fragments.config" allnoconfig > "$object/config.log" 2>&1
# what was asked for has to be there, and what was closed has to be closed: a wall that is missing is said by nothing else
missing=0
while IFS== read -r name value; do
  case "$value" in
    n) if grep -q "^$name=[ym]" "$object/.config"; then echo "$name is on after all" >&2; missing=1; fi ;;
    *) grep -q "^$name=" "$object/.config" || { echo "$name=$value did not take effect" >&2; missing=1; } ;;
  esac
done < "$object/fragments.config"
[ "$missing" = 0 ] || exit 1
[ -z "${CONFIG_ONLY:-}" ] || exit 0
# a host without the headers of libelf in the system names them: LIBELF_FLAGS, LIBELF_LIBS
make -C "$tree" O="$object" ARCH="$arch" ${cross:+CROSS_COMPILE=$cross} ${LIBELF_FLAGS:+"LIBELF_FLAGS=$LIBELF_FLAGS" "LIBELF_LIBS=$LIBELF_LIBS"} -j"$jobs" "$image" > "$object/build.log" 2>&1 || { tail -40 "$object/build.log"; exit 1; }
if [ "$kind" = x86 ]; then
  "${cross}strip" -g -o "$out/kernel" "$object/vmlinux"
else
  cp "$object/arch/arm64/boot/Image" "$out/kernel"
fi
cp "$object/.config" "$out/kernel.config"
ls -l "$out/kernel"
