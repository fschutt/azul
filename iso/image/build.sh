#!/usr/bin/env bash
# image/build.sh: kernels, initramfs, ISOs and disk images (§16 steps 3-6), driven by `azctl build`.
# Runs natively on Debian/Ubuntu (the apt packages of image/Dockerfile) and inside the Dockerfile.
#
#   build.sh [all|kernels|images] --image=generic-x86-v1 [--image=generic-arm64-v80]...
#
# One image per arch (notes/plans/iso-images-in-turso.md section 2): azctl writes each image's merged kernel
# fragment (common.config, the arch's platform, every hardware profile of the arch) to
# out/images/<image>/fragment.config and the firmware it builds in to firmware.list; this script builds from
# them and writes out/images/<image>/{kernel,kernel.config,kernel.version,files.txt,firmware.sums,iso,disk.img.zst}.
# The arch is the second part of the image's slug. AZLIN_IMAGE_VERSION is the image's version (`v1.2.0`), which
# the program in it was compiled with.
#
# Inputs come from the cache ($AZLIN_BUILD_CACHE, default ~/.cache/azlin/build): the kernel tarball,
# Limine, Zig and Intel's microcode release, each checked against its pinned SHA-256 (the same table as
# crates/azctl/src/ctl/build.rs). Every output is reproducible: SOURCE_DATE_EPOCH, sorted cpio, fixed mtimes,
# no build paths (D59).
set -euo pipefail

ISO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ISO_DIR/out"
CACHE="${AZLIN_BUILD_CACHE:-$HOME/.cache/azlin/build}"
WORK="${AZLIN_BUILD_WORK:-$CACHE/work}"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git -C "$ISO_DIR" log -1 --format=%ct 2>/dev/null || echo 0)}"
export KBUILD_BUILD_TIMESTAMP="@$SOURCE_DATE_EPOCH"
export KBUILD_BUILD_USER=azlin KBUILD_BUILD_HOST=build KBUILD_BUILD_VERSION=1 TZ=UTC LC_ALL=C.UTF-8

KERNEL_VERSION=7.2.12
KERNEL_SHA256=bb18468a8dc8978aa00caa6446e753f7b6da3fee56b6b7f38b16f9430ba02d4f
LIMINE_VERSION=12.9.4
LIMINE_SHA256=4f75ffca8e11a1030e43e2b9ab82fac1a0f8985e1c40d429fea9fd2972693447
# Intel's microcode release (intel/Intel-Linux-Processor-Microcode-Data-Files), for early loading from the kernel
UCODE_VERSION=20260925
UCODE_SHA256=0ec19023dad1e6dd0c5909174b8dff2555b91cf01671e36271a1ef36655c0cfc

WHAT=all
IMAGES=()
for a in "$@"; do
  case "$a" in
    all|kernels|images) WHAT="$a" ;;
    --image=*) IMAGES+=("${a#--image=}") ;;
    *) echo "unknown argument $a" >&2; exit 2 ;;
  esac
