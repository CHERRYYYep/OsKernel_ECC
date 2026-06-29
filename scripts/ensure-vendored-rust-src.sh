#!/usr/bin/env sh
set -eu

if [ "$#" -ne 2 ]; then
    echo "usage: $0 <rustc> <vendored-rust-src>" >&2
    exit 2
fi

RUSTC="$1"
VENDORED_SRC="$2"
EXPECTED_RELEASE="1.86.0-nightly"

if [ ! -f "${VENDORED_SRC}/library/Cargo.lock" ]; then
    echo "missing vendored rust-src: ${VENDORED_SRC}/library/Cargo.lock" >&2
    exit 1
fi

SYSROOT="$("${RUSTC}" --print sysroot)"
SYSROOT_SRC="${SYSROOT}/lib/rustlib/src/rust"

RUSTC_RELEASE="$("${RUSTC}" --version --verbose | awk '/^release: / { print $2 }')"
if [ "${RUSTC_RELEASE}" != "${EXPECTED_RELEASE}" ]; then
    echo "LoongArch offline build is pinned to ${EXPECTED_RELEASE}; current rustc is ${RUSTC_RELEASE}" >&2
    echo "use the matching toolchain or update rustsysroot/src and third_party/cargo-vendor together" >&2
    exit 1
fi

if [ -f "${SYSROOT_SRC}/library/Cargo.lock" ]; then
    exit 0
fi

if [ -e "${SYSROOT_SRC}" ] || [ -L "${SYSROOT_SRC}" ]; then
    echo "rust-src path exists but is incomplete: ${SYSROOT_SRC}" >&2
    echo "remove it or install rust-src for this toolchain" >&2
    exit 1
fi

mkdir -p "$(dirname "${SYSROOT_SRC}")"
ln -s "${VENDORED_SRC}" "${SYSROOT_SRC}"
echo "linked vendored rust-src: ${SYSROOT_SRC} -> ${VENDORED_SRC}"
