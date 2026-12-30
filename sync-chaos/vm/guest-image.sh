# guest-image.sh, read by run-vm.sh and power-cut.sh: the Debian image that the guest starts from.
#
#   guest_image x86_64      prints the path of the image in the cache, and fetches it when it is not there
#
# It names the image of one day and its SHA-512. Debian's own list of sums is on the same server as the image, so it cannot tell when somebody
# changed both. For a newer one take the folder name and the two sums from https://cloud.debian.org/images/cloud/bookworm/.
GUEST_BUILD=20261209-2687

guest_image() {
  local cpu want name cache="${XDG_CACHE_HOME:-$HOME/.cache}/azlin/sync-chaos"
  case "$1" in
    x86_64) cpu=amd64 want=b2d62a18c4b9101f7c554b23488933d8bd7dffcfc5c0da3126b541601381bab4cd63fd12c75b25dd1cd3fbbcc43a98f796815daedd8f0e73c96e504c047292ab ;;
    aarch64) cpu=arm64 want=d0d422721265b17f46563cbf02f9ee0b58662619f6502dd4fb79933d7f67514ba6bea67f4c92461161e348a67d6c65892962cf20e59301455849d253922d5069 ;;
    *) echo "no guest image for $1" >&2; return 2 ;;
  esac
  name="debian-12-genericcloud-$cpu-$GUEST_BUILD.qcow2"
  if [ ! -f "$cache/$name" ]; then
    mkdir -p "$cache"
    curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -A 'azul-supply-chain-gate (+https://github.com/fschutt/azul)' -o "$cache/$name.part" "https://cloud.debian.org/images/cloud/bookworm/$GUEST_BUILD/$name" || return 1
    echo "$want  $cache/$name.part" | sha512sum -c - >&2 || { echo "$cache/$name.part is not the image that guest-image.sh names" >&2; return 1; }
    mv "$cache/$name.part" "$cache/$name"
  fi
  echo "$cache/$name"
}