done
[ ${#IMAGES[@]} -eq 0 ] && IMAGES=(generic-arm64-v80 generic-x86-v1)

# The image's version, the same in the program, in the boot menu and in the manifest. Without it a node cannot
# tell whether it runs the release that it was asked to take, and takes the same update again and again.
VERSION="${AZLIN_IMAGE_VERSION:-}"
[ -n "$VERSION" ] || { echo "build.sh: AZLIN_IMAGE_VERSION is not set, so the image would have no version: start it with azctl build, which sets it" >&2; exit 1; }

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

# The firmware an image builds in (firmware.list: linux-firmware paths, today the profiles' CPU microcode)
# copied out of the pinned microcode release into $1, with their SHA-256 into $2 for the manifest. The kernel's
# early loader finds microcode built in before it looks for an initrd, which our slots never have.
prepare_firmware() { # list dir sums
  : > "$3"
  rm -rf "$2" && mkdir -p "$2"
  [ -s "$1" ] || return 0
  need_input "microcode-$UCODE_VERSION.tar.gz" "$UCODE_SHA256"
  local src="$WORK/microcode-$UCODE_VERSION"
  if [ ! -d "$src" ]; then
    rm -rf "$WORK/.extract-ucode" && mkdir -p "$WORK/.extract-ucode"
    tar -xzf "$CACHE/microcode-$UCODE_VERSION.tar.gz" -C "$WORK/.extract-ucode" --strip-components=1
    mv "$WORK/.extract-ucode" "$src"
  fi
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    case "$f" in intel-ucode/*) ;; *) echo "firmware $f: only intel-ucode/* is pinned (add its source first)" >&2; exit 1 ;; esac
    [ -f "$src/$f" ] || { echo "firmware $f is not in microcode-$UCODE_VERSION" >&2; exit 1; }
    mkdir -p "$2/$(dirname "$f")"
    cp "$src/$f" "$2/$f"
    echo "$(sha256sum "$2/$f" | cut -d' ' -f1)  $f" >> "$3"
  done < "$1"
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

image_arch() { # image slug: the second part, x86 | arm64
  echo "$1" | cut -d- -f2
}

build_kernel() { # image slug
  local image="$1" arch cross image_name cpu kd
  kd="$OUT/images/$image"
  case "$(image_arch "$image")" in
    arm64) arch=arm64; cpu=aarch64; cross=aarch64-linux-gnu-; image_name=Image ;;
    x86)   arch=x86_64; cpu=x86_64; cross=""; image_name=bzImage ;;
    *) echo "image $image: no arch x86 or arm64 in its slug" >&2; exit 2 ;;
  esac
  [ -f "$kd/fragment.config" ] || { echo "missing $kd/fragment.config: azctl build writes it (azctl build --kernels --image $image)" >&2; exit 1; }
  local bin="$OUT/azinit-$cpu" mkfs="$OUT/mkfs.xfs-$cpu"
  [ -f "$bin" ] || { echo "missing $bin: build the image binaries first (azctl build --image-binaries)" >&2; exit 1; }
  grep -aqF -- "$VERSION" "$bin" || { echo "$bin does not call itself $VERSION, the version of this image: build the image binaries again (azctl build --image-binaries)" >&2; exit 1; }
  bash "$ISO_DIR/image/mkxfs.sh" "$OUT" "$cpu"
  prepare_kernel
  local src="$WORK/linux-$KERNEL_VERSION" obj="$WORK/kobj-$image"
  mkdir -p "$obj"
  log "kernel $image ($arch)"
  local frag="$obj/fragments.config"
  cp "$kd/fragment.config" "$frag"
  prepare_firmware "$kd/firmware.list" "$obj/firmware" "$kd/firmware.sums"
  initramfs_list "$bin" "$mkfs" "$obj/initramfs.list"
  {
    echo "CONFIG_INITRAMFS_SOURCE=\"$obj/initramfs.list\""
    echo "CONFIG_INITRAMFS_COMPRESSION_ZSTD=y"
    echo "CONFIG_CMDLINE=\"$(cmdline)\""
    # x86 only: arm64 takes CONFIG_CMDLINE when the boot loader passes none (CMDLINE_FROM_BOOTLOADER)
    if [ "$arch" = x86_64 ]; then echo "CONFIG_CMDLINE_BOOL=y"; fi
    if [ -s "$kd/firmware.sums" ]; then
      echo "CONFIG_EXTRA_FIRMWARE=\"$(cut -d' ' -f3 "$kd/firmware.sums" | sort | tr '\n' ' ' | sed 's/ $//')\""
      echo "CONFIG_EXTRA_FIRMWARE_DIR=\"$obj/firmware\""
    fi
  } >> "$frag"
  make -C "$src" O="$obj" ARCH="$arch" ${cross:+CROSS_COMPILE=$cross} KCONFIG_ALLCONFIG="$frag" allnoconfig > "$obj/config.log" 2>&1
  # Every option of the fragments must have survived (catches dependency drift, §16 step 4), every option
  # turned off must have stayed off (another option's `select` can bring one back), and none may be named
  # twice with two values (azctl refuses that before it writes the fragment; this is the second look).
  local missing=0
  while IFS= read -r line; do
    case "$line" in
      CONFIG_*=y|CONFIG_*=m|CONFIG_*=\"*\"|CONFIG_*=[0-9]*)
        key="${line%%=*}"
        grep -q "^${key}=" "$obj/.config" || { echo "fragment option $line did not take effect" >&2; missing=1; } ;;
      CONFIG_*=n)
        key="${line%%=*}"
        if grep -q "^${key}=[ym]" "$obj/.config"; then echo "fragment option $line is on after all" >&2; missing=1; fi ;;
    esac
  done < "$frag"
  local twice
  twice="$(grep -E '^CONFIG_[A-Z0-9_]+=' "$frag" | sort -u | cut -d= -f1 | uniq -d)"
  [ -z "$twice" ] || { echo "options set to two values: $twice" >&2; missing=1; }
  [ "$missing" = 0 ] || exit 1
  make -C "$src" O="$obj" ARCH="$arch" ${cross:+CROSS_COMPILE=$cross} -j"$(nproc)" "$image_name" > "$obj/build.log" 2>&1 || { tail -50 "$obj/build.log"; exit 1; }
  cp "$obj/arch/$arch/boot/$image_name" "$kd/kernel"
  # for `azctl test kernel` and the manifest's drivers (the config as built) and `azctl build check-inputs
  # --cves` (which files are compiled in)
  cp "$obj/.config" "$kd/kernel.config"
  echo "$VERSION" > "$kd/kernel.version"
  (cd "$obj" && find . -name '*.o' -not -path './scripts/*' -not -path './tools/*' | sed 's|^\./||; s|\.o$|.c|' | sort) > "$kd/files.txt"
  log "wrote $kd/kernel ($(du -h "$kd/kernel" | cut -f1))"
}

cmdline() {
  # The image's built-in line, the same for every machine of the arch: a server's consoles come from the boot
  # loader (image/limine.conf names them all), a VM's from QEMU's -append.
  # watchdog.stop_on_reboot=0: the watchdog core leaves the hardware timer running into a kexec, so a new
  # kernel that hangs is reset into the cold-boot default slot (REVIEW-INIT-2026-10.md I2)
  echo "panic=10 loglevel=5 init=/init watchdog.stop_on_reboot=0"
}

# ---------------------------------------------------------------------------------------------------
# Limine, ISOs, disk images
# ---------------------------------------------------------------------------------------------------
limine_dir() { # x86 | arm64: where the boot loader for this processor is installed
  case "$1" in
    x86) echo "$WORK/limine" ;;
    *) echo "$WORK/limine-$1" ;;
  esac
}

# The boot loader for one processor. Each is built by itself: a medium for ARM64 carries nothing for x86, and
# the bytes for x86 do not depend on whether ARM64 is built too.
prepare_limine() { # x86 | arm64
  local into src starts tool l
  into="$(limine_dir "$1")"
  src="$into-src"
  case "$1" in
    x86) starts="--enable-bios --enable-bios-cd --enable-uefi-x86-64 --enable-uefi-cd" ;;
    # an ARM64 server has no BIOS: it is started by UEFI only
    arm64) starts="--enable-uefi-aarch64 --enable-uefi-cd" ;;
    *) echo "limine: no start for the processor $1" >&2; exit 2 ;;
  esac
  need_input "limine-$LIMINE_VERSION.tar.gz" "$LIMINE_SHA256"
  if [ ! -x "$into/bin/limine" ]; then
    # Limine's configure takes clang, ld.lld and llvm-{objcopy,objdump,readelf} unless told
    # otherwise (TOOLCHAIN_FOR_TARGET); a runner with clang but without lld failed here (iso.yml
    # run 37380817745: "ld.lld invalid, set LD_FOR_TARGET")
    for tool in clang ld.lld llvm-objcopy llvm-objdump llvm-readelf nasm; do
      command -v "$tool" >/dev/null || { echo "Limine needs $tool: apt-get install clang lld llvm nasm (image/Dockerfile has them)" >&2; exit 1; }
    done
    log "building limine $LIMINE_VERSION for $1"
    rm -rf "$src" && mkdir -p "$src"
    tar -xzf "$CACHE/limine-$LIMINE_VERSION.tar.gz" -C "$src" --strip-components=1
    # shellcheck disable=SC2086 # $starts is a list of options
    (cd "$src" && ./configure $starts --prefix="$into" > configure.log 2>&1 && make -j"$(nproc)" > make.log 2>&1 && make install > install.log 2>&1) || {
      for l in configure.log make.log install.log; do
        [ -f "$src/$l" ] && { echo "== limine $l (tail)"; tail -40 "$src/$l"; }
      done
      exit 1
    }
  fi
}

build_images() { # image slug
  local image="$1" kd="$OUT/images/$1" arch
  arch="$(image_arch "$image")"
  # a kernel of an earlier run holds the program of another version
  { [ -f "$kd/kernel" ] && [ "$(cat "$kd/kernel.version" 2>/dev/null)" = "$VERSION" ]; } || build_kernel "$image"
  prepare_limine "$arch"
  bash "$ISO_DIR/image/mkiso.sh" "$arch" "$kd/kernel" "$kd/iso" "$(limine_dir "$arch")"
  bash "$ISO_DIR/image/mkdisk.sh" "$arch" "$kd/kernel" "$kd/disk.img.zst" "$(limine_dir "$arch")"
}

build_data_blank() {
  bash "$ISO_DIR/image/mkdata.sh" "$OUT"
}

for i in "${IMAGES[@]}"; do
  mkdir -p "$OUT/images/$i"
  case "$WHAT" in
    kernels) build_kernel "$i" ;;
    images) build_images "$i" ;;
    all) build_kernel "$i"; build_images "$i" ;;
  esac
done
[ "$WHAT" = kernels ] || build_data_blank
log "done"
