#!/usr/bin/env bash
# Build an official Alpine Linux minirootfs ext4 image for OsKernel_ECC
# (OSKERNEL_STRICT_ROOTFS=1, zero hand-written init or shell wrappers).
#
# Features:
#   - Downloads (or uses cached/offline) official Alpine 3.25.0 minirootfs with
#     SHA-256 verification.
#   - Installs official Alpine v3.25 `.apk` packages (currently `micropython` +
#     `libffi` on riscv64; loongarch64 micropython is not yet packaged in Alpine
#     v3.25 community).
#   - Installs OsKernel_ECC's standard-Linux `/dev/fb0` and benchmark utilities
#     (`2048`, `fbtest`, `osbench`, `sysinfo`) into standard FHS `/usr/local/bin/`.

set -euo pipefail

ARCH=""
OUT=""
SIZE_MB="64"
ALPINE_VER="3.25.0"
ALPINE_BRANCH="v3.25"
MIRROR="${ALPINE_MIRROR:-https://dl-cdn.alpinelinux.org/alpine}"
DEFAULT_PERSIST_CACHE="${XDG_CACHE_HOME:-${HOME:-/tmp}/.cache}/osk-ecc-alpine"
if [[ -n "${ALPINE_CACHE_DIR:-}" ]]; then
  CACHE_DIR="$ALPINE_CACHE_DIR"
elif mkdir -p "$DEFAULT_PERSIST_CACHE" 2>/dev/null && [[ -w "$DEFAULT_PERSIST_CACHE" ]]; then
  CACHE_DIR="$DEFAULT_PERSIST_CACHE"
else
  CACHE_DIR="/tmp/osk-ecc-alpine-cache"
fi
TARBALL=""
WITH_LOCAL_TOOLS="1"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch) ARCH="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --size-mb) SIZE_MB="$2"; shift 2 ;;
    --tarball) TARBALL="$2"; shift 2 ;;
    --version) ALPINE_VER="$2"; shift 2 ;;
    --mirror) MIRROR="$2"; shift 2 ;;
    --no-local-tools) WITH_LOCAL_TOOLS="0"; shift 1 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "$ARCH" || -z "$OUT" ]]; then
  echo "usage: $0 --arch <riscv64|loongarch64> --out <img-path> [--size-mb 32] [--tarball <path>]" >&2
  exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
DEMO_DIR="$ROOT_DIR/demo"

EXPECTED_SHA256=""
case "$ARCH" in
  riscv64)
    if [[ "$ALPINE_VER" == "3.25.0" ]]; then
      EXPECTED_SHA256="9f059906a5ce5281062edf56540e5b4cc281e24f173c4a1ce1d7e8b799d4991f"
    fi
    ;;
  loongarch64)
    if [[ "$ALPINE_VER" == "3.25.0" ]]; then
      EXPECTED_SHA256="88d2b580cb770b248c681ef0d216f31b0c6fb09620f5c7895acad7539c21f353"
    fi
    ;;
  *)
    echo "unsupported arch: $ARCH (expected riscv64 or loongarch64)" >&2
    exit 2
    ;;
esac

verify_sha256() {
  local file="$1"
  local expected="$2"
  [[ -z "$expected" ]] && return 0
  local actual
  actual="$(sha256sum "$file" | awk '{print $1}')"
  if [[ "$actual" != "$expected" ]]; then
    echo "sha256 mismatch for $file: got $actual expected $expected" >&2
    exit 1
  fi
}

install_apk() {
  local repo="$1"
  local filename="$2"
  local sha="$3"
  local pkg_dir="$CACHE_DIR/pkgs-${ARCH}"
  local apk_path="$pkg_dir/$filename"
  mkdir -p "$pkg_dir"
  if [[ ! -f "$apk_path" ]]; then
    local url="${MIRROR}/${ALPINE_BRANCH}/${repo}/${ARCH}/${filename}"
    echo "downloading $url ..."
    curl -fSL -o "${apk_path}.part" "$url"
    mv "${apk_path}.part" "$apk_path"
  fi
  verify_sha256 "$apk_path" "$sha"
  tar --warning=no-unknown-keyword --no-same-owner --no-same-permissions \
    --exclude='.SIGN.*' --exclude='.PKGINFO' --exclude='.pre-*' \
    --exclude='.post-*' --exclude='.trigger' \
    -xzf "$apk_path" -C "$ROOTFS"
}

compile_local_tool() {
  local src="$1"
  local dst="$2"
  case "$ARCH" in
    riscv64)
      riscv64-linux-gnu-gcc \
        -O2 -Wall -Wextra -ffreestanding -fno-builtin -nostdlib -static \
        -fno-stack-protector -I"$DEMO_DIR" \
        "$src" -o "$dst"
      ;;
    loongarch64)
      clang --target=loongarch64-unknown-linux-gnu \
        -Os -Wall -Wextra -ffreestanding -fno-builtin -nostdlib -static \
        -fno-stack-protector -fuse-ld=lld -I"$DEMO_DIR" \
        "$src" -o "$dst"
      ;;
  esac
}

