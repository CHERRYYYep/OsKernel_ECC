//! Built-in user workload launcher: interactive shell, single-script init,
//! and optional automated regression test runner (`OSKERNEL_RUN_TESTS=1`).

use crate::arch::platform::exit_failure;
use crate::fs::{list_root_entries, open_file, reset_overlay, File, OpenFlags};
use crate::sync::UPSafeCell;
use crate::task::process::ProcessControlBlock;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use lazy_static::*;

const ENABLED_TEST_SCRIPTS: &[&str] = &[
    "basic_testcode.sh",
    "busybox_testcode.sh",
    "ltp_testcode.sh",
    "lua_testcode.sh",
    "libctest_testcode.sh",
];
const ENABLED_LTP_GROUPS: &[&str] = &["musl"];

#[derive(Clone)]
enum Action {
    Print(String),
    Exec {
        display: String,
        path: String,
        args: Vec<String>,
        cwd: String,
    },
}

struct Running {
    pid: usize,
    display: String,
    is_shell: bool,
}

struct RunnerState {
    queue: VecDeque<Action>,
    running: Option<Running>,
    suite: &'static str,
    is_test_run: bool,
    summary_emitted: bool,
    passed: usize,
    failed: usize,
}

lazy_static! {
    static ref RUNNER_STATE: UPSafeCell<RunnerState> = unsafe {
        UPSafeCell::new(RunnerState {
            queue: VecDeque::new(),
            running: None,
            suite: "none",
            is_test_run: false,
            summary_emitted: false,
            passed: 0,
            failed: 0,
        })
    };
}

#[cfg(target_arch = "riscv64")]
const TEST_ARCH_NAME: &str = "riscv64";
#[cfg(target_arch = "loongarch64")]
const TEST_ARCH_NAME: &str = "loongarch64";

fn canonicalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        String::from("/")
    } else {
        let mut out = String::new();
        for part in parts {
            out.push('/');
            out.push_str(part);
        }
        out
    }
}

fn resolve_path(cwd: &str, path: &str) -> String {
    if path.starts_with('/') {
        canonicalize_path(path)
    } else if cwd == "/" {
        canonicalize_path(&format!("/{}", path))
    } else {
        canonicalize_path(&format!("{}/{}", cwd, path))
    }
}

fn strip_quotes(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(s)
}

fn read_text_file(path: &str) -> Option<String> {
    String::from_utf8(read_regular_file(path)?).ok()
}

fn read_regular_file(path: &str) -> Option<Vec<u8>> {
    open_file(path, OpenFlags::RDONLY).map(|inode| inode.read_all())
}

fn regular_file_exists(path: &str) -> bool {
    open_file(path, OpenFlags::RDONLY).is_some()
}

fn enqueue_shell_script(queue: &mut VecDeque<Action>, script_path: &str) -> bool {
    let script_path = canonicalize_path(script_path);
    let cwd = script_path
        .rsplit_once('/')
        .map(|(parent, _)| {
            if parent.is_empty() {
                String::from("/")
            } else {
                parent.to_string()
            }
        })
        .unwrap_or_else(|| String::from("/"));
    let busybox_path = resolve_path(cwd.as_str(), "./busybox");
    let Some(_inode) = open_file(busybox_path.as_str(), OpenFlags::RDONLY) else {
        return false;
    };
    let display = script_path
        .rsplit_once('/')
        .map(|(_, name)| name.to_string())
        .unwrap_or_else(|| script_path.clone());
    queue.push_back(Action::Exec {
        display,
        path: busybox_path.clone(),
        args: vec![busybox_path, String::from("sh"), script_path],
        cwd,
    });
    true
}

