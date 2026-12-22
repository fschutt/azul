# The pinned Linux build image (§16, D59): everything `image/build.sh` needs for kernels, Limine, ISOs and
# disk images. Rust itself is installed by build.sh from the input cache (rustup, pinned), so the image
# stays a plain Debian with tools. `azctl build` uses it on macOS; CI and Linux hosts run build.sh natively.
FROM debian:trixie-20261020-slim@sha256:62bd423aeee912639ca8ee681c2b762cb3e25137e0a92b20be455898a9f034ad

ENV DEBIAN_FRONTEND=noninteractive SOURCE_DATE_EPOCH=0 TZ=UTC LC_ALL=C.UTF-8

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential bc bison flex libelf-dev libssl-dev cpio zstd xz-utils \
    gcc-aarch64-linux-gnu xorriso mtools dosfstools xfsprogs gdisk \
    ca-certificates curl git python3 pkg-config \
    nasm clang lld llvm \
    && rm -rf /var/lib/apt/lists/*

# The input cache is mounted at /root/.cache/azlin/build; the repo at /work/iso.
WORKDIR /work/iso
ENV AZLIN_BUILD_IN_CONTAINER=1 CARGO_HOME=/root/.cargo RUSTUP_HOME=/root/.rustup PATH=/root/.cargo/bin:/root/.cache/azlin/build/zig-0.17.0-x86_64-linux:$PATH