if [[ -z "$TARBALL" ]]; then
  mkdir -p "$CACHE_DIR"
  TARBALL="$CACHE_DIR/alpine-minirootfs-${ALPINE_VER}-${ARCH}.tar.gz"
  if [[ ! -f "$TARBALL" ]]; then
    URL="${MIRROR}/${ALPINE_BRANCH}/releases/${ARCH}/alpine-minirootfs-${ALPINE_VER}-${ARCH}.tar.gz"
    echo "downloading $URL ..."
    curl -fL -o "${TARBALL}.part" "$URL"
    mv "${TARBALL}.part" "$TARBALL"
  fi
fi

if [[ ! -f "$TARBALL" ]]; then
  echo "missing Alpine minirootfs tarball: $TARBALL" >&2
  exit 1
fi
verify_sha256 "$TARBALL" "$EXPECTED_SHA256"

WORKDIR="$(mktemp -d)"
trap 'rm -rf "$WORKDIR"' EXIT

ROOTFS="$WORKDIR/root"
mkdir -p "$ROOTFS"
# Extract official Alpine minirootfs cleanly without requiring root privileges.
tar --no-same-owner --no-same-permissions -xzf "$TARBALL" -C "$ROOTFS"

# Ensure standard mountpoints/dirs exist and configure serial console inittab
# (Alpine minirootfs defaults to container mode without openrc/ttyS0).
mkdir -p "$ROOTFS/tmp" "$ROOTFS/proc" "$ROOTFS/dev" "$ROOTFS/root" "$ROOTFS/workspace" "$ROOTFS/usr/local/bin"
cat > "$ROOTFS/etc/inittab" <<'EOF'
# Standard BusyBox inittab configured for QEMU virt serial console
::sysinit:/bin/mkdir -p /tmp /proc /dev /workspace
console::respawn:-/bin/sh
::ctrlaltdel:/sbin/reboot
::shutdown:/sbin/poweroff
EOF

# Install official Alpine v3.25 lightweight Python (`micropython`) and C compiler
# (`tcc` + `tcc-libs` + `musl-dev`) on riscv64.
if [[ "$ARCH" == "riscv64" && "$ALPINE_VER" == "3.25.0" ]]; then
  install_apk main "libffi-3.8.2-r1.apk" "33601e555dcc162684bf8c68be865eab39a1bf1466b6cf619d80d9347a8ab04e"
  install_apk community "micropython-1.29.0-r0.apk" "0e141aaaf5c04b2eaba990020961cce44b4a56eff7f704fb3d554dd6ddd7878f"
  chmod 755 "$ROOTFS/usr/bin/micropython"
  ln -sf /usr/bin/micropython "$ROOTFS/usr/local/bin/python"

  install_apk main "musl-dev-1.2.6-r7.apk" "f8bdaf55c5a6c8034d129af72e9575b7154ed8edc3981f60ea4f9606c9460ca7"
  install_apk community "tcc-libs-0.9.27_git20260714-r1.apk" "a5147d97d1ab49a04a55b2ef69f514890e68a5413c750aab7bd10a0d0b72184d"
  install_apk community "tcc-dev-0.9.27_git20260714-r1.apk" "80fd9811df8f1886af33b4b8e6c95e4d330e5c318b4bae6a6d6ab5e5f6265ef7"
  install_apk community "tcc-0.9.27_git20260714-r1.apk" "00bdb3ebbe3cb2fa0a920d547f288c29662b24f8bcd25c786311442a1aa9c4b4"
  chmod 755 "$ROOTFS/usr/bin/tcc"
  ln -sf /usr/bin/tcc "$ROOTFS/usr/local/bin/cc"
fi

# Optionally install standard-Linux `/dev/fb0` demos & benchmarks into /usr/local/bin.
if [[ "$WITH_LOCAL_TOOLS" == "1" ]]; then
  for src in "$DEMO_DIR"/bin/*.c; do
    [[ -e "$src" ]] || continue
    name="$(basename "$src" .c)"
    compile_local_tool "$src" "$ROOTFS/usr/local/bin/$name"
    chmod 755 "$ROOTFS/usr/local/bin/$name"
  done
fi

rm -f "$OUT"
truncate -s "${SIZE_MB}M" "$OUT"
mke2fs -t ext4 -q -F -d "$ROOTFS" "$OUT" >/dev/null

echo "built official Alpine Linux ${ALPINE_VER} ext4 rootfs (${ARCH}): $OUT"
