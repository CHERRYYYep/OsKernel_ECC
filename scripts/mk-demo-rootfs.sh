#!/usr/bin/env bash
# Build a standalone ~4 MiB standard Linux ext4 demo rootfs for OsKernel_ECC.
#
# Runs under OSKERNEL_STRICT_ROOTFS=1 (zero competition compat rules, zero
# 4 GiB disk image dependency):
#   - /sbin/init       (interactive demo shell & launcher, demo/init.c)
#   - /bin/*           (every freestanding C program under demo/bin/*.c)
#   - /etc/motd        (welcome note for `cat /etc/motd`)
#   - /README.txt      (quick reference inside the live OS)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
DEMO_DIR="${ROOT_DIR}/demo"

ARCH=""
OUT=""

while [ "$#" -gt 0 ]; do
    case "$1" in
        --arch)
            ARCH="${2:-}"
            shift 2
            ;;
        --out)
            OUT="${2:-}"
            shift 2
            ;;
        -h|--help)
            echo "usage: $0 --arch <riscv64|loongarch64> --out <ext4-image-path>"
            exit 0
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

if [ -z "${ARCH}" ] || [ -z "${OUT}" ]; then
    echo "usage: $0 --arch <riscv64|loongarch64> --out <ext4-image-path>" >&2
    exit 2
fi

MKE2FS="$(command -v mke2fs || command -v /usr/sbin/mke2fs || command -v /sbin/mke2fs || true)"
if [ -z "${MKE2FS}" ]; then
    echo "error: mke2fs (e2fsprogs) is required to create ext4 image" >&2
    exit 1
fi

compile_prog() {
    local src="$1"
    local dst="$2"
    case "${ARCH}" in
        riscv64)
            local cc="${RISCV64_CC:-riscv64-linux-gnu-gcc}"
            "${cc}" -O2 -Wall -Wextra -ffreestanding -fno-builtin -nostdlib -static \
                -I"${DEMO_DIR}" "${src}" -o "${dst}"
            ;;
        loongarch64)
            local cc="${LA64_CC:-clang}"
            "${cc}" --target=loongarch64-unknown-linux-gnu -Os -Wall -Wextra \
                -ffreestanding -fno-builtin -nostdlib -static -fuse-ld=lld \
                -I"${DEMO_DIR}" "${src}" -o "${dst}"
            ;;
        *)
            echo "unsupported arch: ${ARCH} (expected riscv64 or loongarch64)" >&2
            exit 2
            ;;
    esac
}

TMPDIR="$(mktemp -d)"
trap 'rm -rf "${TMPDIR}"' EXIT

STAGE="${TMPDIR}/root"
mkdir -p "${STAGE}/sbin" "${STAGE}/bin" "${STAGE}/etc" "${STAGE}/tmp"

compile_prog "${DEMO_DIR}/init.c" "${STAGE}/sbin/init"

if [ -d "${DEMO_DIR}/bin" ]; then
    shopt -s nullglob
    for src in "${DEMO_DIR}/bin/"*.c; do
        name="$(basename "${src}" .c)"
        compile_prog "${src}" "${STAGE}/bin/${name}"
    done
    shopt -u nullglob
fi

cat > "${STAGE}/etc/motd" <<EOF
Welcome to OsKernel_ECC (${ARCH}, OSKERNEL_STRICT_ROOTFS=1)!
Dual-arch higher-half Rust OS kernel with Copy-on-Write fork,
two-phase validated ELF loading, and Linux TTY/ppoll semantics.
EOF

cat > "${STAGE}/README.txt" <<'EOF'
OsKernel_ECC Standalone Demo Image
----------------------------------
Built-in shell commands:
  help        List built-ins and /bin programs
  ls [dir]    Browse rootfs or /proc directories
  cat <file>  Read regular files or /proc/meminfo, /proc/self/stat
  cd [dir]    Change working directory
  pwd         Show working directory
  clear       Clear terminal screen
  exit        Shut down QEMU cleanly
EOF

mkdir -p "$(dirname "${OUT}")"
rm -f "${OUT}"
"${MKE2FS}" -q -t ext4 -d "${STAGE}" "${OUT}" 4M
echo "built standalone demo ext4 rootfs (${ARCH}): ${OUT}"
