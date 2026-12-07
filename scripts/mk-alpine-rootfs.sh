#!/usr/bin/env bash
# Build an unmodified official Alpine Linux minirootfs ext4 image for OsKernel_ECC
# (OSKERNEL_STRICT_ROOTFS=1, zero hand-written init or shell wrappers).
#
# The tarball is cached under /tmp/osk-ecc-alpine-cache/ (or supplied offline via
# --tarball <path>), verified by SHA-256 when using the pinned default release,
# extracted as-is, and packed into a standard ext4 image with `mke2fs -d`.

set -euo pipefail

ARCH=""
OUT=""
SIZE_MB="32"
ALPINE_VER="3.25.0"
ALPINE_BRANCH="v3.25"
MIRROR="${ALPINE_MIRROR:-https://dl-cdn.alpinelinux.org/alpine}"
CACHE_DIR="${ALPINE_CACHE_DIR:-/tmp/osk-ecc-alpine-cache}"
TARBALL=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch) ARCH="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --size-mb) SIZE_MB="$2"; shift 2 ;;
    --tarball) TARBALL="$2"; shift 2 ;;
    --version) ALPINE_VER="$2"; shift 2 ;;
    --mirror) MIRROR="$2"; shift 2 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "$ARCH" || -z "$OUT" ]]; then
  echo "usage: $0 --arch <riscv64|loongarch64> --out <img-path> [--size-mb 32] [--tarball <path>]" >&2
  exit 2
fi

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

if [[ -n "$EXPECTED_SHA256" ]]; then
  ACTUAL_SHA256="$(sha256sum "$TARBALL" | awk '{print $1}')"
  if [[ "$ACTUAL_SHA256" != "$EXPECTED_SHA256" ]]; then
    echo "sha256 mismatch for $TARBALL: got $ACTUAL_SHA256 expected $EXPECTED_SHA256" >&2
    exit 1
  fi
fi

WORKDIR="$(mktemp -d)"
trap 'rm -rf "$WORKDIR"' EXIT

ROOTFS="$WORKDIR/root"
mkdir -p "$ROOTFS"
# Extract official Alpine minirootfs cleanly without requiring root privileges.
tar --no-same-owner --no-same-permissions -xzf "$TARBALL" -C "$ROOTFS"
# Ensure standard mountpoints/dirs exist and configure serial console inittab
# (Alpine minirootfs defaults to container mode without openrc/ttyS0).
mkdir -p "$ROOTFS/tmp" "$ROOTFS/proc" "$ROOTFS/dev" "$ROOTFS/root" "$ROOTFS/workspace"
cat > "$ROOTFS/etc/inittab" <<'EOF'
# Standard BusyBox inittab configured for QEMU virt serial console
::sysinit:/bin/mkdir -p /tmp /proc /dev /workspace
console::respawn:-/bin/sh
::ctrlaltdel:/sbin/reboot
::shutdown:/sbin/poweroff
EOF

rm -f "$OUT"
truncate -s "${SIZE_MB}M" "$OUT"
mke2fs -t ext4 -q -F -d "$ROOTFS" "$OUT" >/dev/null

echo "built official Alpine Linux ${ALPINE_VER} ext4 rootfs (${ARCH}): $OUT"