fn enqueue_ltp_cases(queue: &mut VecDeque<Action>, script_path: &str) -> bool {
    let script_path = canonicalize_path(script_path);
    let Some((root, _)) = script_path.rsplit_once('/') else {
        return false;
    };
    if root.is_empty() {
        return false;
    }
    let group = root.trim_start_matches('/');
    if group != "glibc" && group != "musl" {
        return false;
    }
    if !ENABLED_LTP_GROUPS.iter().any(|enabled| *enabled == group) {
        return false;
    }
    let bin_dir = format!("{}/ltp/testcases/bin", root);
    let Some(_inode) = open_file(bin_dir.as_str(), OpenFlags::DIRECTORY) else {
        return false;
    };
    let group_name = format!("ltp-{}", group);

    queue.push_back(Action::Print(format!("[test] group start {}", group_name)));
    const LTP_CASES: &[&str] = &[
        "access01",
        "access02",
        "access03",
        "access04",
        "alarm02",
        "alarm03",
        "alarm05",
        "alarm06",
        "alarm07",
        "brk01",
        "brk02",
        "chdir01",
        "chdir04",
        "chmod01",
        "chmod03",
        "chown01",
        "close01",
        "close02",
        "dup01",
        "dup02",
        "dup03",
        "dup04",
        "dup05",
        "dup06",
        "dup07",
        "dup3_01",
        "dup3_02",
        "execve01",
        "exit01",
        "exit02",
        "exit_group01",
        "fcntl01",
        "fcntl02",
        "fcntl03",
        "fcntl04",
        "fcntl05",
        "fcntl08",
        "fcntl09",
        "fcntl10",
        "fcntl11",
        "fcntl12",
        "fcntl13",
        "fcntl14",
        "fcntl15",
        "fchdir01",
        "fchdir02",
        "fchdir03",
        "fork01",
        "fstat02",
        "getcwd01",
        "getegid01",
        "getegid02",
        "geteuid01",
        "geteuid02",
        "getgid01",
        "getgid03",
        "getpgid01",
        "getpgid02",
        "getpid01",
        "getppid01",
        "getresgid01",
        "getresgid02",
        "getresgid03",
        "getresuid01",
        "getresuid02",
        "getresuid03",
        "getsid01",
        "getsid02",
        "gettid01",
        "gettid02",
        "getuid01",
        "getuid03",
        "clock_getres01",
        "clock_gettime01",
        "clock_gettime02",
        "clock_gettime03",
        "clock_gettime04",
        "clock_nanosleep01",
        "clock_nanosleep02",
        "clock_nanosleep03",
        "clock_nanosleep04",
        "lseek01",
        "open01",
        "open02",
        "openat01",
        "pipe01",
        "read01",
        "stat01",
        "time01",
        "times01",
        "uname01",
        "unlink05",
        "wait01",
        "waitpid01",
        "write01",
    ];

    for case in LTP_CASES {
        let path = format!("{}/{}", bin_dir, case);
        let Some(_inode) = open_file(path.as_str(), OpenFlags::RDONLY) else {
            continue;
        };
        queue.push_back(Action::Exec {
            display: format!("{}/{}", group_name, case),
            path: path.clone(),
            args: vec![path.clone()],
            cwd: bin_dir.clone(),
        });
    }
    queue.push_back(Action::Print(format!("[test] group end {}", group_name)));
    true
}

fn parse_tests_list(script: &str) -> Vec<String> {
    let mut tests = Vec::new();
    let mut in_tests = false;
    for raw in script.lines() {
        let line = raw.trim();
        if line.starts_with("tests=\"") {
            in_tests = true;
            let rest = line.trim_start_matches("tests=\"").trim();
            if !rest.is_empty() && rest != "\"" {
                tests.push(rest.trim_end_matches('"').to_string());
            }
            continue;
        }
        if in_tests {
            if line == "\"" {
                break;
            }
            if !line.is_empty() {
                tests.push(line.to_string());
            }
        }
    }
    tests
}

