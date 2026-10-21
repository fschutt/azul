#!/usr/bin/env bash
# image/build.sh: kernels, initramfs, ISOs and disk images (§16 steps 3-6), driven by `azctl build`.
# Runs natively on Debian/Ubuntu (the apt packages of image/Dockerfile) and inside the Dockerfile.
#
#   build.sh [all|kernels|images] [--target=qemu-arm64|cloud-x86|sx65|t640]...
#
# Inputs come from the cache ($AZLIN_BUILD_CACHE, default ~/.cache/azlin/build): the kernel tarball,
# Limine and Zig, each checked against its pinned SHA-256 (the same table as crates/azctl/src/ctl/build.rs).
# Every output is reproducible: SOURCE_DATE_EPOCH, sorted cpio, fixed mtimes, no build paths (D59).
set -euo pipefail

ISO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ISO_DIR/out"
CACHE="${AZLIN_BUILD_CACHE:-$HOME/.cache/azlin/build}"
WORK="${AZLIN_BUILD_WORK:-$CACHE/work}"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git -C "$ISO_DIR" log -1 --format=%ct 2>/dev/null || echo 0)}"
export KBUILD_BUILD_TIMESTAMP="@$SOURCE_DATE_EPOCH"
export KBUILD_BUILD_USER=azlin KBUILD_BUILD_HOST=build KBUILD_BUILD_VERSION=1 TZ=UTC LC_ALL=C.UTF-8

KERNEL_VERSION=7.2.9
KERNEL_SHA256=b4c5dfbe51a364a6c7f03869200f88c8e1f77403539005f14b7fc6bc91b8d8ba
LIMINE_VERSION=12.9.2
LIMINE_SHA256=416bfd0368a66044bed0060415752377e11b7513190a1b2c62f865f652a5ac9e

WHAT=all
TARGETS=()
for a in "$@"; do
  case "$a" in
    all|kernels|images) WHAT="$a" ;;
    --target=*) TARGETS+=("${a#--target=}") ;;
    *) echo "unknown argument $a" >&2; exit 2 ;;
  esac
