/* Freestanding dual-architecture /sbin/init self-test for OsKernel_ECC.
 *
 * Built into a tiny standard Linux ext4 rootfs by scripts/mk-minimal-rootfs.sh
 * and executed under OSKERNEL_STRICT_ROOTFS=1 (zero competition compat rules,
 * zero 4 GiB disk image dependency).
 */

#include <stdint.h>

#if defined(__riscv)
#define ARCH_NAME "riscv64"
static long sys6(long n, long a0, long a1, long a2, long a3, long a4, long a5) {
    register long r0 __asm__("a0") = a0;
    register long r1 __asm__("a1") = a1;
    register long r2 __asm__("a2") = a2;
    register long r3 __asm__("a3") = a3;
    register long r4 __asm__("a4") = a4;
    register long r5 __asm__("a5") = a5;
    register long rn __asm__("a7") = n;
    __asm__ volatile("ecall"
                     : "+r"(r0)
                     : "r"(r1), "r"(r2), "r"(r3), "r"(r4), "r"(r5), "r"(rn)
                     : "memory");
    return r0;
}
#elif defined(__loongarch__)
#define ARCH_NAME "loongarch64"
static long sys6(long n, long a0, long a1, long a2, long a3, long a4, long a5) {
    register long r0 __asm__("$a0") = a0;
    register long r1 __asm__("$a1") = a1;
    register long r2 __asm__("$a2") = a2;
    register long r3 __asm__("$a3") = a3;
    register long r4 __asm__("$a4") = a4;
    register long r5 __asm__("$a5") = a5;
    register long rn __asm__("$a7") = n;
    __asm__ volatile("syscall 0"
                     : "+r"(r0)
                     : "r"(r1), "r"(r2), "r"(r3), "r"(r4), "r"(r5), "r"(rn)
                     : "memory");
    return r0;
}
#else
#error "Unsupported architecture"
#endif

static long sys1(long n, long a0) { return sys6(n, a0, 0, 0, 0, 0, 0); }
static long sys2(long n, long a0, long a1) { return sys6(n, a0, a1, 0, 0, 0, 0); }
static long sys3(long n, long a0, long a1, long a2) { return sys6(n, a0, a1, a2, 0, 0, 0); }
static long sys4(long n, long a0, long a1, long a2, long a3) { return sys6(n, a0, a1, a2, a3, 0, 0); }

enum {
    SYS_CLOSE = 57,
    SYS_PIPE2 = 59,
    SYS_READ = 63,
    SYS_WRITE = 64,
    SYS_EXIT_GROUP = 94,
    SYS_CLOCK_GETTIME = 113,
    SYS_SCHED_YIELD = 124,
    SYS_GETPID = 172,
    SYS_MUNMAP = 215,
    SYS_CLONE = 220,
    SYS_EXECVE = 221,
    SYS_MMAP = 222,
    SYS_WAIT4 = 260,
};

struct timespec_abi {
    long tv_sec;
    long tv_nsec;
};

static void puts_str(const char *s) {
    long len = 0;
    while (s[len]) {
        len++;
    }
    sys3(SYS_WRITE, 1, (long)s, len);
}

static void put_int(long v) {
    char buf[32];
    int i = 0;
    if (v < 0) {
        puts_str("-");
        v = -v;
    }
    if (v == 0) {
        puts_str("0");
        return;
    }
    while (v > 0) {
        buf[i++] = (char)('0' + (v % 10));
        v /= 10;
    }
    while (i > 0) {
        char c = buf[--i];
        sys3(SYS_WRITE, 1, (long)&c, 1);
    }
}

static int g_passed = 0;
static int g_failed = 0;

static void record(const char *name, int ok) {
    puts_str("[selftest] ");
    puts_str(name);
    if (ok) {
        g_passed++;
        puts_str(" PASS\n");
    } else {
        g_failed++;
        puts_str(" FAIL\n");
    }
}

static long do_exec(const char *path) {
    const char *argv[2] = {path, 0};
    const char *envp[1] = {0};
    return sys3(SYS_EXECVE, (long)path, (long)argv, (long)envp);
}

static void test_getpid(void) {
    long pid = sys1(SYS_GETPID, 0);
    record("getpid", pid >= 2);
}

static void test_clock_gettime(void) {
    struct timespec_abi t1 = {0, 0}, t2 = {0, 0};
    long r1 = sys2(SYS_CLOCK_GETTIME, 1, (long)&t1);
    long r2 = sys2(SYS_CLOCK_GETTIME, 1, (long)&t2);
    int monotonic = (t2.tv_sec > t1.tv_sec) ||
                    (t2.tv_sec == t1.tv_sec && t2.tv_nsec >= t1.tv_nsec);
    record("clock_gettime", r1 == 0 && r2 == 0 && monotonic);
}

