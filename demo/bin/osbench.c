/* /bin/osbench - Live kernel microbenchmark suite for OsKernel_ECC.
 *
 * Benchmarks four core kernel paths using pure Linux syscalls:
 *   1. getpid() x 50,000                (higher-half zero-satp/PGDL-switch path)
 *   2. 4 MiB dirty-heap fork COW x 20   (dual-arch Copy-on-Write fast/slow path)
 *   3. pipe2 64 KiB IPC throughput      (pipe ring buffer + scheduler handoff)
 *   4. lazy mmap 256 pages (1 MiB)      (demand paging fault + munmap)
 */

#include "include/oslib.h"

static long now_us(void) {
    struct os_timespec ts = {0, 0};
    os_clock_gettime(1 /* CLOCK_MONOTONIC */, &ts);
    return ts.tv_sec * 1000000L + ts.tv_nsec / 1000L;
}

static void put_ms2(long us) {
    long ms = us / 1000;
    long frac = (us % 1000) / 10;
    os_put_int(ms);
    os_putc('.');
    if (frac < 10) os_putc('0');
    os_put_int(frac);
    os_puts(" ms");
}

static void bench_getpid(void) {
    const long iters = 50000;
    long t0 = now_us();
    for (long i = 0; i < iters; i++) {
        os_sys0(OS_SYS_GETPID);
    }
    long dt = now_us() - t0;
    if (dt <= 0) dt = 1;
    long ns_per_call = (dt * 1000) / iters;

    os_puts("  [1/4] getpid x 50,000            : ");
    put_ms2(dt);
    os_puts("  (");
    os_put_int(ns_per_call);
    os_puts(" ns/call)\n");
}

static void bench_fork_cow(void) {
    const long sz = 4 * 1024 * 1024; /* 4 MiB = 1024 pages */
    const int rounds = 20;
    long addr = os_sys6(OS_SYS_MMAP, 0, sz, 3 /* PROT_READ|PROT_WRITE */,
                        0x22 /* MAP_PRIVATE|MAP_ANONYMOUS */, -1, 0);
    if (addr <= 0) {
        os_puts("  [2/4] fork COW 4 MiB             : mmap failed\n");
        return;
    }
    volatile uint8_t *p = (volatile uint8_t *)addr;
    for (long off = 0; off < sz; off += 4096) {
        p[off] = (uint8_t)(off >> 12);
    }

    long t0 = now_us();
    for (int i = 0; i < rounds; i++) {
        long pid = os_fork();
        if (pid == 0) {
            p[0] = (uint8_t)(0xa0 + i);
            os_exit(0);
        }
        if (pid > 0) {
            int status = 0;
            os_wait4(pid, &status, 0);
        }
    }
    long dt = now_us() - t0;
    if (dt <= 0) dt = 1;
    int cow_ok = (p[0] == 0);
    os_sys2(OS_SYS_MUNMAP, addr, sz);

    os_puts("  [2/4] fork COW (4 MiB) x 20      : ");
    if (!cow_ok) {
        os_puts("COW ISOLATION FAIL\n");
        os_exit(1);
    }
    put_ms2(dt);
    os_puts("  (");
    os_put_int(dt / rounds);
    os_puts(" us/fork)\n");
}

static void bench_pipe_throughput(void) {
    const long total_bytes = 64 * 1024;
    const long chunk = 256;
    int fds[2] = {-1, -1};
    if (os_sys2(OS_SYS_PIPE2, (long)fds, 0) != 0) {
        os_puts("  [3/4] pipe2 64 KiB IPC           : pipe2 failed\n");
        return;
    }

    long t0 = now_us();
    long pid = os_fork();
    if (pid == 0) {
        os_close(fds[0]);
        uint8_t wbuf[256];
        memset(wbuf, 0x5a, sizeof(wbuf));
        long sent = 0;
        while (sent < total_bytes) {
            long n = os_write(fds[1], wbuf, chunk);
            if (n <= 0) break;
            sent += n;
        }
        os_close(fds[1]);
        os_exit(0);
    }
    os_close(fds[1]);
    uint8_t rbuf[256];
    long recvd = 0;
    while (recvd < total_bytes) {
        long n = os_read(fds[0], rbuf, chunk);
        if (n <= 0) break;
        recvd += n;
    }
    os_close(fds[0]);
    if (pid > 0) {
        int status = 0;
        os_wait4(pid, &status, 0);
    }
    long dt = now_us() - t0;
    if (dt <= 0) dt = 1;
    if (recvd != total_bytes) {
        os_puts("  [3/4] pipe2 64 KiB IPC           : SHORT READ\n");
        os_exit(1);
    }
    /* KiB/s = (recvd * 1000000 / 1024) / dt; MB/s * 10 = (recvd * 10) / dt */
    long mb10 = (recvd * 10) / dt;

    os_puts("  [3/4] pipe2 64 KiB IPC           : ");
    put_ms2(dt);
    os_puts("  (");
    os_put_int(mb10 / 10);
    os_putc('.');
    os_put_int(mb10 % 10);
    os_puts(" MB/s)\n");
}

static void bench_lazy_mmap(void) {
    const long pages = 256;
    const long sz = pages * 4096;
    long t0 = now_us();
    long addr = os_sys6(OS_SYS_MMAP, 0, sz, 3, 0x22, -1, 0);
    if (addr <= 0) {
        os_puts("  [4/4] lazy mmap 256 pages        : mmap failed\n");
        return;
    }
    volatile uint8_t *p = (volatile uint8_t *)addr;
    for (long i = 0; i < pages; i++) {
        p[i * 4096] = (uint8_t)i;
    }
    os_sys2(OS_SYS_MUNMAP, addr, sz);
    long dt = now_us() - t0;
    if (dt <= 0) dt = 1;

    os_puts("  [4/4] lazy mmap fault x 256 pg   : ");
    put_ms2(dt);
    os_puts("  (");
    os_put_int((dt * 1000) / pages);
    os_puts(" ns/page)\n");
}

void _start(void) {
    os_puts("\x1b[1;33m--- OsKernel_ECC Microbenchmark (" OS_ARCH_NAME ") ---\x1b[0m\n");
    bench_getpid();
    bench_fork_cow();
    bench_pipe_throughput();
    bench_lazy_mmap();
    os_exit(0);
}
