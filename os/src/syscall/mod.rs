//! Implementation of syscalls
//!
//! The single entry point to all system calls, [`syscall()`], is called
//! whenever userspace wishes to perform a system call using the `ecall`
//! instruction. In this case, the processor raises an 'Environment call from
//! U-mode' exception, which is handled as one of the cases in
//! [`crate::trap::trap_handler`].
//!
//! For clarity, each single syscall is implemented as its own function, named
//! `sys_` then the name of the syscall. You can find functions like this in
//! submodules, and you should also implement syscalls this way.

/// openat syscall
pub const SYSCALL_OPENAT: usize = 56;
/// getcwd syscall
pub const SYSCALL_GETCWD: usize = 17;
/// chdir syscall
pub const SYSCALL_CHDIR: usize = 49;
/// fchdir syscall
pub const SYSCALL_FCHDIR: usize = 50;
/// fchmod syscall
pub const SYSCALL_FCHMOD: usize = 52;
/// fchmodat syscall
pub const SYSCALL_FCHMODAT: usize = 53;
/// fchownat syscall
pub const SYSCALL_FCHOWNAT: usize = 54;
/// fchown syscall
pub const SYSCALL_FCHOWN: usize = 55;
/// faccessat syscall
pub const SYSCALL_FACCESSAT: usize = 48;
/// mkdirat syscall
pub const SYSCALL_MKDIRAT: usize = 34;
/// mknodat syscall
pub const SYSCALL_MKNODAT: usize = 33;
/// close syscall
pub const SYSCALL_CLOSE: usize = 57;
/// getdents64 syscall
pub const SYSCALL_GETDENTS64: usize = 61;
/// lseek syscall
pub const SYSCALL_LSEEK: usize = 62;
/// read syscall
pub const SYSCALL_READ: usize = 63;
/// write syscall
pub const SYSCALL_WRITE: usize = 64;
/// readv syscall
pub const SYSCALL_READV: usize = 65;
/// pread64 syscall
pub const SYSCALL_PREAD64: usize = 67;
/// pwrite64 syscall
pub const SYSCALL_PWRITE64: usize = 68;
/// sendfile syscall
pub const SYSCALL_SENDFILE: usize = 71;
/// pselect6 syscall
pub const SYSCALL_PSELECT6: usize = 72;
/// ppoll syscall
pub const SYSCALL_PPOLL: usize = 73;
/// writev syscall
pub const SYSCALL_WRITEV: usize = 66;
/// readlinkat syscall
pub const SYSCALL_READLINKAT: usize = 78;
/// newfstatat syscall
pub const SYSCALL_NEWFSTATAT: usize = 79;
/// utimensat syscall
pub const SYSCALL_UTIMENSAT: usize = 88;
/// fcntl syscall
pub const SYSCALL_FCNTL: usize = 25;
/// ioctl syscall
pub const SYSCALL_IOCTL: usize = 29;
/// unlinkat syscall
pub const SYSCALL_UNLINKAT: usize = 35;
/// symlinkat syscall
pub const SYSCALL_SYMLINKAT: usize = 36;
/// linkat syscall
pub const SYSCALL_LINKAT: usize = 37;
/// renameat syscall
pub const SYSCALL_RENAMEAT: usize = 38;
/// mount syscall
pub const SYSCALL_MOUNT: usize = 40;
/// statfs syscall
pub const SYSCALL_STATFS: usize = 43;
/// fstatfs syscall
pub const SYSCALL_FSTATFS: usize = 44;
/// truncate syscall
pub const SYSCALL_TRUNCATE: usize = 45;
/// ftruncate syscall
pub const SYSCALL_FTRUNCATE: usize = 46;
/// umount2 syscall
pub const SYSCALL_UMOUNT2: usize = 39;
/// fstat syscall
pub const SYSCALL_FSTAT: usize = 80;
/// exit_group syscall
pub const SYSCALL_EXIT_GROUP: usize = 94;
/// set_tid_address syscall
pub const SYSCALL_SET_TID_ADDRESS: usize = 96;
/// unshare syscall
pub const SYSCALL_UNSHARE: usize = 97;
/// set_robust_list syscall
pub const SYSCALL_SET_ROBUST_LIST: usize = 99;
/// futex syscall
pub const SYSCALL_FUTEX: usize = 98;
/// clock_gettime syscall
pub const SYSCALL_CLOCK_GETTIME: usize = 113;
/// clock_getres syscall
pub const SYSCALL_CLOCK_GETRES: usize = 114;
/// clock_nanosleep syscall
pub const SYSCALL_CLOCK_NANOSLEEP: usize = 115;
/// setns syscall
pub const SYSCALL_SETNS: usize = 268;
/// setitimer syscall
pub const SYSCALL_SETITIMER: usize = 103;
/// syslog syscall
pub const SYSCALL_SYSLOG: usize = 116;
/// mprotect syscall
pub const SYSCALL_MPROTECT: usize = 226;
/// prlimit64 syscall
pub const SYSCALL_PRLIMIT64: usize = 261;
/// getrandom syscall
pub const SYSCALL_GETRANDOM: usize = 278;
/// membarrier syscall
pub const SYSCALL_MEMBARRIER: usize = 283;
/// exit syscall
pub const SYSCALL_EXIT: usize = 93;
/// sleep syscall
pub const SYSCALL_SLEEP: usize = 101;
/// yield syscall
pub const SYSCALL_YIELD: usize = 124;
/// kill syscall
pub const SYSCALL_KILL: usize = 129;
/// tkill syscall
pub const SYSCALL_TKILL: usize = 130;
/// tgkill syscall
pub const SYSCALL_TGKILL: usize = 131;
/// uname syscall
pub const SYSCALL_UNAME: usize = 160;
/// sigaction syscall
pub const SYSCALL_RT_SIGACTION: usize = 134;
/// sigsuspend syscall
pub const SYSCALL_RT_SIGSUSPEND: usize = 133;
/// sigprocmask syscall
pub const SYSCALL_RT_SIGPROCMASK: usize = 135;
/// sigtimedwait syscall
pub const SYSCALL_RT_SIGTIMEDWAIT: usize = 137;
/// rt_sigreturn syscall
pub const SYSCALL_RT_SIGRETURN: usize = 139;
/// gettimeofday syscall
pub const SYSCALL_GETTIMEOFDAY: usize = 169;
/// umask syscall
pub const SYSCALL_UMASK: usize = 166;
/// getpid syscall
pub const SYSCALL_GETPID: usize = 172;
/// getppid syscall
pub const SYSCALL_GETPPID: usize = 173;
/// getuid syscall
pub const SYSCALL_GETUID: usize = 174;
/// geteuid syscall
pub const SYSCALL_GETEUID: usize = 175;
/// getgid syscall
pub const SYSCALL_GETGID: usize = 176;
/// getegid syscall
pub const SYSCALL_GETEGID: usize = 177;
/// setregid syscall
pub const SYSCALL_SETREGID: usize = 143;
/// setgid syscall
pub const SYSCALL_SETGID: usize = 144;
/// setreuid syscall
pub const SYSCALL_SETREUID: usize = 145;
/// setuid syscall
pub const SYSCALL_SETUID: usize = 146;
/// setresuid syscall
pub const SYSCALL_SETRESUID: usize = 147;
/// getresuid syscall
pub const SYSCALL_GETRESUID: usize = 148;
/// setresgid syscall
pub const SYSCALL_SETRESGID: usize = 149;
/// getresgid syscall
pub const SYSCALL_GETRESGID: usize = 150;
/// sysinfo syscall
pub const SYSCALL_SYSINFO: usize = 179;
/// times syscall
pub const SYSCALL_TIMES: usize = 153;
/// setsid syscall
pub const SYSCALL_SETSID: usize = 157;
/// socket syscall
pub const SYSCALL_SOCKET: usize = 198;
/// bind syscall
pub const SYSCALL_BIND: usize = 200;
/// listen syscall
pub const SYSCALL_LISTEN: usize = 201;
/// accept syscall
pub const SYSCALL_ACCEPT: usize = 202;
/// connect syscall
pub const SYSCALL_CONNECT: usize = 203;
/// getsockname syscall
pub const SYSCALL_GETSOCKNAME: usize = 204;
/// sendto syscall
pub const SYSCALL_SENDTO: usize = 206;
/// recvfrom syscall
pub const SYSCALL_RECVFROM: usize = 207;
/// setsockopt syscall
pub const SYSCALL_SETSOCKOPT: usize = 208;
/// gettid syscall
pub const SYSCALL_GETTID: usize = 178;
/// statx syscall
pub const SYSCALL_STATX: usize = 291;
/// renameat2 syscall
pub const SYSCALL_RENAMEAT2: usize = 276;
/// fork syscall
pub const SYSCALL_FORK: usize = 220;
/// exec syscall
pub const SYSCALL_EXEC: usize = 221;
/// waitpid syscall
pub const SYSCALL_WAITPID: usize = 260;
/// set priority syscall
pub const SYSCALL_SET_PRIORITY: usize = 140;
/// setpgid syscall
pub const SYSCALL_SETPGID: usize = 154;
/// getpgid syscall
pub const SYSCALL_GETPGID: usize = 155;
/// getsid syscall
pub const SYSCALL_GETSID: usize = 156;
/// sbrk syscall
pub const SYSCALL_SBRK: usize = 214;
/// munmap syscall
pub const SYSCALL_MUNMAP: usize = 215;
/// mmap syscall
pub const SYSCALL_MMAP: usize = 222;
/// spawn syscall
pub const SYSCALL_SPAWN: usize = 400;
/*
/// mail read syscall
pub const SYSCALL_MAIL_READ: usize = 401;
/// mail write syscall
pub const SYSCALL_MAIL_WRITE: usize = 402;
*/
/// dup syscall
pub const SYSCALL_DUP: usize = 23;
/// dup3 syscall
pub const SYSCALL_DUP3: usize = 24;
/// pipe syscall
pub const SYSCALL_PIPE: usize = 59;
/// thread_create syscall
pub const SYSCALL_THREAD_CREATE: usize = 460;
/// faccessat2 syscall
pub const SYSCALL_FACCESSAT2: usize = 439;
/// waittid syscall
pub const SYSCALL_WAITTID: usize = 462;
/// mutex_create syscall
pub const SYSCALL_MUTEX_CREATE: usize = 463;
/// mutex_lock syscall
pub const SYSCALL_MUTEX_LOCK: usize = 464;
/// mutex_unlock syscall
pub const SYSCALL_MUTEX_UNLOCK: usize = 466;
/// semaphore_create syscall
pub const SYSCALL_SEMAPHORE_CREATE: usize = 467;
/// semaphore_up syscall
pub const SYSCALL_SEMAPHORE_UP: usize = 468;
/// enable deadlock detect syscall
pub const SYSCALL_ENABLE_DEADLOCK_DETECT: usize = 469;
/// semaphore_down syscall
pub const SYSCALL_SEMAPHORE_DOWN: usize = 470;
/// condvar_create syscall
pub const SYSCALL_CONDVAR_CREATE: usize = 471;
/// condvar_signal syscall
pub const SYSCALL_CONDVAR_SIGNAL: usize = 472;
/// condvar_wait syscallca
pub const SYSCALL_CONDVAR_WAIT: usize = 473;
/// list root dir entries
pub const SYSCALL_LIST_ROOT: usize = 474;

