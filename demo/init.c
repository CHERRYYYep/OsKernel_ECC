/* Interactive standalone Demo Shell (/sbin/init) for OsKernel_ECC.
 *
 * Runs directly under OSKERNEL_STRICT_ROOTFS=1 on a ~4 MiB standard Linux ext4
 * rootfs without BusyBox or libc. Uses standard Linux TCGETS/TCSETS raw mode
 * for responsive line editing and fork/execve/wait4 to launch /bin tools.
 */

#include "include/oslib.h"

#define LINE_MAX 256
#define ARGV_MAX 16

static void print_banner(void) {
    struct os_utsname u;
    memset(&u, 0, sizeof(u));
    os_uname(&u);
    os_puts("\x1b[1;36m");
    os_puts("========================================================\n");
    os_puts("   OsKernel_ECC Standalone Demo Shell (Strict Rootfs)\n");
    os_puts("========================================================\n");
    os_puts("\x1b[0m");
    os_puts("  Arch   : ");
    os_puts(u.machine[0] ? u.machine : OS_ARCH_NAME);
    os_puts("   Kernel : ");
    os_puts(u.sysname[0] ? u.sysname : "OsKernel_ECC");
    os_puts(" ");
    os_puts(u.release[0] ? u.release : "5.10.0");
    os_puts("\n");
    os_puts("  Type \x1b[1;33mhelp\x1b[0m for commands, \x1b[1;33mexit\x1b[0m to power off.\n\n");
}

static void list_dir_entries(const char *path, int compact) {
    long fd = os_openat(OS_AT_FDCWD, path, OS_O_RDONLY | OS_O_DIRECTORY, 0);
    if (fd < 0) {
        os_puts("ls: cannot open '");
        os_puts(path);
        os_puts("'\n");
        return;
    }
    uint8_t buf[2048];
    int count = 0;
    for (;;) {
        long n = os_getdents64((int)fd, buf, sizeof(buf));
        if (n <= 0) break;
        long pos = 0;
        while (pos < n) {
            struct os_dirent64 *d = (struct os_dirent64 *)(buf + pos);
            if (d->d_reclen == 0) break;
            const char *name = d->d_name;
            if (!(compact && (os_strcmp(name, ".") == 0 || os_strcmp(name, "..") == 0))) {
                if (compact) {
                    if (count > 0) os_puts("  ");
                    os_puts("\x1b[1;32m");
                    os_puts(name);
                    os_puts("\x1b[0m");
                } else {
                    if (d->d_type == OS_DT_DIR) {
                        os_puts("\x1b[1;36m");
                        os_puts(name);
                        os_puts("/\x1b[0m\n");
                    } else if (d->d_type == OS_DT_LNK) {
                        os_puts("\x1b[1;35m");
                        os_puts(name);
                        os_puts("@\x1b[0m\n");
                    } else {
                        os_puts(name);
                        os_puts("\n");
                    }
                }
                count++;
            }
            pos += d->d_reclen;
        }
    }
    os_close((int)fd);
    if (compact) {
        if (count == 0) os_puts("(none yet)");
        os_puts("\n");
    }
}

static void cmd_help(void) {
    os_puts("\x1b[1mBuilt-in commands:\x1b[0m\n");
    os_puts("  help          Show this help message\n");
    os_puts("  ls [dir]      List directory entries\n");
    os_puts("  cat <file>    Print file contents (supports /etc/*, /proc/*)\n");
    os_puts("  cd [dir]      Change current working directory\n");
    os_puts("  pwd           Print current working directory\n");
    os_puts("  clear         Clear terminal screen\n");
    os_puts("  exit          Shut down cleanly\n");
    os_puts("\x1b[1mPrograms in /bin:\x1b[0m\n  ");
    list_dir_entries("/bin", 1);
}

static void cmd_cat(int argc, char **argv) {
    if (argc < 2) {
        os_puts("usage: cat <file> [file...]\n");
        return;
    }
    char buf[512];
    for (int i = 1; i < argc; i++) {
        long fd = os_openat(OS_AT_FDCWD, argv[i], OS_O_RDONLY, 0);
        if (fd < 0) {
            os_puts("cat: cannot open '");
            os_puts(argv[i]);
            os_puts("'\n");
            continue;
        }
        for (;;) {
            long n = os_read((int)fd, buf, sizeof(buf));
            if (n <= 0) break;
            os_write(1, buf, (size_t)n);
        }
        os_close((int)fd);
    }
}

static void cmd_pwd(void) {
    char cwd[256];
    memset(cwd, 0, sizeof(cwd));
    if (os_getcwd(cwd, sizeof(cwd)) >= 0) {
        os_puts(cwd);
        os_puts("\n");
    } else {
        os_puts("/\n");
    }
}

static void cmd_cd(int argc, char **argv) {
    const char *target = (argc >= 2) ? argv[1] : "/";
    if (os_chdir(target) != 0) {
        os_puts("cd: cannot enter '");
        os_puts(target);
        os_puts("'\n");
    }
}

