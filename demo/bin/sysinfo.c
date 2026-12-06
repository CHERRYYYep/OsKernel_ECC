/* /bin/sysinfo - Live kernel and process status card for OsKernel_ECC.
 *
 * Uses only standard Linux syscalls: uname, getpid, readlinkat(/proc/self/exe),
 * clock_gettime, ioctl(TIOCGWINSZ), and openat/read(/proc/meminfo, /proc/self/stat).
 */

#include "include/oslib.h"

static void put_pad3(long v) {
    if (v < 100) os_putc('0');
    if (v < 10) os_putc('0');
    os_put_int(v);
}

static void print_proc_file_indented(const char *path, int max_lines) {
    long fd = os_openat(OS_AT_FDCWD, path, OS_O_RDONLY, 0);
    if (fd < 0) {
        os_puts("    (unavailable)\n");
        return;
    }
    char buf[512];
    long n = os_read((int)fd, buf, sizeof(buf) - 1);
    os_close((int)fd);
    if (n <= 0) {
        os_puts("    (empty)\n");
        return;
    }
    buf[n] = 0;
    int lines = 0;
    int at_bol = 1;
    for (long i = 0; i < n; i++) {
        if (at_bol) {
            if (lines >= max_lines) break;
            os_puts("    ");
            at_bol = 0;
        }
        os_putc(buf[i]);
        if (buf[i] == '\n') {
            lines++;
            at_bol = 1;
        }
    }
    if (!at_bol) os_putc('\n');
}

void _start(void) {
    struct os_utsname u;
    memset(&u, 0, sizeof(u));
    os_uname(&u);

    struct os_timespec ts = {0, 0};
    os_clock_gettime(1 /* CLOCK_MONOTONIC */, &ts);

    struct os_winsize ws = {0, 0, 0, 0};
    long ws_rc = os_ioctl(0, OS_TIOCGWINSZ, &ws);

    char exe[128];
    memset(exe, 0, sizeof(exe));
    long exe_n = os_sys4(OS_SYS_READLINKAT, OS_AT_FDCWD, (long)"/proc/self/exe",
                         (long)exe, sizeof(exe) - 1);
    if (exe_n > 0) exe[exe_n] = 0;

    long pid = os_sys0(OS_SYS_GETPID);

    os_puts("\x1b[1;36m--- OsKernel_ECC System Info ---\x1b[0m\n");
    os_puts("  OS / Release : ");
    os_puts(u.sysname);
    os_putc(' ');
    os_puts(u.release);
    os_puts(" (");
    os_puts(u.nodename);
    os_puts(")\n");

    os_puts("  Architecture : ");
    os_puts(u.machine[0] ? u.machine : OS_ARCH_NAME);
    os_puts(" (higher-half kernel, strict rootfs)\n");

    os_puts("  Process      : pid=");
    os_put_int(pid);
    os_puts("  exe=");
    os_puts(exe_n > 0 ? exe : "(unknown)");
    os_puts("\n");

    os_puts("  Uptime       : ");
    os_put_int(ts.tv_sec);
    os_putc('.');
    put_pad3(ts.tv_nsec / 1000000);
    os_puts(" s\n");

    os_puts("  Terminal     : ");
    if (ws_rc == 0) {
        os_put_int(ws.ws_col);
        os_putc('x');
        os_put_int(ws.ws_row);
    } else {
        os_puts("(not a tty)");
    }
    os_puts("\n");

    os_puts("  /proc/meminfo:\n");
    print_proc_file_indented("/proc/meminfo", 3);

    os_puts("  /proc/self/stat:\n");
    print_proc_file_indented("/proc/self/stat", 1);

    os_exit(0);
}