done
[ ${#TARGETS[@]} -eq 0 ] && TARGETS=(qemu-arm64 cloud-x86 sx65 t640)

mkdir -p "$OUT" "$WORK"
log() { echo "== $*"; }

check_sha() { # file expected
  local got; got=$(sha256sum "$1" | cut -d' ' -f1)
  [ "$got" = "$2" ] || { echo "SHA-256 mismatch for $1: $got != $2" >&2; exit 1; }
}

need_input() { # file sha
  [ -f "$CACHE/$1" ] || { echo "missing input $CACHE/$1: run 'azctl build fetch'" >&2; exit 1; }
  check_sha "$CACHE/$1" "$2"
}

# ---------------------------------------------------------------------------------------------------
# Kernel sources
# ---------------------------------------------------------------------------------------------------
prepare_kernel() {
  need_input "linux-$KERNEL_VERSION.tar.xz" "$KERNEL_SHA256"
  if [ ! -d "$WORK/linux-$KERNEL_VERSION" ]; then
    log "extracting linux-$KERNEL_VERSION"
    # beside the tree, then renamed: an interrupted extraction must not pass for a complete one
    rm -rf "$WORK/.extract" && mkdir -p "$WORK/.extract"
    tar -xf "$CACHE/linux-$KERNEL_VERSION.tar.xz" -C "$WORK/.extract"
    mv "$WORK/.extract/linux-$KERNEL_VERSION" "$WORK/linux-$KERNEL_VERSION"
  fi
}

# The initramfs: /init (the static azinit binary), /sbin/mkfs.xfs (static, for init to format a
# blank disk the operator confirmed), /dev/console, directories. Built from a cpio list
# (CONFIG_INITRAMFS_SOURCE), so no root is needed for the device node and the result is reproducible.
initramfs_list() { # azinit-binary mkfs-binary out-list
  cat > "$3" <<EOF
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
dir /proc 0755 0 0
dir /sys 0755 0 0
dir /run 0755 0 0
dir /tmp 1777 0 0
dir /data 0755 0 0
dir /boot 0755 0 0
dir /etc 0755 0 0
dir /sbin 0755 0 0
file /init $1 0755 0 0
file /sbin/mkfs.xfs $2 0755 0 0
EOF
}

build_kernel() { # target
  local target="$1" arch cross image_name image_out cpu
  case "$target" in
    qemu-arm64) arch=arm64; cpu=aarch64; cross=aarch64-linux-gnu-; image_name=Image; image_out="$OUT/qemu-arm64.Image" ;;
    cloud-x86)  arch=x86_64; cpu=x86_64; cross=""; image_name=bzImage; image_out="$OUT/cloud-x86.bzImage" ;;
    sx65)       arch=x86_64; cpu=x86_64; cross=""; image_name=bzImage; image_out="$OUT/sx65.bzImage" ;;
    t640)       arch=x86_64; cpu=x86_64; cross=""; image_name=bzImage; image_out="$OUT/t640.bzImage" ;;
    *) echo "unknown target $target" >&2; exit 2 ;;
  esac
  local bin="$OUT/azinit-$cpu" mkfs="$OUT/mkfs.xfs-$cpu"
  [ -f "$bin" ] || { echo "missing $bin: build the image binaries first (azctl build --image-binaries)" >&2; exit 1; }
  bash "$ISO_DIR/image/mkxfs.sh" "$OUT" "$cpu"
  prepare_kernel
  local src="$WORK/linux-$KERNEL_VERSION" obj="$WORK/kobj-$target"
  mkdir -p "$obj"
  log "kernel $target ($arch)"
  local frag="$obj/fragments.config"
  cat "$ISO_DIR/kernel/common.config" "$ISO_DIR/kernel/$target.config" > "$frag"
  initramfs_list "$bin" "$mkfs" "$obj/initramfs.list"
  {
    echo "CONFIG_INITRAMFS_SOURCE=\"$obj/initramfs.list\""
    echo "CONFIG_INITRAMFS_COMPRESSION_ZSTD=y"
    echo "CONFIG_CMDLINE=\"$(cmdline "$target")\""
    # x86 only: arm64 takes CONFIG_CMDLINE when the boot loader passes none (CMDLINE_FROM_BOOTLOADER)
    if [ "$arch" = x86_64 ]; then echo "CONFIG_CMDLINE_BOOL=y"; fi
  } >> "$frag"
  make -C "$src" O="$obj" ARCH="$arch" ${cross:+CROSS_COMPILE=$cross} KCONFIG_ALLCONFIG="$frag" allnoconfig > "$obj/config.log" 2>&1
  # Every option of the fragments must have survived (catches dependency drift, §16 step 4).
  local missing=0
  while IFS= read -r line; do
    case "$line" in
      CONFIG_*=y|CONFIG_*=m|CONFIG_*=\"*\"|CONFIG_*=[0-9]*)
        key="${line%%=*}"
        grep -q "^${key}=" "$obj/.config" || { echo "fragment option $line did not take effect" >&2; missing=1; } ;;
    esac
  done < "$frag"
  [ "$missing" = 0 ] || exit 1
  make -C "$src" O="$obj" ARCH="$arch" ${cross:+CROSS_COMPILE=$cross} -j"$(nproc)" "$image_name" > "$obj/build.log" 2>&1 || { tail -50 "$obj/build.log"; exit 1; }
  cp "$obj/arch/$arch/boot/$image_name" "$image_out"
  # for `azctl test kernel` (the config as specified) and `azctl build check-inputs --cves` (which files
  # are compiled in)
  cp "$obj/.config" "$OUT/$target.config"
  (cd "$obj" && find . -name '*.o' -not -path './scripts/*' -not -path './tools/*' | sed 's|^\./||; s|\.o$|.c|' | sort) > "$OUT/$target.files.txt"
  log "wrote $image_out ($(du -h "$image_out" | cut -f1))"
}

