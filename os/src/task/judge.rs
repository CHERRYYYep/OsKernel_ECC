use crate::board::{QEMUExit, QEMU_EXIT_HANDLE};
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
    "libctest_testcode.sh",
];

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
}

struct JudgeState {
    queue: VecDeque<Action>,
    running: Option<Running>,
}

lazy_static! {
    static ref JUDGE_STATE: UPSafeCell<JudgeState> = unsafe {
        UPSafeCell::new(JudgeState {
            queue: VecDeque::new(),
            running: None,
        })
    };
}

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
    let inode = open_file(path, OpenFlags::RDONLY)?;
    String::from_utf8(inode.read_all()).ok()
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
        args: vec![
            busybox_path,
            String::from("sh"),
            script_path,
        ],
        cwd,
    });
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

fn expand_script(queue: &mut VecDeque<Action>, script_path: &str, cwd: &mut String) {
    let Some(content) = read_text_file(script_path) else {
        println!("#### OS COMP TEST SCRIPT OPEN FAIL {} ####", script_path);
        return;
    };
    let mut cmds = parse_tests_list(&content);
    if cmds.is_empty() {
        cmds = parse_shell_lines(&content);
    }
    for cmd in cmds {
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
        if tokens.iter().any(|token| *token == "entry-dynamic.exe" || token.ends_with("/entry-dynamic.exe")) {
            continue;
        }
        let path = resolve_path(cwd.as_str(), tokens[0]);
        if path.ends_with(".sh") {
            expand_script(queue, path.as_str(), cwd);
            continue;
        }
        let Some(inode) = open_file(path.as_str(), OpenFlags::RDONLY) else {
            println!("#### OS COMP TEST EXEC FAIL {} ####", tokens[0]);
            continue;
        };
        drop(inode);
        let display = tokens[0].strip_prefix("./").unwrap_or(tokens[0]).to_string();
        let mut args = Vec::new();
        args.push(path.clone());
        for arg in tokens.iter().skip(1) {
            args.push((*arg).to_string());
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

fn build_queue() -> VecDeque<Action> {
    let mut queue = VecDeque::new();
    let mut script_paths: Vec<String> = list_root_entries()
        .into_iter()
        .filter(|name| ENABLED_TEST_SCRIPTS.iter().any(|enabled| name == enabled))
        .map(|name| format!("/{}", name))
        .collect();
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
    script_paths.sort();
    if script_paths.is_empty() {
        return queue;
    }
    for script_path in script_paths {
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
            expand_script(&mut queue, script_path.as_str(), &mut cwd);
            continue;
        }
        if enqueue_shell_script(&mut queue, script_path.as_str()) {
            continue;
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
        expand_script(&mut queue, script_path.as_str(), &mut cwd);
    }
    queue
}

fn spawn_next_action() -> bool {
    loop {
        let action = {
            let mut state = JUDGE_STATE.exclusive_access();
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
                println!("#### OS COMP TEST START {} ####", display);
                reset_overlay();
                let Some(inode) = open_file(path.as_str(), OpenFlags::RDONLY) else {
                    println!("#### OS COMP TEST EXEC FAIL {} ####", display);
                    continue;
                };
                let image = inode.read_all();
                let proc = ProcessControlBlock::spawn_root(image.as_slice(), args, cwd);
                proc.inner_exclusive_access().exe_path = path;
                let pid = proc.getpid();
                let mut state = JUDGE_STATE.exclusive_access();
                state.running = Some(Running { pid, display });
                return true;
            }
        }
    }
}

pub fn add_initproc() {
    let queue = build_queue();
    let mut state = JUDGE_STATE.exclusive_access();
    state.queue = queue;
    state.running = None;
    drop(state);
    if !spawn_next_action() {
        QEMU_EXIT_HANDLE.exit_success();
    }
}

pub fn is_judge_root(process: &Arc<ProcessControlBlock>) -> bool {
    process.inner_exclusive_access().judge_root
}

pub fn finish_judge_process(pid: usize, exit_code: i32) {
    let display = {
        let mut state = JUDGE_STATE.exclusive_access();
        let running = state.running.take();
        running
            .filter(|running| running.pid == pid)
            .map(|running| running.display)
            .unwrap_or_else(|| String::from("unknown"))
    };
    println!(
        "#### OS COMP TEST END {} pid={} wait_pid={} code={} ####",
        display, pid, pid, exit_code
    );
}

pub fn spawn_after_exit() -> bool {
    spawn_next_action()
}
