#!/usr/bin/env bash
# provision-rescue.sh DISK_IMAGE NODE_TOML_PATH [DATA_DISKS...]: runs inside the provider's rescue system
# (§7.5, M8), driven by `azctl node provision` / `node move` over SSH. azctl copies the disk image there
# first, from its own copy read out of the control database and checked against the signed manifest
# (`azctl image media`): this script fetches nothing. It checks the file against IMAGE_SHA256, writes
# it to the boot disk, puts node.toml and the profile's boot arguments into the ESP, creates XFS on
# every data disk (labels azlin-data0..), and reboots.
#
# Environment (azctl sets all of them; nothing is guessed):
#   BOOT_DISK=/dev/sdX     the disk the image goes to (required: the rescue system's disk order is not
#                          stable, so a missing BOOT_DISK stops here instead of writing to /dev/sda).
#                          /dev/disk/by-id/... names work too.
#   BOOT_DATA=1            the boot disk past its first GiB becomes GPT partition 3, XFS azlin-data0 (on a
#                          server whose disks are all HDDs, without it one disk holds only the
#                          300 MiB image). The data disks are numbered from 1 then.
#   KEEP_DATA=1            `node move --keep-data` (§7.14): a filesystem that already carries an
#                          azlin-data* label is kept (the node's volumes, meta.db and Raft log are on it),
#                          and so is the metadata SSD's azlin-meta. Only a disk that is positively blank is
#                          formatted; one blkid cannot read, one with a damaged superblock or anybody else's
#                          data stops the run before anything is written, with what the disk holds in the
#                          message (xfs_repair brings a damaged XFS back; wipefs -a only a disk that is yours
#                          to erase - a disk with a partition table may hold a node's data in a partition).
#                          The boot disk is looked at too: one blkid cannot read stops the run, and so does an
#                          azlin data partition on it when BOOT_DATA is not 1 (the image's partition table
#                          would drop it and leave the data orphaned).
#   WIPE_LABELLED=1        the server held an azlin node before (azctl sets it for a node's own server, and
#                          for `--wipe-labelled`): a disk that carries an azlin label is formatted. Without
#                          it, and without KEEP_DATA=1, such a disk belongs to a node and stops the run before
#                          anything is written: the registry cannot see another environment's node, a node
#                          nobody registered, or a script run by hand, and this is the script's own wall.
#   FOREIGN_SERIALS="n2|SER1 n3|SER2"
#                          disk serials azctl knows of OTHER nodes (node|serial, spaces between pairs; from the
#                          nodes' sealed hardware reports): a disk this script would write, whose serial is one of
#                          these, belongs to a live node and stops the run before anything is written, whatever
#                          KEEP_DATA and WIPE_LABELLED say. Unset: azctl could not compare (it says why).
#   META_DISK=/dev/X       the server's SSD for the metadata group (`--meta-disk`, REVIEW27 R01): XFS
#                          azlin-meta, which init mounts at /data/azlin-meta (node.toml [meta] dir).
#                          Unset: the metadata stays on the data disks.
#   IMAGE_SHA256=<hex>     the SHA-256 of the compressed image, as the signed manifest lists it (required);
#                          checked before a byte is written.
#   BOOT_ARGS="..."        the server's profile's boot arguments (its consoles): they replace the console
#                          arguments of the ESP's limine.conf, so this model's console shows the boot.
#
# Destructive by design: `azctl node provision` asks for confirmation before calling this (§7.9).
set -euo pipefail
die() { echo "provision-rescue: $*" >&2; exit 1; }

# --- the labels: the one copy of them in this script. They are azlin_proto::node_toml::labels (ESP, DATA_PREFIX, META,
# DATA_START_SECTOR, BLANK_HEAD), which init, s3d and azctl read; the test `labels_pair` (azinit contract) holds this block to
# them, and `the_script_spells_no_label_literal` holds the rest of the file to this block (REVIEW28 X-AR4-4, X-AR4-5).
ESP_LABEL=AZLINESP
DATA_PREFIX=azlin-data
META_LABEL=azlin-meta
DATA_START=2097152      # sectors of 512 bytes: GPT partition 3 of the boot disk starts at 1 GiB, the same on every run
BLANK_BYTES=1048576     # a disk is blank when this many bytes at its start AND at its end read all zero

