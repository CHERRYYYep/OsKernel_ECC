/* Freestanding dual-architecture /sbin/init self-test for OsKernel_ECC.
 *
 * Built into a tiny standard Linux ext4 rootfs by scripts/mk-minimal-rootfs.sh
 * and executed under OSKERNEL_STRICT_ROOTFS=1 (zero competition compat rules,
 * zero 4 GiB disk image dependency).
 */

#include <stddef.h>
#include <stdint.h>

void *memcpy(void *dst, const void *src, size_t n) {
    uint8_t *d = (uint8_t *)dst;
    const uint8_t *s = (const uint8_t *)src;
    for (size_t i = 0; i < n; i++) d[i] = s[i];
    return dst;
}

void *memset(void *dst, int c, size_t n) {
    uint8_t *d = (uint8_t *)dst;
    for (size_t i = 0; i < n; i++) d[i] = (uint8_t)c;
    return dst;
}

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
    SYS_IOCTL = 29,
    SYS_CLOSE = 57,
    SYS_PIPE2 = 59,
    SYS_READ = 63,
    SYS_WRITE = 64,
    SYS_PPOLL = 73,
    SYS_EXIT_GROUP = 94,
    SYS_CLOCK_GETTIME = 113,
    SYS_SCHED_YIELD = 124,
    SYS_GETPID = 172,
    SYS_MUNMAP = 215,
    SYS_CLONE = 220,
    SYS_EXECVE = 221,
    SYS_MMAP = 222,
    SYS_MPROTECT = 226,
    SYS_WAIT4 = 260,
};

struct kernel_termios_abi {
    uint32_t c_iflag;
    uint32_t c_oflag;
    uint32_t c_cflag;
    uint32_t c_lflag;
    uint8_t c_line;
    uint8_t c_cc[19];
};

struct winsize_abi {
    uint16_t ws_row;
    uint16_t ws_col;
    uint16_t ws_xpixel;
    uint16_t ws_ypixel;
};