static void test_mmap_lazy_rw(void) {
    const long len = 4 * 4096;
    long addr = sys6(SYS_MMAP, 0, len, 3 /* PROT_READ|PROT_WRITE */,
                     0x22 /* MAP_PRIVATE|MAP_ANONYMOUS */, -1, 0);
    if (addr <= 0) {
        record("mmap_lazy_rw", 0);
        return;
    }
    volatile uint8_t *p = (volatile uint8_t *)addr;
    int ok = 1;
    for (long off = 0; off < len; off += 4096) {
        p[off] = (uint8_t)(0xA0 + (off >> 12));
        p[off + 4095] = (uint8_t)(0x50 + (off >> 12));
    }
    for (long off = 0; off < len; off += 4096) {
        if (p[off] != (uint8_t)(0xA0 + (off >> 12)) ||
            p[off + 4095] != (uint8_t)(0x50 + (off >> 12))) {
            ok = 0;
        }
    }
    long rc = sys2(SYS_MUNMAP, addr, len);
    record("mmap_lazy_rw", ok && rc == 0);
}

static void test_pipe_io(void) {
    int fds[2] = {-1, -1};
    if (sys2(SYS_PIPE2, (long)fds, 0) != 0) {
        record("pipe_io", 0);
        return;
    }
    const char msg[8] = "oskern!";
    char buf[8] = {0};
    long wn = sys3(SYS_WRITE, fds[1], (long)msg, 7);
    long rn = sys3(SYS_READ, fds[0], (long)buf, 7);
    sys1(SYS_CLOSE, fds[0]);
    sys1(SYS_CLOSE, fds[1]);
    int match = (wn == 7 && rn == 7);
    for (int i = 0; i < 7; i++) {
        if (buf[i] != msg[i]) match = 0;
    }
    record("pipe_io", match);
}

static void test_fork_wait4(void) {
    long pid = sys4(SYS_CLONE, 17 /* SIGCHLD */, 0, 0, 0);
    if (pid == 0) {
        sys1(SYS_EXIT_GROUP, 73);
    }
    if (pid < 0) {
        record("fork_wait4", 0);
        return;
    }
    int status = 0;
    long wp = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
    record("fork_wait4", wp == pid && ((status >> 8) & 0xff) == 73);
}

static void test_fp_context_isolation(void) {
    long pid = sys4(SYS_CLONE, 17 /* SIGCHLD */, 0, 0, 0);
    if (pid == 0) {
        volatile double acc = 1.5;
        for (int i = 0; i < 200; i++) {
            acc = acc + 0.25;
            if ((i & 15) == 0) {
                sys1(SYS_SCHED_YIELD, 0);
            }
        }
        /* 1.5 + 200 * 0.25 = 51.5 -> (int)(acc * 2) == 103 */
        int code = ((int)(acc * 2.0) == 103) ? 0 : 1;
        sys1(SYS_EXIT_GROUP, code);
    }
    if (pid < 0) {
        record("fp_context_isolation", 0);
        return;
    }
    volatile double acc = 10.0;
    for (int i = 0; i < 200; i++) {
        acc = acc + 0.5;
        if ((i & 15) == 0) {
            sys1(SYS_SCHED_YIELD, 0);
        }
    }
    int status = 0;
    long wp = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
    /* 10.0 + 200 * 0.5 = 110.0 */
    int parent_ok = ((int)acc == 110);
    int child_ok = (wp == pid && ((status >> 8) & 0xff) == 0);
    record("fp_context_isolation", parent_ok && child_ok);
}

static void test_elf_reject(const char *name, const char *path, long expect) {
    long rc = do_exec(path);
    record(name, rc == expect);
}

static void test_shared_page_nmagic(void) {
    long pid = sys4(SYS_CLONE, 17 /* SIGCHLD */, 0, 0, 0);
    if (pid == 0) {
        do_exec("/bin/nmagic_ok");
        sys1(SYS_EXIT_GROUP, 99);
    }
    if (pid < 0) {
        record("elf_shared_page_nmagic", 0);
        return;
    }
    int status = 0;
    long wp = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
    record("elf_shared_page_nmagic", wp == pid && ((status >> 8) & 0xff) == 42);
}

void _start(void) {
    test_getpid();
    test_clock_gettime();
    test_mmap_lazy_rw();
    test_pipe_io();
    test_fork_wait4();
    test_fp_context_isolation();
    test_elf_reject("elf_reject_trunc", "/tmp/bad_trunc", -8);
    test_elf_reject("elf_reject_overflow", "/tmp/bad_overflow", -8);
    test_elf_reject("elf_reject_kernel_va", "/tmp/bad_kernel_va", -8);
    test_elf_reject("elf_reject_machine", "/tmp/bad_machine", -8);
    test_elf_reject("elf_reject_missing_interp", "/tmp/bad_interp", -2);
    test_shared_page_nmagic();

    int total = g_passed + g_failed;
    puts_str("TEST_SUMMARY arch=" ARCH_NAME " suite=minimal passed=");
    put_int(g_passed);
    puts_str(" failed=");
    put_int(g_failed);
    puts_str(" total=");
    put_int(total);
    puts_str("\n");
    sys1(SYS_EXIT_GROUP, g_failed == 0 ? 0 : 1);
    while (1) {
    }
}