# --- what a disk holds. Nothing is guessed: under KEEP_DATA=1 a disk is formatted only when it is positively blank. A disk blkid cannot read
# or recognise may be an azlin disk with a damaged superblock (xfs_repair brings it back from its backup superblocks), and a disk with
# anybody else's data is not ours to format. No command here reads stdin: the script arrives on it.

# 0: the first or last BLANK_BYTES of DEV (WHICH = first|last) read, and are all zero; 1: they read and hold data; 2: the read failed.
all_zero() { # dev which
  local n
  if [ "$2" = first ]; then
    n="$(head -c "$BLANK_BYTES" "$1" 2>/dev/null | tr -d '\0' | wc -c)" || return 2
  else
    n="$(tail -c "$BLANK_BYTES" "$1" 2>/dev/null | tr -d '\0' | wc -c)" || return 2
  fi
  [ "$((n + 0))" -eq 0 ] || return 1
}

# What DEV holds, one line: "label NAME" (an XFS with that label) | "blank" | "other WHY" | "error WHY".
disk_state() { # dev
  local dev="$1" rc=0 info="" try type label pttype z
  for try in 1 2 3; do
    rc=0
    info="$(blkid -p -o export "$dev" 2>/dev/null)" || rc=$?
    case "$rc" in 0|2) break ;; esac
    sleep "${DISK_STATE_RETRY_SLEEP:-2}"      # a disk still spinning up, a transient read error: look again before refusing
  done
  case "$rc" in
    0)
      type="$(printf '%s\n' "$info" | sed -n 's/^TYPE=//p' | head -n 1)"
      label="$(printf '%s\n' "$info" | sed -n 's/^LABEL=//p' | head -n 1)"
      pttype="$(printf '%s\n' "$info" | sed -n 's/^PTTYPE=//p' | head -n 1)"
      if [ "$type" = xfs ] && [ -n "$label" ]; then echo "label $label"
      else echo "other blkid sees type '${type:-none}', label '$label', partition table '${pttype:-none}'"; fi ;;
    2)
      z=0
      all_zero "$dev" first || z=$?
      if [ "$z" = 0 ]; then all_zero "$dev" last || z=$?; fi
      case "$z" in
        0) echo blank ;;
        1) echo "other no signature blkid knows, but the disk is not blank (a damaged file system?)" ;;
        *) echo "error the disk's first or last MiB did not read" ;;
      esac ;;
    *) echo "error blkid exited $rc" ;;
  esac
}

part_by_label() { # disk partlabel -> the partition's path, nothing when there is none; fails when lsblk does
  local out path label
  out="$(lsblk -rno PATH,PARTLABEL "$1")" || return 1
  # No pipeline here: `printf '%s\n' "$out" | awk '$2==l{print $1; exit}'` under pipefail died of SIGPIPE (status 141,
  # "lsblk could not list the partitions" after the image was written) whenever printf still had something to write
  # when awk had taken the first matching line and left: a writer the machine's load kept from running for a moment,
  # or a listing longer than the pipe (X-COORD-FLAKE-1). `read` over a here-string has no writer to lose.
  while read -r path label _; do
    if [ "$label" = "$2" ]; then printf '%s\n' "$path"; return 0; fi
  done <<<"$out"
  return 0
}

