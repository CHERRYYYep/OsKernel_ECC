---
name: os-kernel-feature-driver
description: 用于“内核仍在初期形态、需要按测试集驱动实现功能”的场景。输入失败日志、目标测试点和当前内核代码上下文，输出最小可行实现方案、分步补丁计划、验证步骤和回归风险，优先围绕 OSCOMP basic/busybox/lua 进行迭代。
---

# OS Kernel Feature Driver

## 何时使用
- 你在做教学/竞赛 OS，功能不全。
- 你要按测例逐步过关，而不是一次性大改内核。
- 你有失败日志，想把日志直接变成实现任务。

## 输入要求
每次调用请提供：
- 目标测试：如 `basic:getdents`、`busybox:grep`。
- 当前现象：失败日志或返回码。
- 当前实现位置：相关文件路径。
- 架构约束：如 RISC-V、页大小、调度策略。

## 工作流
1. 先定单一目标：一次只做一个测试点。
2. 建立最小闭环：`触发路径 -> syscall -> 内核子系统 -> 返回值`。
3. 输出补丁计划：按文件列出改动，不跨太多模块。
4. 输出可验证标准：必须包含“通过条件 + 反例条件”。
5. 执行后做回归清单：文件系统、进程、内存、时间至少各抽 1 点。

## 输出格式（固定）
每次都按以下 5 段输出：
1. `Root Cause`：为什么失败。
2. `Minimal Patch Plan`：最小改动列表（按文件）。
3. `Kernel Invariants`：不能破坏的约束。
4. `Validation`：如何跑、看哪几行输出算通过。
5. `Regression Watchlist`：最可能被带坏的点。

## 内置优先级
先读取并遵循：[basic-syscall-priority.md](basic-syscall-priority.md)

默认策略：
- basic 阶段优先拿高分测试点（5 分和 6 分）。
- 若基础 syscall 缺失，先补缺失再做高分点。
- busybox/lua 阶段优先处理“命令可执行 + 文件读写 + 管道”。