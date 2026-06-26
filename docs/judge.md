# 评测与 LTP 输出

## 自动 judge 入口

普通 `make all` 构建不会设置 `OSKERNEL_RUN_SHELL`，此时 `rust_main()` 会调用：

```rust
task::add_initproc()
```

该函数在 `os/src/task/judge.rs` 中构造测试队列。当前启用配置为：

```rust
const ENABLED_TEST_SCRIPTS: &[&str] = &[
    "ltp_testcode.sh",
];

const ENABLED_LTP_GROUPS: &[&str] = &["musl"];
```

## 脚本发现

judge 会在以下位置查找启用的测试脚本：

```text
/
/glibc
/musl
```

如果发现 `ltp_testcode.sh`，内核不会直接把整个脚本交给 shell 执行，而是进入 LTP 专用展开逻辑。

## LTP case 调度

`enqueue_ltp_cases()` 会检查：

```text
/musl/ltp/testcases/bin
```

然后按内核内置 `LTP_CASES` 数组逐个确认 case 可执行文件是否存在。存在的 case 会加入队列，每个 case 运行前输出：

```text
RUN LTP CASE <case>
```

每个 case 作为独立用户进程运行：

```text
path = /musl/ltp/testcases/bin/<case>
argv = [path]
cwd  = /musl/ltp/testcases/bin
```

运行前会调用 `reset_overlay()` 清理内存文件系统 overlay，避免不同 case 之间互相污染。

## 输出格式

LTP 程序自身会输出彩色结果，例如：

```text
access01.c:245: TPASS: access(accessfile_rwx, F_OK) as root passed

Summary:
passed   199
failed   0
broken   0
skipped  0
warnings 0
```

case 退出后，内核输出：

```text
FAIL LTP CASE access01 : 0
```

这里 `FAIL LTP CASE` 是固定日志前缀。真正应关注的是末尾 exit code：

```text
: 0     # 进程成功退出
: 非0   # 进程异常或测试失败退出
```

## 当前 output.txt 统计

当前仓库根目录的 `output.txt` 中：

```text
RUN LTP CASE: 95
exit code 为 0 的 LTP case: 95
打印 Summary 的 case: 83
TPASS: 823
Summary passed 总和: 823
TCONF: 4
TINFO: 482
TFAIL/TBROK: 0
```

如果按照一个 `TPASS` 一分，当前输出对应：

```text
823 分
```

没有 `TPASS` 的 case 为：

```text
exit01
fcntl01
fcntl09
fcntl10
fcntl11
fcntl14
getresgid01
getresgid02
getresgid03
getresuid01
getresuid02
getresuid03
```

这些 case 进程退出码同样为 0，只是没有打印 `TPASS` summary。

## 常用统计命令

统计 `TPASS`：

```bash
rg -o 'TPASS:' output.txt | wc -l
```

统计 LTP tag：

```bash
rg -o 'T(PASS|FAIL|BROK|WARN|CONF|INFO):' output.txt | sort | uniq -c
```

统计 case 退出码：

```bash
rg '^FAIL LTP CASE' output.txt
```