# The XFS label of a superblock that starts at 512-byte sector SECTOR of DEV; nothing when there is none.
xfs_label_at() { # dev sector
  local hex out="" i b
  hex="$(dd if="$1" bs=512 skip="$2" count=1 2>/dev/null | od -An -v -tx1 | tr -d ' \n')" || return 1
  [ "${hex:0:8}" = 58465342 ] || return 0                 # "XFSB"
  hex="${hex:216:24}"                                     # sb_fname: 12 bytes at offset 108
  for ((i = 0; i < ${#hex}; i += 2)); do
    b="${hex:i:2}"; [ "$b" = 00 ] && break
    out="$out$(printf "\\x$b")"
  done
  printf '%s' "$out"
}

# The decisions, all made before the first byte is written (a refusal leaves every disk as it was).
# BOOT_DATA=1 and KEEP_DATA=1: is there a data partition on the boot disk to keep? Sets KEEP_BOOT_DATA.
plan_boot_data() {
  local old st label
  KEEP_BOOT_DATA=0
  old="$(part_by_label "$BOOT_REAL" "${DATA_PREFIX}0")" || die "lsblk could not list the partitions of $BOOT_DISK: not guessing whether ${DATA_PREFIX}0 is on it"
  if [ -n "$old" ]; then
    st="$(disk_state "$old")"
    case "$st" in
      "label $DATA_PREFIX"*) KEEP_BOOT_DATA=1; echo "== keeping the data partition $old on the boot disk (${st#label })" ;;
      blank) ;;                                            # made and never formatted: formatted below
      *) die "the data partition $old on the boot disk: ${st#* } (not formatting it)" ;;
    esac
  else
    # no partition is listed (a damaged table?): an azlin file system where partition 3 would start is no leftover
    label="$(xfs_label_at "$BOOT_REAL" "$DATA_START")" || die "the boot disk does not read at its sector $DATA_START"
    case "$label" in "$DATA_PREFIX"*|"$META_LABEL") die "the boot disk's table lists no ${DATA_PREFIX}0, but an XFS labelled $label starts at sector $DATA_START: a damaged table over a data partition; not writing the image over it (a run cut between writing the image and making the partition leaves exactly this, and then \`sgdisk -n 3:$DATA_START:0 -t 3:8300 -c 3:${DATA_PREFIX}0 $BOOT_REAL\` makes it again: check that the XFS is the node's, then run again)" ;; esac
  fi
}

# KEEP_DATA=1: BOOT_DISK must not be an azlin data disk (the image goes over the whole disk), must be one blkid can look at (a disk it
# cannot read may be a sick data disk: a failed probe refuses, it is no "nothing found"), and without BOOT_DATA=1 must hold no azlin data
# partition (the image's partition table would drop its entry and leave the data orphaned; REVIEW28 X-DELTA-NODE-DATA-27, -28).
guard_boot_disk() {
  local st l
  [ "$KEEP_DATA" = 1 ] || return 0
  st="$(disk_state "$BOOT_REAL")"
  case "$st" in
    "label $DATA_PREFIX"*|"label $META_LABEL") die "BOOT_DISK $BOOT_DISK carries the file system ${st#label }: that is a data disk; the image would be written over it" ;;
    error*) die "BOOT_DISK $BOOT_DISK: ${st#* }: it cannot be looked at and may be a data disk; not writing the image over it" ;;
  esac
  if [ "${BOOT_DATA:-0}" != 1 ]; then
    l="$(data_labels_on "$BOOT_REAL")" || die "lsblk could not list the partitions of $BOOT_DISK: not guessing whether it holds a node's data"
    [ -z "$l" ] || die "BOOT_DISK $BOOT_DISK carries $l: the image's partition table would drop it and leave the data orphaned; run again with BOOT_DATA=1 to keep it on the boot disk (azctl sets it unless it was given --no-boot-disk-data: run it again without that)"
  fi
}

# install_missing_tools: what the rescue system lacks comes from its mirror. No command here reads stdin (the script arrives on it, and `bash -s`
# reads it a byte at a time): apt-get is given none, so it cannot take the rest of the script for an answer.
install_missing_tools() {
  apt-get update -qq </dev/null && apt-get install -y -qq zstd gdisk parted xfsprogs coreutils util-linux </dev/null >/dev/null
}

