# 文件系统

## 总览

文件系统代码位于 `os/src/fs/`：

```text
mod.rs      # File trait、Stat、对外导出
inode.rs    # OSInode、路径解析、overlay、目录与元数据
ext4.rs     # ext4 评测镜像读取
pipe.rs     # pipe
stdio.rs    # stdin/stdout
```

内核对上层系统调用暴露统一的 `File` trait：

```rust
pub trait File: Send + Sync {
    fn readable(&self) -> bool;
    fn writable(&self) -> bool;
    fn read(&self, buf: UserBuffer) -> usize;
    fn write(&self, buf: UserBuffer) -> usize;
}
```

此外，`File` trait 还提供目录枚举、seek、truncate、snapshot、path 等可选接口。

## 块设备来源

当前有两个块设备入口：

1. `TEST_BLOCK_DEVICE`：QEMU bus 0，地址 `0x1000_1000`，用于读取 ext4 评测镜像。
2. `BLOCK_DEVICE`：QEMU bus 1，地址 `0x1000_2000`，用于可选 easy-fs 镜像。

`make run` 默认只挂载 bus 0 的 `sdcard-rv.img`，并以只读方式传给 QEMU。

## ext4 读取

`os/src/fs/ext4.rs` 使用 `ext4-view` 在内核中读取 ext4 镜像。提供能力包括：

1. 查询路径 metadata。
2. 读取常规文件内容。
3. 枚举目录项。
4. 判断路径是否目录或文件。

ext4 访问是面向评测镜像的只读基础层。

## 内存 overlay

由于评测程序会创建、删除、重命名和修改文件，内核在只读 ext4 基础上实现了内存 overlay。overlay 维护：

```text
MEM_FILES      # 临时普通文件内容
MEM_DIRS       # 临时目录集合
DELETED_PATHS  # 被删除的基础层路径
FILE_META      # mode/uid/gid/nlink
LINK_GROUPS    # hard link 分组
SYMLINKS       # symbolic link
```

每个 LTP case 运行前，judge 会调用 `reset_overlay()`，使测试之间的文件系统临时状态相互隔离。

## 特殊文件

当前 `OSInode` 后端包含：

```text
EasyFs
Ext4File
TimensOffsets
MemFile
DevNull
DevZero
Console
LoopControl
LoopDevice
Dir
```

这些后端用于兼容 BusyBox、LTP 和部分 Linux ABI 路径访问需求。

## 路径与 openat

文件系统实现支持相对路径、绝对路径、`cwd`、`AT_FDCWD` 和目录 fd。`openat`、`newfstatat`、`readlinkat`、`unlinkat`、`mkdirat` 等 syscall 都基于统一的路径解析和文件对象打开流程。

## 限制

当前 ext4 基础层主要用于读取评测镜像，持久化写回不是目标。测试期间产生的普通文件和元数据保存在内存 overlay 中，case 结束后会被 judge 重置。
