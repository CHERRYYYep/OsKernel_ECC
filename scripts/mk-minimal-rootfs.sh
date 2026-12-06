#!/usr/bin/env bash
# Build a minimal standalone standard Linux ext4 rootfs (~4 MiB) containing:
#   - /sbin/init         (freestanding dual-arch self-test binary)
#   - /bin/nmagic_ok     (valid ELF with shared boundary-page PT_LOAD segments)
#   - /tmp/bad_*         (malformed and missing-PT_INTERP ELF negative fixtures)
#
# Requires no root privileges (uses mke2fs -t ext4 -d) and no 4 GiB disk image.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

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

TMPDIR="$(mktemp -d)"
trap 'rm -rf "${TMPDIR}"' EXIT

ROOT="${TMPDIR}/root"
mkdir -p "${ROOT}/sbin" "${ROOT}/bin" "${ROOT}/tmp"

cat > "${TMPDIR}/nmagic_ok.c" <<'EOF'
volatile int rw_sentinel = 42;
void _start(void) {
    long code = rw_sentinel;
#if defined(__riscv)
    register long a0 __asm__("a0") = code;
    register long a7 __asm__("a7") = 94;
    __asm__ volatile("ecall" : "+r"(a0) : "r"(a7));
#elif defined(__loongarch__)
    register long a0 __asm__("$a0") = code;
    register long a7 __asm__("$a7") = 94;
    __asm__ volatile("syscall 0" : "+r"(a0) : "r"(a7));
#endif
    while (1) {}
}
EOF

case "${ARCH}" in
    riscv64)
        CC="${RISCV64_CC:-riscv64-linux-gnu-gcc}"
        "${CC}" -O2 -ffreestanding -fno-builtin -nostdlib -static \
            "${SCRIPT_DIR}/selftest_init.c" -o "${ROOT}/sbin/init"
        "${CC}" -O2 -ffreestanding -fno-builtin -nostdlib -static -Wl,--nmagic \
            "${TMPDIR}/nmagic_ok.c" -o "${ROOT}/bin/nmagic_ok"
        ELF_MACHINE=243
        WRONG_MACHINE=258
        ;;
    loongarch64)
        CC="${LA64_CC:-clang}"
        "${CC}" --target=loongarch64-unknown-linux-gnu -Os \
            -ffreestanding -fno-builtin -nostdlib -static -fuse-ld=lld \
            "${SCRIPT_DIR}/selftest_init.c" -o "${ROOT}/sbin/init"
        "${CC}" --target=loongarch64-unknown-linux-gnu -Os \
            -ffreestanding -fno-builtin -nostdlib -static -fuse-ld=lld -Wl,--nmagic \
            "${TMPDIR}/nmagic_ok.c" -o "${ROOT}/bin/nmagic_ok"
        ELF_MACHINE=258
        WRONG_MACHINE=243
        ;;
    *)
        echo "unsupported arch: ${ARCH} (expected riscv64 or loongarch64)" >&2
        exit 2
        ;;
esac

python3 - "${ROOT}/tmp" "${ELF_MACHINE}" "${WRONG_MACHINE}" <<'PY'
import os, struct, sys

out_dir = sys.argv[1]
machine = int(sys.argv[2])
wrong_machine = int(sys.argv[3])

def make_single_load_elf(e_machine, phoff=64, phnum=1, entry=0x10000,
                         p_offset=0, p_vaddr=0x10000, p_filesz=0x100,
                         p_memsz=0x100, payload_len=0x100):
    ehdr = struct.pack('<16sHHIQQQIHHHHHH',
        b'\x7fELF\x02\x01\x01' + b'\x00' * 9,
        2, e_machine, 1, entry, phoff, 0, 0, 64, 56, phnum, 0, 0, 0)
    phdr = struct.pack('<IIQQQQQQ',
        1, 5, p_offset, p_vaddr, p_vaddr, p_filesz, p_memsz, 0x1000)
    data = ehdr + phdr
    if len(data) < payload_len:
        data += b'\x00' * (payload_len - len(data))
    return data

def make_missing_interp_elf(e_machine):
    interp_path = b'/lib/ld-missing-selftest.so\x00'
    phoff = 64
    interp_off = 64 + 56 * 2
    ehdr = struct.pack('<16sHHIQQQIHHHHHH',
        b'\x7fELF\x02\x01\x01' + b'\x00' * 9,
        2, e_machine, 1, 0x10000, phoff, 0, 0, 64, 56, 2, 0, 0, 0)
    ph_load = struct.pack('<IIQQQQQQ',
        1, 5, 0, 0x10000, 0x10000, 0x200, 0x200, 0x1000)
    ph_interp = struct.pack('<IIQQQQQQ',
        3, 4, interp_off, 0x10000 + interp_off, 0x10000 + interp_off,
        len(interp_path), len(interp_path), 1)
    data = ehdr + ph_load + ph_interp + interp_path
    data += b'\x00' * (0x200 - len(data))
    return data

fixtures = {
    "bad_trunc": make_single_load_elf(machine, p_filesz=0x4000, p_memsz=0x4000, payload_len=128),
    "bad_overflow": make_single_load_elf(machine, p_vaddr=0xfffffffffffff000, p_filesz=0, p_memsz=0x2000, payload_len=128),
    "bad_kernel_va": make_single_load_elf(machine, entry=0xffffffc080200000, p_vaddr=0xffffffc080200000, p_filesz=0, p_memsz=0x1000, payload_len=128),
    "bad_machine": make_single_load_elf(wrong_machine, payload_len=0x200),
    "bad_interp": make_missing_interp_elf(machine),
}

for name, blob in fixtures.items():
    with open(os.path.join(out_dir, name), "wb") as fh:
        fh.write(blob)
PY

mkdir -p "$(dirname "${OUT}")"
rm -f "${OUT}"
"${MKE2FS}" -q -t ext4 -d "${ROOT}" "${OUT}" 4M
echo "built minimal ext4 rootfs (${ARCH}): ${OUT}"