# guard_distinct_disks DEV...: no two of them are one disk under two names (`/dev/sdb` and its `/dev/disk/by-id/...` link are): a disk listed
# twice is formatted twice, under two labels, and the second format destroys what the first made. Each is compared by what `readlink -f`
# resolves it to; the arguments are paths of block devices already.
guard_distinct_disks() {
  local seen="" d real
  for d in "$@"; do
    real="$(readlink -f "$d")"
    case "$seen" in *"|$real|"*) die "$d is the same disk as another one of the list ($real): a disk is named once" ;; esac
    seen="$seen|$real|"
  done
}

PLAN_DEV=(); PLAN_ACT=(); PLAN_LABEL=()
# plan_data_disks DEV...: per disk keep|format and its label. KEEP_DATA=0: all formatted, numbered from the first label not in TAKEN (<DATA_PREFIX>0 is the boot
# partition's when BOOT_DATA=1). KEEP_DATA=1: <DATA_PREFIX>N is kept with its label, a blank disk is formatted with the lowest label no kept disk carries (B7-4),
# anything else stops the run.
plan_data_disks() {
  local d st name taken=" ${TAKEN:-} " n k
  PLAN_DEV=(); PLAN_ACT=(); PLAN_LABEL=()
  for d in "$@"; do
    if [ "$KEEP_DATA" != 1 ]; then PLAN_DEV+=("$d"); PLAN_ACT+=(format); PLAN_LABEL+=(""); continue; fi
    st="$(disk_state "$d")"
    case "$st" in
      "label $DATA_PREFIX"*)
        name="${st#label }"
        case "$taken" in *" $name "*) die "two disks carry the label $name ($d is the second): init would mount neither; fix the labels first" ;; esac
        taken="$taken$name "
        PLAN_DEV+=("$d"); PLAN_ACT+=(keep); PLAN_LABEL+=("$name") ;;
      "label "*) die "$d carries the label ${st#label }, not an azlin data disk: not formatting it" ;;
      blank) PLAN_DEV+=("$d"); PLAN_ACT+=(format); PLAN_LABEL+=("") ;;
      *) die "$d: ${st#* }$(refusal_note "$d") (KEEP_DATA=1 formats only blank disks)" ;;
    esac
  done
  n=0; k=0
  while [ "$k" -lt "${#PLAN_DEV[@]}" ]; do
    if [ "${PLAN_ACT[$k]}" = format ]; then
      while :; do case "$taken" in *" $DATA_PREFIX$n "*) n=$((n + 1)) ;; *) break ;; esac; done
      PLAN_LABEL[$k]="$DATA_PREFIX$n"; taken="$taken""$DATA_PREFIX$n "; n=$((n + 1))
    fi
    k=$((k + 1))
  done
}

# META_ACT: none | keep | format.
plan_meta_disk() {
  local st
  META_ACT=none
  [ -n "${META_DISK:-}" ] || return 0
  META_ACT=format
  [ "$KEEP_DATA" = 1 ] || return 0
  st="$(disk_state "$META_DISK")"
  case "$st" in
    "label $META_LABEL") META_ACT=keep ;;
    blank) ;;
    *) die "META_DISK $META_DISK: ${st#* } (KEEP_DATA=1 formats only a blank SSD or keeps $META_LABEL)" ;;
  esac
}

# The azlin labels DEV and its partitions carry (a file system label or a GPT partition name), comma separated; nothing when
# there are none; fails when lsblk does.
azlin_labels() { # dev
  local out
  out="$(lsblk -rno LABEL,PARTLABEL "$1")" || return 1
  printf '%s\n' "$out" | tr ' ' '\n' | { grep -E "^(${DATA_PREFIX}[0-9]*|${META_LABEL}|${ESP_LABEL})\$" || true; } | LC_ALL=C sort -u | paste -sd, -
}

# The node's data labels DEV and its partitions carry (the ESP's AZLINESP is not one: an image's boot disk has it), comma separated; nothing
# when there are none; fails when lsblk does.
data_labels_on() { # dev
  local l
  l="$(azlin_labels "$1")" || return 1
  printf '%s\n' "$l" | tr ',' '\n' | { grep -Ev "^(${ESP_LABEL})?\$" || true; } | paste -sd, -
}