fn parse_shell_lines(script: &str) -> Vec<String> {
    let mut cmds = Vec::new();
    for raw in script.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line == "do"
            || line == "done"
            || line == "then"
            || line == "fi"
            || line.starts_with("for ")
            || line.starts_with("if ")
            || line.starts_with("while ")
            || line.starts_with("tests=")
            || line.contains('=')
        {
            continue;
        }
        cmds.push(line.to_string());
    }
    cmds
}

fn should_skip_libctest_cmd(script_path: &str, cmd: &str) -> bool {
    (script_path.ends_with("/libctest_testcode.sh") || script_path == "/libctest_testcode.sh")
        && cmd.split_whitespace().any(|token| token.contains("pthread"))
}

fn should_skip_thread_test_args(args: &[String]) -> bool {
    args.iter().any(|arg| arg.contains("pthread"))
}

fn expand_script(queue: &mut VecDeque<Action>, script_path: &str, cwd: &mut String) {
    let Some(content) = read_text_file(script_path) else {
        println!("[test] failed to open script {}", script_path);
        return;
    };
    let mut cmds = parse_tests_list(&content);
    if cmds.is_empty() {
        cmds = parse_shell_lines(&content);
    }
    for cmd in cmds {
        if should_skip_libctest_cmd(script_path, cmd.as_str()) {
            continue;
        }
        if let Some(dir) = cmd.strip_prefix("cd ") {
            *cwd = resolve_path(cwd.as_str(), dir.trim());
            continue;
        }
        if cmd.starts_with("./busybox echo ") || cmd.starts_with("busybox echo ") {
            if let Some((_, rest)) = cmd.split_once(" echo ") {
                queue.push_back(Action::Print(strip_quotes(rest.trim()).to_string()));
            }
            continue;
        }
        let tokens: Vec<&str> = cmd.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let path = resolve_path(cwd.as_str(), tokens[0]);
        if path.ends_with(".sh") {
            expand_script(queue, path.as_str(), cwd);
            continue;
        }
        if !regular_file_exists(path.as_str()) {
            println!("[test] missing binary {}", tokens[0]);
            continue;
        }
        let display = tokens[0]
            .strip_prefix("./")
            .unwrap_or(tokens[0])
            .to_string();
        let mut args = Vec::new();
        args.push(path.clone());
        for arg in tokens.iter().skip(1) {
            args.push((*arg).to_string());
        }
        if should_skip_thread_test_args(args.as_slice()) {
            continue;
        }
        let exec_cwd = if let Some((parent, _)) = path.rsplit_once('/') {
            if parent.is_empty() {
                String::from("/")
            } else {
                parent.to_string()
            }
        } else {
            cwd.clone()
        };
        queue.push_back(Action::Exec {
            display,
            path,
            args,
            cwd: exec_cwd,
        });
    }
}

fn enqueue_lua_cases(queue: &mut VecDeque<Action>, script_path: &str) -> bool {
    let script_path = canonicalize_path(script_path);
    let Some((root, _)) = script_path.rsplit_once('/') else {
        return false;
    };
    if root.is_empty() {
        return false;
    }
    let group = root.trim_start_matches('/');
    if group != "glibc" && group != "musl" {
        return false;
    }
    let lua_path = format!("{}/lua", root);
    let Some(_inode) = open_file(lua_path.as_str(), OpenFlags::RDONLY) else {
        return false;
    };
    let group_name = format!("lua-{}", group);
    queue.push_back(Action::Print(format!("[test] group start {}", group_name)));
    const LUA_CASES: &[&str] = &[
        "date.lua",
        "file_io.lua",
        "max_min.lua",
        "random.lua",
        "remove.lua",
        "round_num.lua",
        "sin30.lua",
        "sort.lua",
        "strings.lua",
    ];
    for case in LUA_CASES {
        let case_path = format!("{}/{}", root, case);
        let Some(_inode) = open_file(case_path.as_str(), OpenFlags::RDONLY) else {
            continue;
        };
        queue.push_back(Action::Exec {
            display: format!("{}/{}", group_name, case),
            path: lua_path.clone(),
            args: vec![String::from("./lua"), (*case).to_string()],
            cwd: root.to_string(),
        });
    }
    queue.push_back(Action::Print(format!("[test] group end {}", group_name)));
    true
}

