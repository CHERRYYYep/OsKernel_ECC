/* Shared freestanding dual-architecture (RISC-V 64 / LoongArch64) Linux ABI
 * runtime header for OsKernel_ECC standalone demo programs.
 */

#ifndef OSKERNEL_DEMO_OSLIB_H
#define OSKERNEL_DEMO_OSLIB_H

#include <stddef.h>
#include <stdint.h>

#if defined(__riscv)
#define OS_ARCH_NAME "riscv64"
static inline long os_sys6(long n, long a0, long a1, long a2, long a3, long a4, long a5) {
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
#define OS_ARCH_NAME "loongarch64"
static inline long os_sys6(long n, long a0, long a1, long a2, long a3, long a4, long a5) {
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
#error "Unsupported target architecture (expected riscv64 or loongarch64)"
#endif

static inline long os_sys0(long n) { return os_sys6(n, 0, 0, 0, 0, 0, 0); }
static inline long os_sys1(long n, long a0) { return os_sys6(n, a0, 0, 0, 0, 0, 0); }
static inline long os_sys2(long n, long a0, long a1) { return os_sys6(n, a0, a1, 0, 0, 0, 0); }
static inline long os_sys3(long n, long a0, long a1, long a2) { return os_sys6(n, a0, a1, a2, 0, 0, 0); }
static inline long os_sys4(long n, long a0, long a1, long a2, long a3) { return os_sys6(n, a0, a1, a2, a3, 0, 0); }

/* Linux generic syscall numbers shared by RISC-V 64 and LoongArch64. */
enum {
    OS_SYS_GETCWD = 17,
    OS_SYS_IOCTL = 29,
    OS_SYS_CHDIR = 49,
    OS_SYS_OPENAT = 56,
    OS_SYS_CLOSE = 57,
    OS_SYS_PIPE2 = 59,
    OS_SYS_GETDENTS64 = 61,
    OS_SYS_LSEEK = 62,
    OS_SYS_READ = 63,
    OS_SYS_WRITE = 64,
    OS_SYS_PPOLL = 73,
    OS_SYS_READLINKAT = 78,
    OS_SYS_FSYNC = 82,
    OS_SYS_EXIT_GROUP = 94,
    OS_SYS_CLOCK_GETTIME = 113,
    OS_SYS_SCHED_YIELD = 124,
    OS_SYS_UNAME = 160,
    OS_SYS_GETPID = 172,
    OS_SYS_MUNMAP = 215,
    OS_SYS_CLONE = 220,
    OS_SYS_EXECVE = 221,
    OS_SYS_MMAP = 222,
    OS_SYS_WAIT4 = 260,
};

#define OS_AT_FDCWD (-100)
#define OS_O_RDONLY 0
#define OS_O_WRONLY 1
#define OS_O_RDWR 2
#define OS_O_NONBLOCK 0x800
#define OS_O_DIRECTORY 0x10000

#define OS_PROT_READ 0x1
#define OS_PROT_WRITE 0x2
#define OS_MAP_SHARED 0x01
#define OS_MAP_PRIVATE 0x02
#define OS_MAP_ANONYMOUS 0x20

#define OS_TCGETS 0x5401
#define OS_TCSETS 0x5402
#define OS_TCSETSF 0x5404
#define OS_TIOCGWINSZ 0x5413

#define OS_FBIOGET_VSCREENINFO 0x4600
#define OS_FBIOPUT_VSCREENINFO 0x4601
#define OS_FBIOGET_FSCREENINFO 0x4602
#define OS_FBIOPAN_DISPLAY 0x4606

#define OS_ICRNL 0x0100u
#define OS_ISIG 0x0001u
#define OS_ICANON 0x0002u
#define OS_ECHO 0x0008u

#define OS_POLLIN 0x0001
#define OS_POLLOUT 0x0004
#define OS_POLLHUP 0x0010

#define OS_DT_DIR 4
#define OS_DT_REG 8
#define OS_DT_LNK 10

struct os_termios {
    uint32_t c_iflag;
    uint32_t c_oflag;
    uint32_t c_cflag;
    uint32_t c_lflag;
    uint8_t c_line;
    uint8_t c_cc[19];
};

struct os_winsize {
    uint16_t ws_row;
    uint16_t ws_col;
    uint16_t ws_xpixel;
    uint16_t ws_ypixel;
};

struct os_pollfd {
    int32_t fd;
    int16_t events;
    int16_t revents;
};

struct os_timespec {
    long tv_sec;
    long tv_nsec;
};

struct os_utsname {
    char sysname[65];
    char nodename[65];
    char release[65];
    char version[65];
    char machine[65];
    char domainname[65];
};

struct os_dirent64 {
    uint64_t d_ino;
    int64_t d_off;
    uint16_t d_reclen;
    uint8_t d_type;
    char d_name[];
};

struct os_fb_bitfield {
    uint32_t offset;
    uint32_t length;
    uint32_t msb_right;
};

struct os_fb_fix_screeninfo {
    char id[16];
    unsigned long smem_start;
    uint32_t smem_len;
    uint32_t type;
    uint32_t type_aux;
    uint32_t visual;
    uint16_t xpanstep;
    uint16_t ypanstep;
    uint16_t ywrapstep;
    uint32_t line_length;
    unsigned long mmio_start;
    uint32_t mmio_len;
    uint32_t accel;
    uint16_t capabilities;
    uint16_t reserved[2];
};

struct os_fb_var_screeninfo {
    uint32_t xres;
    uint32_t yres;
    uint32_t xres_virtual;
    uint32_t yres_virtual;
    uint32_t xoffset;
    uint32_t yoffset;
    uint32_t bits_per_pixel;
    uint32_t grayscale;
    struct os_fb_bitfield red;
    struct os_fb_bitfield green;
    struct os_fb_bitfield blue;
    struct os_fb_bitfield transp;
    uint32_t nonstd;
    uint32_t activate;
    uint32_t height;
    uint32_t width;
    uint32_t accel_flags;
    uint32_t pixclock;
    uint32_t left_margin;
    uint32_t right_margin;
    uint32_t upper_margin;
    uint32_t lower_margin;
    uint32_t hsync_len;
    uint32_t vsync_len;
    uint32_t sync;
    uint32_t vmode;
    uint32_t rotate;
    uint32_t colorspace;
    uint32_t reserved[4];
};

/* Freestanding memory/string primitives (required by clang/gcc -nostdlib). */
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

static inline size_t os_strlen(const char *s) {
    size_t n = 0;
    while (s[n]) n++;
    return n;
}

static inline int os_strcmp(const char *a, const char *b) {
    while (*a && *a == *b) {
        a++;
        b++;
    }
    return (unsigned char)*a - (unsigned char)*b;
}

static inline int os_strncmp(const char *a, const char *b, size_t n) {
    for (size_t i = 0; i < n; i++) {
        if (a[i] != b[i] || a[i] == 0) {
            return (unsigned char)a[i] - (unsigned char)b[i];
        }
    }
    return 0;
}

static inline void os_strcpy(char *dst, const char *src) {
    while ((*dst++ = *src++) != 0) {}
}

static inline const char *os_strchr(const char *s, char ch) {
    while (*s) {
        if (*s == ch) return s;
        s++;
    }
    return 0;
}

/* Thin syscall wrappers. */
static inline long os_read(int fd, void *buf, size_t len) {
    return os_sys3(OS_SYS_READ, fd, (long)buf, (long)len);
}
static inline long os_write(int fd, const void *buf, size_t len) {
    return os_sys3(OS_SYS_WRITE, fd, (long)buf, (long)len);
}
static inline long os_openat(int dirfd, const char *path, int flags, int mode) {
    return os_sys4(OS_SYS_OPENAT, dirfd, (long)path, flags, mode);
}
static inline long os_close(int fd) {
    return os_sys1(OS_SYS_CLOSE, fd);
}
static inline long os_lseek(int fd, long offset, int whence) {
    return os_sys3(OS_SYS_LSEEK, fd, offset, whence);
}
static inline long os_fsync(int fd) {
    return os_sys1(OS_SYS_FSYNC, fd);
}
static inline long os_mmap(void *addr, size_t len, int prot, int flags, int fd, long off) {
    return os_sys6(OS_SYS_MMAP, (long)addr, (long)len, prot, flags, fd, off);
}
static inline long os_munmap(void *addr, size_t len) {
    return os_sys2(OS_SYS_MUNMAP, (long)addr, (long)len);
}
static inline long os_getdents64(int fd, void *buf, size_t len) {
    return os_sys3(OS_SYS_GETDENTS64, fd, (long)buf, (long)len);
}
static inline long os_getcwd(char *buf, size_t len) {
    return os_sys2(OS_SYS_GETCWD, (long)buf, (long)len);
}
static inline long os_chdir(const char *path) {
    return os_sys1(OS_SYS_CHDIR, (long)path);
}
static inline long os_ioctl(int fd, unsigned long req, void *arg) {
    return os_sys3(OS_SYS_IOCTL, fd, (long)req, (long)arg);
}
static inline long os_ppoll(struct os_pollfd *fds, size_t nfds, const struct os_timespec *ts) {
    return os_sys6(OS_SYS_PPOLL, (long)fds, (long)nfds, (long)ts, 0, 8, 0);
}
static inline long os_uname(struct os_utsname *u) {
    return os_sys1(OS_SYS_UNAME, (long)u);
}
static inline long os_clock_gettime(int clk, struct os_timespec *ts) {
    return os_sys2(OS_SYS_CLOCK_GETTIME, clk, (long)ts);
}
static inline long os_fork(void) {
    return os_sys4(OS_SYS_CLONE, 17 /* SIGCHLD */, 0, 0, 0);
}
static inline long os_execve(const char *path, char *const argv[], char *const envp[]) {
    return os_sys3(OS_SYS_EXECVE, (long)path, (long)argv, (long)envp);
}
static inline long os_wait4(long pid, int *status, int options) {
    return os_sys4(OS_SYS_WAIT4, pid, (long)status, options, 0);
}
static inline void os_exit(int code) {
    os_sys1(OS_SYS_EXIT_GROUP, code);
    while (1) {}
}

/* Console output helpers. */
static inline void os_puts(const char *s) {
    os_write(1, s, os_strlen(s));
}
static inline void os_putc(char c) {
    os_write(1, &c, 1);
}
static inline void os_put_int(long v) {
    char buf[32];
    int i = 0;
    if (v < 0) {
        os_putc('-');
        v = -v;
    }
    if (v == 0) {
        os_putc('0');
        return;
    }
    while (v > 0) {
        buf[i++] = (char)('0' + (v % 10));
        v /= 10;
    }
    while (i > 0) os_putc(buf[--i]);
}

/* Raw TTY helpers using standard Linux TCGETS / TCSETS. */
static inline int os_tty_enter_raw(struct os_termios *saved) {
    if (os_ioctl(0, OS_TCGETS, saved) != 0) {
        return -1;
    }
    struct os_termios raw = *saved;
    raw.c_iflag &= ~OS_ICRNL;
    raw.c_lflag &= ~(OS_ICANON | OS_ECHO | OS_ISIG);
    raw.c_cc[5] = 0; /* VTIME */
    raw.c_cc[6] = 1; /* VMIN */
    return (int)os_ioctl(0, OS_TCSETS, &raw);
}

static inline void os_tty_restore(const struct os_termios *saved) {
    os_ioctl(0, OS_TCSETS, (void *)saved);
}

#endif /* OSKERNEL_DEMO_OSLIB_H */