# What to say of DEV in a refusal (a sentence, a leading space): the node's labels it carries, or how to treat it. A disk that blkid
# calls type none may have a partition table, and one partition of it may be a node's data (an old boot disk of a moved server): it is not
# to be wiped on the word of a refusal that does not say so.
refusal_note() { # dev
  local l
  l="$(data_labels_on "$1")" || { printf ' (lsblk could not list it: not guessing what it holds)'; return 0; }
  if [ -n "$l" ]; then
    printf ' (it carries %s: a node'"'"'s data, not blank - do not wipe it)' "$l"
  else
    printf ' (look at it first: a partition table or a file system on it is somebody'"'"'s data; xfs_repair brings a damaged XFS back, wipefs -a it only if it is yours to erase)'
  fi
}

# The script's own wall, before anything is written. A disk that carries an azlin label belongs to a node: it is formatted only
# when KEEP_DATA=1 (the disks of the node being moved are kept, and the plans above stop for any other) or WIPE_LABELLED=1.
guard_labelled() {
  local d l seen=()
  [ "$KEEP_DATA" != 1 ] && [ "${WIPE_LABELLED:-0}" != 1 ] || return 0
  for d in "$BOOT_REAL" ${DATA_DISKS[@]+"${DATA_DISKS[@]}"} ${META_REAL:+"$META_REAL"}; do
    l="$(azlin_labels "$d")" || die "lsblk could not list $d: not guessing whether it belongs to a node"
    [ -z "$l" ] || seen+=("$d ($l)")
  done
  [ "${#seen[@]}" -eq 0 ] || die "these disks carry a node's labels and would be formatted: ${seen[*]}. They are another node's unless this server held an azlin node that is gone: stop if it is not the server meant; otherwise run again with WIPE_LABELLED=1 (azctl --wipe-labelled)"
}

# A serial as azctl writes it into FOREIGN_SERIALS: lower case, no white space (what lsblk prints is padded or
# spaced differently from what a node's sysfs reports).
normal_serial() { # serial
  printf '%s' "$1" | tr -d '[:space:]' | tr '[:upper:]' '[:lower:]'
}