fn enqueue_script_path(queue: &mut VecDeque<Action>, script_path: &str) {
    if script_path.ends_with("/basic_testcode.sh")
        || script_path == "/basic_testcode.sh"
        || script_path.ends_with("/libctest_testcode.sh")
        || script_path == "/libctest_testcode.sh"
    {
        let mut cwd = script_path
            .rsplit_once('/')
            .map(|(parent, _)| {
                if parent.is_empty() {
                    String::from("/")
                } else {
                    parent.to_string()
                }
            })
            .unwrap_or_else(|| String::from("/"));
        expand_script(queue, script_path, &mut cwd);
        return;
    }
    if script_path.ends_with("/ltp_testcode.sh") || script_path == "/ltp_testcode.sh" {
        let _ = enqueue_ltp_cases(queue, script_path);
        return;
    }
    if script_path.ends_with("/lua_testcode.sh") || script_path == "/lua_testcode.sh" {
        let _ = enqueue_lua_cases(queue, script_path);
        return;
    }
    if enqueue_shell_script(queue, script_path) {
        return;
    }
    let mut cwd = script_path
        .rsplit_once('/')
        .map(|(parent, _)| {
            if parent.is_empty() {
                String::from("/")
            } else {
                parent.to_string()
            }
        })
        .unwrap_or_else(|| String::from("/"));
    expand_script(queue, script_path, &mut cwd);
}
fn test_script_priority(path: &str) -> usize {
    let name = path.rsplit('/').next().unwrap_or(path);
    ENABLED_TEST_SCRIPTS
        .iter()
        .position(|enabled| *enabled == name)
        .unwrap_or(ENABLED_TEST_SCRIPTS.len())
}

fn test_script_abi_priority(path: &str) -> usize {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name == "libctest_testcode.sh" {
        if path.starts_with("/musl/") {
            return 0;
        }
        if path.starts_with("/glibc/") {
            return 1;
        }
    }
    0
}

fn build_queue() -> VecDeque<Action> {
    let mut queue = VecDeque::new();
    let mut script_paths: Vec<String> = list_root_entries()
        .into_iter()
        .filter(|name| ENABLED_TEST_SCRIPTS.iter().any(|enabled| name == enabled))
        .map(|name| format!("/{}", name))
        .collect();
    for enabled in ENABLED_TEST_SCRIPTS {
        for dir in ["/glibc", "/musl"] {
            let path = format!("{}/{}", dir, enabled);
            if open_file(path.as_str(), OpenFlags::RDONLY).is_some()
                && !script_paths.iter().any(|item| item == &path)
            {
                script_paths.push(path);
            }
        }
    }
    for dir in ["/glibc", "/musl"] {
        let Some(inode) = open_file(dir, OpenFlags::DIRECTORY) else {
            continue;
        };
        if let Some(entries) = inode.list_dir() {
            for name in entries {
                if ENABLED_TEST_SCRIPTS.iter().any(|enabled| name == *enabled) {
                    script_paths.push(format!("{}/{}", dir, name));
                }
            }
        }
    }
    script_paths.sort_by(|left, right| {
        test_script_priority(left.as_str())
            .cmp(&test_script_priority(right.as_str()))
            .then_with(|| {
                test_script_abi_priority(left.as_str())
                    .cmp(&test_script_abi_priority(right.as_str()))
            })
            .then_with(|| left.cmp(right))
    });
    script_paths.dedup();
    if script_paths.is_empty() {
        return queue;
    }
    for script_path in script_paths {
        enqueue_script_path(&mut queue, script_path.as_str());
    }
    queue
}