cmdline() { # target
  # watchdog.stop_on_reboot=0: the watchdog core leaves the hardware timer running into a kexec, so a
  # new kernel that hangs is reset into the cold-boot default slot (REVIEW-INIT-2026-10.md I2)
  case "$1" in
    qemu-arm64) echo "console=ttyAMA0 panic=10 loglevel=5 init=/init watchdog.stop_on_reboot=0 azlin.target=qemu-arm64" ;;
    cloud-x86)  echo "console=ttyS0,115200 panic=10 loglevel=5 init=/init watchdog.stop_on_reboot=0 azlin.target=cloud-x86" ;;
    # the console on Hetzner's VGA KVM last: the last console= is /dev/console, where init writes
    sx65)       echo "console=ttyS0,115200 panic=10 loglevel=5 init=/init mitigations=off watchdog.stop_on_reboot=0 azlin.target=sx65 console=tty0" ;;
    # iDRAC's virtual console (VGA) and its serial-over-LAN on COM2, which is last: /dev/console
    t640)       echo "console=tty0 panic=10 loglevel=5 init=/init watchdog.stop_on_reboot=0 azlin.target=t640 console=ttyS1,115200" ;;
  esac
}

# ---------------------------------------------------------------------------------------------------
# Limine, ISOs, disk images
# ---------------------------------------------------------------------------------------------------
prepare_limine() {
  need_input "limine-$LIMINE_VERSION.tar.gz" "$LIMINE_SHA256"
  if [ ! -x "$WORK/limine/bin/limine" ]; then
    # Limine's configure takes clang, ld.lld and llvm-{objcopy,objdump,readelf} unless told
    # otherwise (TOOLCHAIN_FOR_TARGET); a runner with clang but without lld failed here (iso.yml
    # run 37380817745: "ld.lld invalid, set LD_FOR_TARGET")
    for tool in clang ld.lld llvm-objcopy llvm-objdump llvm-readelf nasm; do
      command -v "$tool" >/dev/null || { echo "Limine needs $tool: apt-get install clang lld llvm nasm (image/Dockerfile has them)" >&2; exit 1; }
    done
    log "building limine $LIMINE_VERSION"
    rm -rf "$WORK/limine-src" && mkdir -p "$WORK/limine-src"
    tar -xzf "$CACHE/limine-$LIMINE_VERSION.tar.gz" -C "$WORK/limine-src" --strip-components=1
    (cd "$WORK/limine-src" && ./configure --enable-bios --enable-bios-cd --enable-uefi-x86-64 --enable-uefi-cd --prefix="$WORK/limine" > configure.log 2>&1 && make -j"$(nproc)" > make.log 2>&1 && make install > install.log 2>&1) || {
      for l in configure.log make.log install.log; do
        [ -f "$WORK/limine-src/$l" ] && { echo "== limine $l (tail)"; tail -40 "$WORK/limine-src/$l"; }
      done
      exit 1
    }
  fi
}

build_images() { # target (cloud-x86 | sx65 | t640)
  local target="$1"
  [ -f "$OUT/$target.bzImage" ] || build_kernel "$target"
  prepare_limine
  bash "$ISO_DIR/image/mkiso.sh" "$target" "$OUT" "$WORK/limine"
  bash "$ISO_DIR/image/mkdisk.sh" "$target" "$OUT" "$WORK/limine"
}

build_data_blank() {
  bash "$ISO_DIR/image/mkdata.sh" "$OUT"
}

for t in "${TARGETS[@]}"; do
  case "$WHAT" in
    kernels) build_kernel "$t" ;;
    images) [ "$t" = qemu-arm64 ] || build_images "$t" ;;
    all) build_kernel "$t"; [ "$t" = qemu-arm64 ] || build_images "$t" ;;
  esac
done
[ "$WHAT" = kernels ] || build_data_blank
log "done"