static void run_external(int argc, char **argv) {
    char fullpath[256];
    if (os_strchr(argv[0], '/') != 0) {
        os_strcpy(fullpath, argv[0]);
    } else {
        size_t n = os_strlen(argv[0]);
        if (n + 6 >= sizeof(fullpath)) {
            os_puts("sh: command too long\n");
            return;
        }
        memcpy(fullpath, "/bin/", 5);
        memcpy(fullpath + 5, argv[0], n + 1);
    }

    long pid = os_fork();
    if (pid < 0) {
        os_puts("sh: fork failed\n");
        return;
    }
    if (pid == 0) {
        char *envp[2] = {"PATH=/bin:/sbin", 0};
        argv[argc] = 0;
        long rc = os_execve(fullpath, argv, envp);
        os_puts("sh: ");
        os_puts(argv[0]);
        if (rc == -2) {
            os_puts(": command not found\n");
        } else {
            os_puts(": exec failed (errno=");
            os_put_int(rc);
            os_puts(")\n");
        }
        os_exit(127);
    }
    int status = 0;
    os_wait4(pid, &status, 0);
    int code = (status >> 8) & 0xff;
    if (code != 0 && code != 127) {
        os_puts("[exit ");
        os_put_int(code);
        os_puts("]\n");
    }
}

static int read_line_interactive(char *buf, size_t cap) {
    struct os_termios saved;
    int raw_ok = (os_tty_enter_raw(&saved) == 0);
    size_t len = 0;

    for (;;) {
        uint8_t ch = 0;
        long n = os_read(0, &ch, 1);
        if (n <= 0) {
            if (raw_ok) os_tty_restore(&saved);
            return -1;
        }
        if (ch == '\r' || ch == '\n') {
            os_puts("\n");
            buf[len] = 0;
            if (raw_ok) os_tty_restore(&saved);
            return (int)len;
        }
        if (ch == 0x04 /* Ctrl-D */ && len == 0) {
            os_puts("\n");
            if (raw_ok) os_tty_restore(&saved);
            return -1;
        }
        if (ch == 0x03 /* Ctrl-C */) {
            os_puts("^C\n");
            buf[0] = 0;
            if (raw_ok) os_tty_restore(&saved);
            return 0;
        }
        if (ch == 0x0c /* Ctrl-L */) {
            os_puts("\x1b[2J\x1b[H");
            buf[0] = 0;
            if (raw_ok) os_tty_restore(&saved);
            return 0;
        }
        if (ch == 0x7f || ch == 0x08 /* Backspace */) {
            if (len > 0) {
                len--;
                os_puts("\b \b");
            }
            continue;
        }
        if (ch == 0x1b /* Ignore ANSI arrow escape sequences on prompt */) {
            struct os_pollfd pfd = {0, OS_POLLIN, 0};
            struct os_timespec ts = {0, 20000000};
            while (os_ppoll(&pfd, 1, &ts) > 0) {
                uint8_t drop = 0;
                if (os_read(0, &drop, 1) <= 0) break;
                if ((drop >= 'A' && drop <= 'Z') || (drop >= 'a' && drop <= 'z') || drop == '~') {
                    break;
                }
            }
            continue;
        }
        if (ch >= 0x20 && ch < 0x7f && len + 1 < cap) {
            buf[len++] = (char)ch;
            os_putc((char)ch);
        }
    }
}

static int parse_args(char *line, char **argv, int max_args) {
    int argc = 0;
    char *p = line;
    while (*p) {
        while (*p == ' ' || *p == '\t') p++;
        if (*p == 0) break;
        if (argc + 1 >= max_args) break;
        argv[argc++] = p;
        while (*p && *p != ' ' && *p != '\t') p++;
        if (*p) *p++ = 0;
    }
    argv[argc] = 0;
    return argc;
}

void _start(void) {
    print_banner();
    char line[LINE_MAX];
    char cwd[128];
    char *argv[ARGV_MAX];

    for (;;) {
        memset(cwd, 0, sizeof(cwd));
        if (os_getcwd(cwd, sizeof(cwd)) < 0 || cwd[0] == 0) {
            cwd[0] = '/';
            cwd[1] = 0;
        }
        os_puts("\x1b[1;32mos-demo\x1b[0m:\x1b[1;34m");
        os_puts(cwd);
        os_puts("\x1b[0m$ ");

        int len = read_line_interactive(line, sizeof(line));
        if (len < 0) {
            break;
        }
        int argc = parse_args(line, argv, ARGV_MAX);
        if (argc == 0) continue;

        if (os_strcmp(argv[0], "exit") == 0 || os_strcmp(argv[0], "quit") == 0 ||
            os_strcmp(argv[0], "poweroff") == 0) {
            break;
        } else if (os_strcmp(argv[0], "help") == 0) {
            cmd_help();
        } else if (os_strcmp(argv[0], "clear") == 0) {
            os_puts("\x1b[2J\x1b[H");
        } else if (os_strcmp(argv[0], "pwd") == 0) {
            cmd_pwd();
        } else if (os_strcmp(argv[0], "cd") == 0) {
            cmd_cd(argc, argv);
        } else if (os_strcmp(argv[0], "ls") == 0) {
            list_dir_entries(argc >= 2 ? argv[1] : ".", 0);
        } else if (os_strcmp(argv[0], "cat") == 0) {
            cmd_cat(argc, argv);
        } else {
            run_external(argc, argv);
        }
    }

    os_puts("Powering off OsKernel_ECC demo...\n");
    os_exit(0);
}