fn spawn_next_action() -> bool {
    loop {
        let action = {
            let mut state = RUNNER_STATE.exclusive_access();
            state.queue.pop_front()
        };
        let Some(action) = action else {
            return false;
        };
        match action {
            Action::Print(line) => {
                println!("{}", line);
            }
            Action::Exec {
                display,
                path,
                args,
                cwd,
            } => {
                println!("[test] run {}", display);
                reset_overlay();
                let loaded = match super::elf_loader::load_elf_from_path(path.as_str()) {
                    Ok(loaded) => loaded,
                    Err(err) => {
                        println!("[test] load fail {} ({:?})", display, err);
                        RUNNER_STATE.exclusive_access().failed += 1;
                        continue;
                    }
                };
                let proc = match ProcessControlBlock::try_spawn_root(&loaded, args, cwd) {
                    Ok(proc) => proc,
                    Err(err) => {
                        println!("[test] spawn fail {} ({:?})", display, err);
                        RUNNER_STATE.exclusive_access().failed += 1;
                        continue;
                    }
                };
                proc.inner_exclusive_access().exe_path = path;
                let pid = proc.getpid();
                let mut state = RUNNER_STATE.exclusive_access();
                state.running = Some(Running {
                    pid,
                    display,
                    is_shell: false,
                });
                return true;
            }
        }
    }
}

fn build_smoke_queue() -> VecDeque<Action> {
    let mut queue = VecDeque::new();
    let smoke_cases: &[(&str, &str, &[&str], &str)] = &[
        ("musl/basic/exit", "/musl/basic/exit", &["exit"], "/musl/basic"),
        ("musl/basic/fork", "/musl/basic/fork", &["fork"], "/musl/basic"),
        ("musl/basic/execve", "/musl/basic/execve", &["execve"], "/musl/basic"),
        ("musl/basic/mmap", "/musl/basic/mmap", &["mmap"], "/musl/basic"),
        ("musl/basic/munmap", "/musl/basic/munmap", &["munmap"], "/musl/basic"),
        ("musl/basic/pipe", "/musl/basic/pipe", &["pipe"], "/musl/basic"),
        ("musl/basic/waitpid", "/musl/basic/waitpid", &["waitpid"], "/musl/basic"),
        (
            "musl/basic/gettimeofday",
            "/musl/basic/gettimeofday",
            &["gettimeofday"],
            "/musl/basic",
        ),
        (
            "musl/busybox-uname",
            "/musl/busybox",
            &["busybox", "sh", "-c", "uname -a && echo smoke-ok"],
            "/musl",
        ),
        (
            "musl/lua/sin30",
            "/musl/lua",
            &["./lua", "sin30.lua"],
            "/musl",
        ),
        (
            "musl/lua/sort",
            "/musl/lua",
            &["./lua", "sort.lua"],
            "/musl",
        ),
        (
            "musl/ltp/getpid01",
            "/musl/ltp/testcases/bin/getpid01",
            &["getpid01"],
            "/musl/ltp/testcases/bin",
        ),
        (
            "glibc/basic/getpid",
            "/glibc/basic/getpid",
            &["getpid"],
            "/glibc/basic",
        ),
    ];
    for (display, path, args, cwd) in smoke_cases {
        queue.push_back(Action::Exec {
            display: String::from(*display),
            path: String::from(*path),
            args: args.iter().map(|arg| String::from(*arg)).collect(),
            cwd: String::from(*cwd),
        });
    }
    queue
}

fn emit_test_summary_once() {
    let mut state = RUNNER_STATE.exclusive_access();
    if !state.is_test_run || state.summary_emitted {
        return;
    }
    state.summary_emitted = true;
    let total = state.passed + state.failed;
    println!(
        "TEST_SUMMARY arch={} suite={} passed={} failed={} total={}",
        TEST_ARCH_NAME, state.suite, state.passed, state.failed, total
    );
}

