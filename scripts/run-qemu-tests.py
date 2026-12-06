#!/usr/bin/env python3
"""Host-side QEMU test runner and verifier for OsKernel_ECC.

Never trusts QEMU's exit code alone (LoongArch64 ACPI GED shutdown always exits
0, and a silent early exit or zero-case queue must fail). Instead, verifies:
  1. QEMU terminates cleanly within the timeout (no hang/crash).
  2. Serial log contains no kernel panic or fatal kernel trap markers.
  3. Serial log contains a valid `TEST_SUMMARY` line matching `--arch` and
     optional `--suite`, with `passed + failed == total`, `total >= min_total`,
     and `failed <= max_failed` (default 0).
  4. On RISC-V 64, QEMU exit code matches expected pass/fail status when
     `max_failed == 0`.
"""

import argparse
import os
import re
import subprocess
import sys
import time

SUMMARY_RE = re.compile(
    r"TEST_SUMMARY\s+arch=(\S+)\s+suite=(\S+)\s+passed=(\d+)\s+failed=(\d+)\s+total=(\d+)"
)

FATAL_PATTERNS = (
    "Panicked at",
    "fatal_trap",
    "Unsupported trap",
    "kernel panic",
    "KernelPageFault",
)


def build_qemu_cmd(args: argparse.Namespace) -> list[str]:
    if args.arch == "riscv64":
        return [
            args.qemu or "qemu-system-riscv64",
            "-machine",
            "virt",
            "-kernel",
            args.kernel,
            "-m",
            args.mem,
            "-nographic",
            "-monitor",
            "none",
            "-smp",
            "1",
            "-bios",
            "default",
            "-drive",
            f"file={args.img},if=none,format=raw,readonly=on,id=x0",
            "-device",
            "virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0",
            "-no-reboot",
            "-device",
            "virtio-net-device,netdev=net",
            "-netdev",
            "user,id=net",
            "-rtc",
            "base=utc",
        ]
    return [
        args.qemu or "qemu-system-loongarch64",
        "-machine",
        "virt",
        "-kernel",
        args.kernel,
        "-m",
        args.mem,
        "-nographic",
        "-smp",
        "1",
        "-drive",
        f"file={args.img},if=none,format=raw,readonly=on,id=la0",
        "-device",
        "virtio-blk-pci,drive=la0",
        "-no-reboot",
    ]


def parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Run OsKernel_ECC QEMU tests and verify TEST_SUMMARY.")
    p.add_argument("--arch", required=True, choices=["riscv64", "loongarch64"])
    p.add_argument("--kernel", required=True, help="Path to built kernel ELF.")
    p.add_argument("--img", required=True, help="Path to ext4 rootfs image (mounted read-only).")
    p.add_argument("--suite", default=None, help="Expected suite name in TEST_SUMMARY.")
    p.add_argument("--timeout", type=int, default=60, help="QEMU timeout in seconds (default: 60).")
    p.add_argument("--mem", default="1G", help="QEMU RAM size (default: 1G).")
    p.add_argument("--qemu", default=None, help="Override QEMU binary path.")
    p.add_argument(
        "--max-failed",
        type=int,
        default=0,
        help="Maximum allowed failed test cases (default: 0).",
    )
    p.add_argument(
        "--min-total",
        type=int,
        default=1,
        help="Minimum required total executed test cases (default: 1).",
    )
    p.add_argument("--log", default=None, help="Optional file path to save raw serial output.")
    p.add_argument("--verbose", action="store_true", help="Print full serial output even on pass.")
    return p.parse_args()


def main() -> int:
    args = parse_args()
    for label, path in (("kernel", args.kernel), ("image", args.img)):
        if not os.path.exists(path):
            print(f"[FAIL] missing {label}: {path}", file=sys.stderr)
            return 1

    cmd = build_qemu_cmd(args)
    start = time.monotonic()
    timed_out = False
    try:
        proc = subprocess.run(
            cmd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=args.timeout,
        )
        raw_bytes = proc.stdout or b""
        rc = proc.returncode
    except subprocess.TimeoutExpired as exc:
        timed_out = True
        raw_bytes = exc.stdout or b""
        rc = -1
    elapsed = time.monotonic() - start
    output = raw_bytes.decode("utf-8", errors="replace").replace("\x00", "")

    if args.log:
        os.makedirs(os.path.dirname(os.path.abspath(args.log)), exist_ok=True)
        with open(args.log, "w", encoding="utf-8") as fh:
            fh.write(output)

    errors: list[str] = []
    if timed_out:
        errors.append(f"QEMU timed out after {args.timeout}s")

    for marker in FATAL_PATTERNS:
        if marker in output:
            errors.append(f"fatal kernel marker found in serial output: {marker!r}")

    matches = list(SUMMARY_RE.finditer(output))
    summary = None
    if not matches:
        errors.append("missing TEST_SUMMARY line in serial output")
    else:
        m = matches[-1]
        s_arch, s_suite = m.group(1), m.group(2)
        passed, failed, total = int(m.group(3)), int(m.group(4)), int(m.group(5))
        summary = (s_arch, s_suite, passed, failed, total)
        if s_arch != args.arch:
            errors.append(f"TEST_SUMMARY arch mismatch: got {s_arch}, expected {args.arch}")
        if args.suite and s_suite != args.suite:
            errors.append(f"TEST_SUMMARY suite mismatch: got {s_suite}, expected {args.suite}")
        if passed + failed != total:
            errors.append(f"TEST_SUMMARY arithmetic mismatch: {passed} + {failed} != {total}")
        if total < args.min_total:
            errors.append(f"TEST_SUMMARY total={total} < min_total={args.min_total}")
        if failed > args.max_failed:
            errors.append(f"TEST_SUMMARY failed={failed} > max_failed={args.max_failed}")
        if args.arch == "riscv64" and args.max_failed == 0 and rc != 0 and not timed_out:
            errors.append(f"RISC-V QEMU exited with non-zero code {rc}")
        if rc < 0 and not timed_out:
            errors.append(f"QEMU terminated by signal {-rc}")

    if args.verbose or errors:
        lines = output.splitlines()
        if not args.verbose and len(lines) > 80:
            print(f"--- serial tail (last 80 of {len(lines)} lines) ---")
            print("\n".join(lines[-80:]))
        else:
            print(output, end="" if output.endswith("\n") else "\n")

    if errors:
        print(
            f"[FAIL] arch={args.arch} suite={args.suite or 'any'} elapsed={elapsed:.2f}s qemu_rc={rc}",
            file=sys.stderr,
        )
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    assert summary is not None
    s_arch, s_suite, passed, failed, total = summary
    print(
        f"[PASS] arch={s_arch} suite={s_suite} passed={passed} failed={failed} "
        f"total={total} elapsed={elapsed:.2f}s qemu_rc={rc}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