struct pollfd_abi {
    int32_t fd;
    int16_t events;
    int16_t revents;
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
    record("getpid", pid == 1);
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

static void test_cow_write_isolation(void) {
    const long len = 4 * 4096;
    long addr = sys6(SYS_MMAP, 0, len, 3, 0x22, -1, 0);
    if (addr <= 0) {
        record("cow_write_isolation", 0);
        return;
    }
    volatile uint8_t *p = (volatile uint8_t *)addr;
    p[0] = 0x11;
    p[4096] = 0x22;
    p[2 * 4096] = 0x33;
    p[3 * 4096] = 0x44;

    long pid = sys4(SYS_CLONE, 17, 0, 0, 0);
    if (pid == 0) {
        p[0] = 0x91;
        p[2 * 4096] = 0x93;
        int ok = (p[0] == 0x91 && p[4096] == 0x22 && p[2 * 4096] == 0x93 && p[3 * 4096] == 0x44);
        sys1(SYS_EXIT_GROUP, ok ? 0 : 1);
    }
    if (pid < 0) {
        sys2(SYS_MUNMAP, addr, len);
        record("cow_write_isolation", 0);
        return;
    }
    int status = 0;
    long wp = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
    int parent_intact =
        (p[0] == 0x11 && p[4096] == 0x22 && p[2 * 4096] == 0x33 && p[3 * 4096] == 0x44);
    /* Child exited -> fast-path COW promotion (strong_count == 1) on parent write. */
    p[0] = 0x55;
    p[4096] = 0x66;
    int fastpath_ok = (p[0] == 0x55 && p[4096] == 0x66);
    sys2(SYS_MUNMAP, addr, len);
    record("cow_write_isolation",
           wp == pid && ((status >> 8) & 0xff) == 0 && parent_intact && fastpath_ok);
}

static void test_cow_nested_fork_3gen(void) {
    const long len = 2 * 4096;
    long addr = sys6(SYS_MMAP, 0, len, 3, 0x22, -1, 0);
    if (addr <= 0) {
        record("cow_nested_fork_3gen", 0);
        return;
    }
    volatile uint8_t *p = (volatile uint8_t *)addr;
    p[0] = 0xAA;
    p[4096] = 0xBB;

    long child = sys4(SYS_CLONE, 17, 0, 0, 0);
    if (child == 0) {
        /* Child forks grandchild WITHOUT writing p[] first (strong_count -> 3). */
        long grand = sys4(SYS_CLONE, 17, 0, 0, 0);
        if (grand == 0) {
            p[0] = 0x55;
            int g_ok = (p[0] == 0x55 && p[4096] == 0xBB);
            sys1(SYS_EXIT_GROUP, g_ok ? 0 : 1);
        }
        int gstatus = 0;
        long gw = sys4(SYS_WAIT4, grand, (long)&gstatus, 0, 0);
        int c_before = (p[0] == 0xAA && p[4096] == 0xBB);
        p[0] = 0x66;
        int c_ok = (gw == grand && ((gstatus >> 8) & 0xff) == 0 && c_before && p[0] == 0x66);
        sys1(SYS_EXIT_GROUP, c_ok ? 0 : 1);
    }
    int cstatus = 0;
    long cw = sys4(SYS_WAIT4, child, (long)&cstatus, 0, 0);
    int p_ok = (cw == child && ((cstatus >> 8) & 0xff) == 0 && p[0] == 0xAA && p[4096] == 0xBB);
    sys2(SYS_MUNMAP, addr, len);
    record("cow_nested_fork_3gen", p_ok);
}

static void test_cow_kernel_write_isolation(void) {
    const long len = 2 * 4096;
    long addr = sys6(SYS_MMAP, 0, len, 3, 0x22, -1, 0);
    if (addr <= 0) {
        record("cow_kernel_write_isolation", 0);
        return;
    }
    volatile uint8_t *p = (volatile uint8_t *)addr;
    const char *orig = "PARENT_ORIGINAL!";
    const char *repl = "CHILD_FROM_PIPE!";
    for (int i = 0; i < 16; i++) {
        p[i] = (uint8_t)orig[i];
    }
    p[4096] = 0xCD;

    int fds[2] = {-1, -1};
    if (sys2(SYS_PIPE2, (long)fds, 0) != 0 || sys3(SYS_WRITE, fds[1], (long)repl, 16) != 16) {
        sys2(SYS_MUNMAP, addr, len);
        record("cow_kernel_write_isolation", 0);
        return;
    }

    long pid = sys4(SYS_CLONE, 17, 0, 0, 0);
    if (pid == 0) {
        long rn = sys3(SYS_READ, fds[0], addr, 16);
        long clk = sys2(SYS_CLOCK_GETTIME, 1, addr + 4096);
        int match = (rn == 16 && clk == 0);
        for (int i = 0; i < 16; i++) {
            if (p[i] != (uint8_t)repl[i]) match = 0;
        }
        sys1(SYS_EXIT_GROUP, match ? 0 : 1);
    }
    int status = 0;
    long wp = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
    sys1(SYS_CLOSE, fds[0]);
    sys1(SYS_CLOSE, fds[1]);
    int intact = (p[4096] == 0xCD);
    for (int i = 0; i < 16; i++) {
        if (p[i] != (uint8_t)orig[i]) intact = 0;
    }
    sys2(SYS_MUNMAP, addr, len);
    record("cow_kernel_write_isolation", wp == pid && ((status >> 8) & 0xff) == 0 && intact);
}

static void test_cow_mprotect_isolation(void) {
    const long len = 4096;
    long addr = sys6(SYS_MMAP, 0, len, 3, 0x22, -1, 0);
    if (addr <= 0) {
        record("cow_mprotect_isolation", 0);
        return;
    }
    volatile uint8_t *p = (volatile uint8_t *)addr;
    p[0] = 0x77;

    long pid = sys4(SYS_CLONE, 17, 0, 0, 0);
    if (pid == 0) {
        long mp = sys3(SYS_MPROTECT, addr, len, 3);
        p[0] = 0x88;
        sys1(SYS_EXIT_GROUP, (mp == 0 && p[0] == 0x88) ? 0 : 1);
    }
    int status = 0;
    long wp = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
    int intact = (p[0] == 0x77);
    sys2(SYS_MUNMAP, addr, len);
    record("cow_mprotect_isolation", wp == pid && ((status >> 8) & 0xff) == 0 && intact);
}

static void test_tty_termios_winsize(void) {
    struct kernel_termios_abi orig, raw, check;
    long r1 = sys3(SYS_IOCTL, 0, 0x5401 /* TCGETS */, (long)&orig);
    int default_canon = (r1 == 0 && (orig.c_lflag & 0x0002u) != 0);

    raw = orig;
    raw.c_iflag &= ~0x0100u; /* ~ICRNL */
    raw.c_lflag &= ~(0x0002u | 0x0008u); /* ~(ICANON | ECHO) */
    raw.c_cc[5] = 0; /* VTIME */
    raw.c_cc[6] = 0; /* VMIN */
    long r2 = sys3(SYS_IOCTL, 0, 0x5402 /* TCSETS */, (long)&raw);
    long r3 = sys3(SYS_IOCTL, 0, 0x5401 /* TCGETS */, (long)&check);
    uint8_t ch = 0;
    long r_raw_empty = sys3(SYS_READ, 0, (long)&ch, 1);
    long r_restore = sys3(SYS_IOCTL, 0, 0x5402 /* TCSETS */, (long)&orig);

    struct winsize_abi ws = {0, 0, 0, 0}, ws2 = {40, 120, 0, 0}, ws_chk = {0, 0, 0, 0};
    long w1 = sys3(SYS_IOCTL, 0, 0x5413 /* TIOCGWINSZ */, (long)&ws);
    long w2 = sys3(SYS_IOCTL, 0, 0x5414 /* TIOCSWINSZ */, (long)&ws2);
    long w3 = sys3(SYS_IOCTL, 0, 0x5413 /* TIOCGWINSZ */, (long)&ws_chk);
    long w4 = sys3(SYS_IOCTL, 0, 0x5414 /* TIOCSWINSZ */, (long)&ws);

    int fds[2] = {-1, -1};
    long notty = 0;
    if (sys2(SYS_PIPE2, (long)fds, 0) == 0) {
        notty = sys3(SYS_IOCTL, fds[0], 0x5401, (long)&check);
        sys1(SYS_CLOSE, fds[0]);
        sys1(SYS_CLOSE, fds[1]);
    }

    int ok = default_canon && r2 == 0 && r3 == 0 && r_raw_empty == 0 && r_restore == 0 &&
             (check.c_lflag & 0x0002u) == 0 && check.c_cc[6] == 0 &&
             w1 == 0 && ws.ws_row == 24 && ws.ws_col == 80 &&
             w2 == 0 && w3 == 0 && ws_chk.ws_row == 40 && ws_chk.ws_col == 120 && w4 == 0 &&
             notty == -25;
    record("tty_termios_winsize", ok);
}

static void test_ppoll_pipe_timeout_ready(void) {
    int fds[2] = {-1, -1};
    if (sys2(SYS_PIPE2, (long)fds, 0x800 /* O_NONBLOCK */) != 0) {
        record("ppoll_pipe_timeout_ready", 0);
        return;
    }
    uint8_t b[4] = {0};
    long eagain = sys3(SYS_READ, fds[0], (long)b, 1);

    struct pollfd_abi pfd = {fds[0], 0x0001 /* POLLIN */, 0};
    struct timespec_abi t0 = {0, 0}, t1 = {0, 0};
    struct timespec_abi wait15 = {0, 15000000};
    sys2(SYS_CLOCK_GETTIME, 1, (long)&t0);
    long rc_timeout = sys6(SYS_PPOLL, (long)&pfd, 1, (long)&wait15, 0, 8, 0);
    sys2(SYS_CLOCK_GETTIME, 1, (long)&t1);
    long dt_us = (t1.tv_sec - t0.tv_sec) * 1000000L + (t1.tv_nsec - t0.tv_nsec) / 1000L;

    long wn = sys3(SYS_WRITE, fds[1], (long)"hi", 2);
    struct timespec_abi zero_ts = {0, 0};
    long rc_ready = sys6(SYS_PPOLL, (long)&pfd, 1, (long)&zero_ts, 0, 8, 0);
    int rev_ready = pfd.revents;
    long rn = sys3(SYS_READ, fds[0], (long)b, 2);

    sys1(SYS_CLOSE, fds[1]);
    long rc_hup = sys6(SYS_PPOLL, (long)&pfd, 1, (long)&zero_ts, 0, 8, 0);
    int rev_hup = pfd.revents;
    sys1(SYS_CLOSE, fds[0]);

    int ok = (eagain == -11) && (rc_timeout == 0) && (dt_us >= 10000) &&
             (wn == 2) && (rc_ready == 1) && (rev_ready == 0x0001) &&
             (rn == 2) && (b[0] == 'h' && b[1] == 'i') &&
             (rc_hup == 1) && ((rev_hup & 0x0010 /* POLLHUP */) != 0);
    record("ppoll_pipe_timeout_ready", ok);
}

static void test_ppoll_stdin_nonready(void) {
    struct pollfd_abi pfds[3] = {
        {0, 0x0001 /* POLLIN */, 0},
        {1, 0x0004 /* POLLOUT */, 0},
        {99, 0x0001 /* POLLIN */, 0},
    };
    struct timespec_abi zero_ts = {0, 0};
    long rc = sys6(SYS_PPOLL, (long)pfds, 3, (long)&zero_ts, 0, 8, 0);
    int ok = (rc == 2) && (pfds[0].revents == 0) && (pfds[1].revents == 0x0004) &&
             (pfds[2].revents == 0x0020 /* POLLNVAL */);
    record("ppoll_stdin_nonready", ok);
}

void _start(void) {
    test_getpid();
    test_clock_gettime();
    test_mmap_lazy_rw();
    test_pipe_io();
    test_fork_wait4();
    test_fp_context_isolation();
    test_cow_write_isolation();
    test_cow_nested_fork_3gen();
    test_cow_kernel_write_isolation();
    test_cow_mprotect_isolation();
    test_tty_termios_winsize();
    test_ppoll_pipe_timeout_ready();
    test_ppoll_stdin_nonready();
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