# The node a serial belongs to, from FOREIGN_SERIALS; nothing when it is no other node's. A serial under four
# characters is no identity (a stand-in disk's "0", "none").
node_of_serial() { # serial
  local want pair pairs=()
  want="$(normal_serial "$1")"
  [ "${#want}" -ge 4 ] || return 0
  read -r -a pairs <<<"${FOREIGN_SERIALS:-}" || true       # words, never globs
  for pair in ${pairs[@]+"${pairs[@]}"}; do
    if [ "$(normal_serial "${pair#*|}")" = "$want" ]; then printf '%s' "${pair%%|*}"; return 0; fi
  done
}

# The script's wall against another node's disk, before anything is written: a disk to be written whose serial
# azctl knows as another live node's stops the run, whatever KEEP_DATA and WIPE_LABELLED say (a label can be
# gone or wiped; a serial is the disk). A disk lsblk cannot read the serial of is not an identity either way.
guard_foreign_serials() {
  local d serial node seen=()
  [ -n "${FOREIGN_SERIALS:-}" ] || return 0
  for d in "$BOOT_REAL" ${DATA_DISKS[@]+"${DATA_DISKS[@]}"} ${META_REAL:+"$META_REAL"}; do
    serial="$(lsblk -dno SERIAL "$d")" || die "lsblk could not read the serial of $d: not guessing whether it belongs to another node"
    node="$(node_of_serial "$serial")"
    [ -z "$node" ] || seen+=("$d (serial $(normal_serial "$serial"), node $node's)")
  done
  [ "${#seen[@]}" -eq 0 ] || die "these disks belong to other nodes and would be written: ${seen[*]}. Nothing passes this: stop, the server named is not the one meant (a disk moved on purpose is the node's own when the move is of that node)"
}

# the tests source this file for the functions above and nothing else; run as a file or piped to `bash -s` it goes on
[ "${BASH_SOURCE[0]:-$0}" = "$0" ] || return 0

IMAGE="$1"; NODE_TOML="$2"; shift 2
DATA_DISKS=("$@")
BOOT_DISK="${BOOT_DISK:?BOOT_DISK is required: the disk the image goes to (azctl --boot-disk); nothing is guessed}"
BOOT_DATA="${BOOT_DATA:-0}"
KEEP_DATA="${KEEP_DATA:-0}"
WIPE_LABELLED="${WIPE_LABELLED:-0}"
FOREIGN_SERIALS="${FOREIGN_SERIALS:-}"
IMAGE_SHA256="${IMAGE_SHA256:?IMAGE_SHA256 is required: the disk image is checked against its signed hash}"
BOOT_ARGS="${BOOT_ARGS:-}"
META_DISK="${META_DISK:-}"
# GPT partition 3 of the boot disk starts at DATA_START (above): the same start on every run, so
# `node move --keep-data` finds the filesystem where it left it.

# the rescue system is a Debian with most of these; whatever is missing comes from its mirror
need=()
for tool in zstd sgdisk partprobe mkfs.xfs blkid lsblk sha256sum; do
  command -v "$tool" >/dev/null || need+=("$tool")
done
if [ "${#need[@]}" -gt 0 ]; then
  echo "== installing what the rescue system lacks: ${need[*]}"
  install_missing_tools
  for tool in "${need[@]}"; do command -v "$tool" >/dev/null || die "$tool is still missing after the install (no mirror?): nothing was written"; done
fi

[ -b "$BOOT_DISK" ] || die "BOOT_DISK $BOOT_DISK is not a block device"
BOOT_REAL="$(readlink -f "$BOOT_DISK")"
[ "$(lsblk -dno TYPE "$BOOT_REAL")" = disk ] || die "BOOT_DISK $BOOT_DISK ($BOOT_REAL) is not a whole disk"
for d in "${DATA_DISKS[@]}"; do
  [ -b "$d" ] || die "data disk $d is not a block device"
  [ "$(readlink -f "$d")" != "$BOOT_REAL" ] || die "data disk $d is the boot disk $BOOT_DISK"
done
guard_distinct_disks ${DATA_DISKS[@]+"${DATA_DISKS[@]}"}
if [ -n "$META_DISK" ]; then
  [ -b "$META_DISK" ] || die "META_DISK $META_DISK is not a block device"
  META_REAL="$(readlink -f "$META_DISK")"
  [ "$META_REAL" != "$BOOT_REAL" ] || die "META_DISK $META_DISK is the boot disk $BOOT_DISK"
  for d in "${DATA_DISKS[@]}"; do
    [ "$(readlink -f "$d")" != "$META_REAL" ] || die "META_DISK $META_DISK is the data disk $d"
  done
fi

echo "== disks in this server:"
lsblk -d -o NAME,SIZE,ROTA,TRAN,MODEL,SERIAL
echo "== boot disk $BOOT_DISK ($BOOT_REAL), data partition on it: $BOOT_DATA; data disks ${DATA_DISKS[*]:-none}; metadata SSD ${META_DISK:-none}"
[ -d /sys/firmware/efi ] && echo "== firmware: UEFI" || echo "== firmware: legacy BIOS (Limine handles both)"

# a disk that belongs to a node stops the run here, before the image is even looked at
guard_foreign_serials
guard_labelled

# the image azctl copied here, checked before anything is written
IMG="$IMAGE"
[ -f "$IMG" ] || die "no disk image at $IMG"
echo "$IMAGE_SHA256  $IMG" | sha256sum -c - || die "the image's SHA-256 is not the signed manifest's"

# every decision is made here, before the first byte is written: a refusal (a disk blkid cannot
# read, one that holds somebody else's data) leaves every disk as it was
guard_boot_disk
KEEP_BOOT_DATA=0
if [ "$BOOT_DATA" = 1 ] && [ "$KEEP_DATA" = 1 ]; then plan_boot_data; fi
TAKEN=""; if [ "$BOOT_DATA" = 1 ]; then TAKEN="${DATA_PREFIX}0"; fi
plan_data_disks ${DATA_DISKS[@]+"${DATA_DISKS[@]}"}
plan_meta_disk

zstd -dc "$IMG" | dd of="$BOOT_REAL" bs=4M conv=fsync status=progress
rm -f "$IMG"
# the image's GPT ends after 300 MiB: its backup header moves to the end of the disk
sgdisk -e "$BOOT_REAL" >/dev/null
if [ "$BOOT_DATA" = 1 ]; then
  sgdisk -n "3:$DATA_START:0" -t 3:8300 -c "3:${DATA_PREFIX}0" "$BOOT_REAL" >/dev/null
fi
partprobe "$BOOT_REAL" || true
sleep 2

ESP="$(part_by_label "$BOOT_REAL" "$ESP_LABEL")" || die "lsblk could not list the partitions of $BOOT_DISK"
[ -n "$ESP" ] || die "no $ESP_LABEL partition on $BOOT_DISK"
mkdir -p /mnt/esp && mount "$ESP" /mnt/esp
mkdir -p /mnt/esp/azlin && install -m 0600 "$NODE_TOML" /mnt/esp/azlin/node.toml
# this model's consoles (the profile's boot_args) in place of the image's default console
if [ -n "$BOOT_ARGS" ]; then
  conf=/mnt/esp/boot/limine/limine.conf
  args="$(printf '%s' "$BOOT_ARGS" | sed 's/[&|\\]/\\&/g')"
  sed -i "s|^\(    cmdline: \)console=[^ ]* |\1$args |" "$conf"
fi
umount /mnt/esp

if [ "$BOOT_DATA" = 1 ]; then
  BOOT_PART="$(part_by_label "$BOOT_REAL" "${DATA_PREFIX}0")" || die "lsblk could not list $BOOT_DISK's partitions after sgdisk"
  [ -n "$BOOT_PART" ] || die "no ${DATA_PREFIX}0 partition on $BOOT_DISK after sgdisk"
  if [ "$KEEP_BOOT_DATA" = 1 ]; then
    echo "== keeping $BOOT_PART (${DATA_PREFIX}0)"
  else
    mkfs.xfs -q -f -L "${DATA_PREFIX}0" -m crc=1,finobt=1 "$BOOT_PART"      # the boot disk is overwritten by contract
  fi
fi
# KEEP_DATA=1 (`azctl node move --keep-data`, §7.14): a disk that carries a $DATA_PREFIX* label is kept as it
# is (the node's volumes, meta.db and Raft log are on it); only a disk that is positively blank gets XFS,
# and without -f, so a signature stops mkfs itself. The plan above has already stopped the run for any other.
k=0
while [ "$k" -lt "${#PLAN_DEV[@]}" ]; do
  d="${PLAN_DEV[$k]}"; label="${PLAN_LABEL[$k]}"
  if [ "${PLAN_ACT[$k]}" = keep ]; then
    echo "== keeping $d ($label)"
  elif [ "$KEEP_DATA" = 1 ]; then
    mkfs.xfs -q -L "$label" -m crc=1,finobt=1 "$d"
  else
    mkfs.xfs -q -f -L "$label" -m crc=1,finobt=1 "$d"
  fi
  k=$((k + 1))
done
# the metadata SSD (R01): its own label, never a data disk's; kept on KEEP_DATA=1 when it is one
case "$META_ACT" in
  keep) echo "== keeping $META_DISK ($META_LABEL)" ;;
  format)
    if [ "$KEEP_DATA" = 1 ]; then mkfs.xfs -q -L "$META_LABEL" -m crc=1,finobt=1 "$META_DISK"
    else mkfs.xfs -q -f -L "$META_LABEL" -m crc=1,finobt=1 "$META_DISK"; fi ;;
esac
sync
echo "== provisioned; rebooting"
reboot