const ENOSYS: isize = -38;

mod fs;
mod process;
mod sync;
mod thread;

use fs::*;
use process::*;
use sync::*;
use thread::*;

pub use sync::wake_futex_waiters;

/// handle syscall exception with `syscall_id` and other arguments
pub fn syscall(syscall_id: usize, args: [usize; 6]) -> isize {
    let ret = match syscall_id {
        SYSCALL_DUP => sys_dup(args[0]),
        SYSCALL_DUP3 => sys_dup3_with_flags(args[0], args[1], args[2]),
        SYSCALL_FCNTL => sys_fcntl(args[0], args[1], args[2]),
        SYSCALL_IOCTL => sys_ioctl(args[0], args[1], args[2]),
        SYSCALL_GETCWD => sys_getcwd(args[0] as *mut u8, args[1]),
        SYSCALL_CHDIR => sys_chdir(args[0] as *const u8),
        SYSCALL_FCHDIR => sys_fchdir(args[0]),
        SYSCALL_FACCESSAT | SYSCALL_FACCESSAT2 => {
            sys_faccessat(args[0], args[1] as *const u8, args[2], args[3])
        }
        SYSCALL_MKNODAT => sys_mknodat(
            args[0],
            args[1] as *const u8,
            args[2] as u32,
            args[3] as u32,
        ),
        SYSCALL_MKDIRAT => sys_mkdirat(args[0], args[1] as *const u8, args[2] as u32),
        SYSCALL_SYMLINKAT => sys_symlinkat(args[0] as *const u8, args[1], args[2] as *const u8),
        SYSCALL_LINKAT => sys_linkat(args[0], args[1] as *const u8, args[2], args[3] as *const u8),
        SYSCALL_RENAMEAT => {
            sys_renameat(args[0], args[1] as *const u8, args[2], args[3] as *const u8)
        }
        SYSCALL_RENAMEAT2 => {
            sys_renameat(args[0], args[1] as *const u8, args[2], args[3] as *const u8)
        }
        SYSCALL_UNLINKAT => sys_unlinkat(args[0], args[1] as *const u8, args[2] as u32),
        SYSCALL_OPENAT => sys_openat(
            args[0],
            args[1] as *const u8,
            args[2] as u32,
            args[3] as u32,
        ),
        SYSCALL_CLOSE => sys_close(args[0]),
        SYSCALL_PIPE => sys_pipe(args[0] as *mut u32),
        SYSCALL_GETDENTS64 => sys_getdents64(args[0], args[1] as *mut u8, args[2]),
        SYSCALL_LSEEK => sys_lseek(args[0], args[1] as isize, args[2]),
        SYSCALL_READ => sys_read(args[0], args[1] as *const u8, args[2]),
        SYSCALL_WRITE => sys_write(args[0], args[1] as *const u8, args[2]),
        SYSCALL_READV => sys_readv(args[0], args[1] as *const usize, args[2]),
        SYSCALL_PREAD64 => sys_pread64(args[0], args[1] as *const u8, args[2], args[3]),
        SYSCALL_PWRITE64 => sys_pwrite64(args[0], args[1] as *const u8, args[2], args[3]),
        SYSCALL_SENDFILE => sys_sendfile(args[0], args[1], args[2], args[3]),
        SYSCALL_PSELECT6 => 0,
        SYSCALL_PPOLL => sys_ppoll(args[0] as *mut u8, args[1], args[2], args[3], args[4]),
        SYSCALL_WRITEV => sys_writev(args[0], args[1] as *const usize, args[2]),
        SYSCALL_READLINKAT => {
            sys_readlinkat(args[0], args[1] as *const u8, args[2] as *mut u8, args[3])
        }
        SYSCALL_NEWFSTATAT => sys_newfstatat(
            args[0],
            args[1] as *const u8,
            args[2] as *mut u8,
            args[3] as u32,
        ),
        SYSCALL_UTIMENSAT => sys_utimensat(args[0], args[1] as *const u8, args[2], args[3] as u32),
        SYSCALL_FSTAT => sys_fstat(args[0], args[1] as *mut u8),
        SYSCALL_MOUNT => sys_mount(
            args[0] as *const u8,
            args[1] as *const u8,
            args[2] as *const u8,
            args[3],
            args[4] as *const u8,
        ),
        SYSCALL_STATFS => sys_statfs(args[0] as *const u8, args[1] as *mut u8),
        SYSCALL_FSTATFS => sys_fstatfs(args[0], args[1] as *mut u8),
        SYSCALL_TRUNCATE => sys_truncate(args[0] as *const u8, args[1]),
        SYSCALL_FTRUNCATE => sys_ftruncate(args[0], args[1]),
        SYSCALL_FCHMOD => sys_fchmod(args[0], args[1] as u32),
        SYSCALL_FCHMODAT => sys_fchmodat(args[0], args[1] as *const u8, args[2] as u32),
        SYSCALL_FCHOWNAT => sys_fchownat(
            args[0],
            args[1] as *const u8,
            args[2] as u32,
            args[3] as u32,
            args[4] as u32,
        ),
        SYSCALL_FCHOWN => sys_fchown(args[0], args[1] as u32, args[2] as u32),
        SYSCALL_UMOUNT2 => sys_umount2(args[0] as *const u8, args[1]),
        SYSCALL_EXIT | SYSCALL_EXIT_GROUP => sys_exit(args[0] as i32),
        SYSCALL_SLEEP => sys_nanosleep(args[0] as *const usize, args[1] as *mut usize),
        SYSCALL_YIELD => sys_yield(),
        SYSCALL_UNAME => sys_uname(args[0] as *mut u8),
        SYSCALL_TIMES => sys_times(args[0] as *mut usize),
        SYSCALL_SETSID => sys_setsid(),
        SYSCALL_SETPGID => sys_setpgid(args[0], args[1]),
        SYSCALL_GETPGID => sys_getpgid(args[0]),
        SYSCALL_GETSID => sys_getsid(args[0]),
        SYSCALL_UNSHARE => sys_unshare(args[0]),
        SYSCALL_SETNS => sys_setns(args[0], args[1]),
        SYSCALL_SOCKET => sys_socket(args[0], args[1], args[2]),
        SYSCALL_BIND => sys_bind(args[0], args[1], args[2]),
        SYSCALL_LISTEN => sys_listen(args[0], args[1]),
        SYSCALL_ACCEPT => sys_accept(args[0], args[1], args[2]),
        SYSCALL_CONNECT => sys_connect(args[0], args[1], args[2]),
        SYSCALL_GETSOCKNAME => sys_getsockname(args[0], args[1], args[2]),
        SYSCALL_SENDTO => sys_sendto(
            args[0],
            args[1] as *const u8,
            args[2],
            args[3],
            args[4],
            args[5],
        ),
        SYSCALL_RECVFROM => sys_recvfrom(
            args[0],
            args[1] as *mut u8,
            args[2],
            args[3],
            args[4],
            args[5],
        ),
        SYSCALL_SETSOCKOPT => sys_setsockopt(args[0], args[1], args[2], args[3], args[4]),
        SYSCALL_GETPID => sys_getpid(),
        SYSCALL_GETPPID => sys_getppid(),
        SYSCALL_GETUID => sys_getuid(),
        SYSCALL_GETEUID => sys_geteuid(),
        SYSCALL_GETGID => sys_getgid(),
        SYSCALL_GETEGID => sys_getegid(),
        SYSCALL_SETUID => sys_setuid(args[0] as u32),
        SYSCALL_SETGID => sys_setgid(args[0] as u32),
        SYSCALL_SETREUID => sys_setreuid(args[0] as u32, args[1] as u32),
        SYSCALL_SETREGID => sys_setregid(args[0] as u32, args[1] as u32),
        SYSCALL_SETRESUID => sys_setresuid(args[0] as u32, args[1] as u32, args[2] as u32),
        SYSCALL_SETRESGID => sys_setresgid(args[0] as u32, args[1] as u32, args[2] as u32),
        SYSCALL_GETRESUID => sys_getresuid(
            args[0] as *mut u32,
            args[1] as *mut u32,
            args[2] as *mut u32,
        ),
        SYSCALL_GETRESGID => sys_getresgid(
            args[0] as *mut u32,
            args[1] as *mut u32,
            args[2] as *mut u32,
        ),
        SYSCALL_GETTID => sys_gettid(),
        #[cfg(target_arch = "loongarch64")]
        SYSCALL_FORK => sys_clone(args[0], args[1], args[2], args[4], args[3]),
        #[cfg(not(target_arch = "loongarch64"))]
        SYSCALL_FORK => sys_clone(args[0], args[1], args[2], args[3], args[4]),
        SYSCALL_EXEC => sys_exec(
            args[0] as *const u8,
            args[1] as *const usize,
            args[2] as *const usize,
        ),
        SYSCALL_WAITPID => sys_waitpid(args[0] as isize, args[1] as *mut i32, args[2]),
        SYSCALL_GETTIMEOFDAY => sys_get_time(args[0] as *mut TimeVal, args[1]),
        SYSCALL_UMASK => sys_umask(args[0] as u32),
        SYSCALL_CLOCK_GETTIME => sys_clock_gettime(args[0], args[1] as *mut TimeSpec),
        SYSCALL_CLOCK_GETRES => sys_clock_getres(args[0], args[1] as *mut TimeSpec),
        SYSCALL_CLOCK_NANOSLEEP => sys_clock_nanosleep(
            args[0],
            args[1],
            args[2] as *const TimeSpec,
            args[3] as *mut TimeSpec,
        ),
        SYSCALL_SETITIMER => sys_setitimer(args[0], args[1], args[2]),
        SYSCALL_SYSLOG => sys_syslog(args[0], args[1] as *mut u8, args[2]),
        SYSCALL_SYSINFO => sys_sysinfo(args[0] as *mut SysInfo),
        SYSCALL_MMAP => sys_mmap(args[0], args[1], args[2], args[3], args[4], args[5]),
        SYSCALL_MPROTECT => sys_mprotect(args[0], args[1], args[2]),
        SYSCALL_MUNMAP => sys_munmap(args[0], args[1]),
        SYSCALL_PRLIMIT64 => sys_prlimit64(args[0], args[1], args[2], args[3]),
        SYSCALL_GETRANDOM => sys_getrandom(args[0] as *mut u8, args[1], args[2]),
        SYSCALL_MEMBARRIER => sys_membarrier(args[0] as i32, args[1] as u32),
        SYSCALL_SBRK => sys_sbrk(args[0]),
        SYSCALL_SET_PRIORITY => sys_set_priority(args[0] as isize),
        SYSCALL_SPAWN => sys_spawn(args[0] as *const u8),
        SYSCALL_THREAD_CREATE => sys_thread_create(args[0], args[1]),
        SYSCALL_WAITTID => sys_waittid(args[0]) as isize,
        SYSCALL_MUTEX_CREATE => sys_mutex_create(args[0] == 1),
        SYSCALL_MUTEX_LOCK => sys_mutex_lock(args[0]),
        SYSCALL_MUTEX_UNLOCK => sys_mutex_unlock(args[0]),
        SYSCALL_SEMAPHORE_CREATE => sys_semaphore_create(args[0]),
        SYSCALL_SEMAPHORE_UP => sys_semaphore_up(args[0]),
        SYSCALL_ENABLE_DEADLOCK_DETECT => sys_enable_deadlock_detect(args[0]),
        SYSCALL_SEMAPHORE_DOWN => sys_semaphore_down(args[0]),
        SYSCALL_CONDVAR_CREATE => sys_condvar_create(),
        SYSCALL_CONDVAR_SIGNAL => sys_condvar_signal(args[0]),
        SYSCALL_CONDVAR_WAIT => sys_condvar_wait(args[0], args[1]),
        SYSCALL_LIST_ROOT => sys_list_root(args[0] as *mut u8, args[1]),
        SYSCALL_KILL => sys_kill(args[0] as isize, args[1] as u32),
        SYSCALL_TKILL => sys_tkill(args[0], args[1] as u32),
        SYSCALL_TGKILL => sys_tgkill(args[0], args[1], args[2] as u32),
        SYSCALL_SET_TID_ADDRESS => sys_set_tid_address(args[0]),
        SYSCALL_SET_ROBUST_LIST => sys_set_robust_list(args[0], args[1]),
        SYSCALL_RT_SIGACTION => sys_rt_sigaction(args[0], args[1], args[2], args[3]),
        SYSCALL_RT_SIGSUSPEND => sys_rt_sigsuspend(args[0], args[1]),
        SYSCALL_RT_SIGPROCMASK => sys_rt_sigprocmask(args[0], args[1], args[2], args[3]),
        SYSCALL_RT_SIGTIMEDWAIT => sys_rt_sigtimedwait(args[0], args[1], args[2], args[3]),
        SYSCALL_RT_SIGRETURN => sys_rt_sigreturn(),
        SYSCALL_STATX => sys_statx(
            args[0],
            args[1] as *const u8,
            args[2] as u32,
            args[3] as u32,
            args[4] as *mut u8,
        ),
        SYSCALL_FUTEX => sys_futex(args[0], args[1], args[2], args[3], args[4], args[5]),
        _ => ENOSYS,
    };
    ret
}