fn start_test_queue(suite: &'static str, queue: VecDeque<Action>) {
    {
        let mut state = RUNNER_STATE.exclusive_access();
        state.queue = queue;
        state.running = None;
        state.suite = suite;
        state.is_test_run = true;
        state.summary_emitted = false;
        state.passed = 0;
        state.failed = 0;
    }
    if !spawn_next_action() {
        emit_test_summary_once();
        crate::arch::log_compat_summary();
        exit_failure();
    }
}

/// Start the fast dual-architecture smoke test suite (`OSKERNEL_RUN_TESTS=smoke`).
pub fn add_smoke_test_runner() {
    start_test_queue("smoke", build_smoke_queue());
}

/// Start the built-in automated regression test suite (`OSKERNEL_RUN_TESTS=1`).
pub fn add_test_runner() {
    start_test_queue("full", build_queue());
}

/// Add a single script-backed queue as the first user workload (`OSKERNEL_INIT=*.sh`).
pub fn add_script_initproc(script_path: &str) {
    let mut queue = VecDeque::new();
    enqueue_script_path(&mut queue, script_path);
    start_test_queue("script", queue);
}

/// Start an interactive BusyBox shell as the initial user process.
pub fn add_shell_initproc() {
    let path = String::from("/musl/busybox");
    let cwd = String::from("/musl");
    let loaded = match super::elf_loader::load_elf_from_path(path.as_str()) {
        Ok(loaded) => loaded,
        Err(err) => {
            println!("[kernel] shell init failed for {}: {:?}", path, err);
            exit_failure();
        }
    };
    let args = vec![String::from("busybox"), String::from("sh"), String::from("-i")];
    let proc = match ProcessControlBlock::try_spawn_root(&loaded, args, cwd) {
        Ok(proc) => proc,
        Err(err) => {
            println!("[kernel] shell spawn failed for {}: {:?}", path, err);
            exit_failure();
        }
    };
    proc.inner_exclusive_access().exe_path = path;
    let pid = proc.getpid();
    let mut state = RUNNER_STATE.exclusive_access();
    state.queue.clear();
    state.suite = "shell";
    state.is_test_run = false;
    state.summary_emitted = false;
    state.running = Some(Running {
        pid,
        display: String::from("busybox-sh"),
        is_shell: true,
    });
    println!("[kernel] started /musl/busybox sh as pid {}", pid);
}

pub fn is_managed_root(process: &Arc<ProcessControlBlock>) -> bool {
    process.inner_exclusive_access().managed_root
}

pub fn on_managed_exit(pid: usize, exit_code: i32) {
    let mut state = RUNNER_STATE.exclusive_access();
    let running = state
        .running
        .take()
        .filter(|running| running.pid == pid);
    let Some(running) = running else {
        return;
    };
    if running.is_shell {
        println!(
            "[kernel] init shell {} (pid={}) exited with code {}",
            running.display, pid, exit_code
        );
    } else if exit_code == 0 {
        state.passed += 1;
        println!("[test] pass {} (pid={})", running.display, pid);
    } else {
        state.failed += 1;
        println!(
            "[test] fail {} (pid={}, code={})",
            running.display, pid, exit_code
        );
    }
}

pub fn spawn_next_managed() -> bool {
    if spawn_next_action() {
        return true;
    }
    emit_test_summary_once();
    false
}

/// Decide whether the completed managed root workload succeeded overall.
///
/// For test suites, success requires zero failed test cases and at least one
/// executed test case (never relying solely on the last process's exit code).
/// For non-test workloads (such as an interactive shell or single binary),
/// success follows `last_exit_code == 0`.
pub fn managed_run_succeeded(last_exit_code: i32) -> bool {
    let state = RUNNER_STATE.exclusive_access();
    if state.is_test_run {
        state.failed == 0 && (state.passed + state.failed) > 0
    } else {
        last_exit_code == 0
    }
}
