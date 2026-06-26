# 内存管理

## 总览

内存管理代码位于 `os/src/mm/`，核心模块包括：

```text
address.rs          # PhysAddr/VirtAddr/PhysPageNum/VirtPageNum
frame_allocator.rs  # 物理页分配器
heap_allocator.rs   # 内核堆分配器
page_table.rs       # SV39 页表与用户缓冲区翻译
memory_set.rs       # 地址空间和映射区域
```

`mm::init()` 会依次初始化 kernel heap、frame allocator，并激活内核地址空间。

## 地址类型

内核显式区分：

1. `PhysAddr`：物理地址。
2. `VirtAddr`：虚拟地址。
3. `PhysPageNum`：物理页号。
4. `VirtPageNum`：虚拟页号。

这些类型减少了将物理地址、虚拟地址和页号混用的风险。

## 内核地址空间

`KERNEL_SPACE` 是全局内核地址空间。内核映射会根据链接脚本导出的段边界设置不同权限：

1. `.text` 映射为可读可执行。
2. `.rodata` 映射为只读。
3. `.data`、`.bss`、内核栈和可用物理内存映射为可读写。
4. trampoline 映射到固定高地址。
5. QEMU MMIO 区域映射为可读写。

`mm::remap_test()` 会检查关键段权限是否符合预期。

## 用户地址空间

每个进程拥有独立 `MemorySet`。用户进程创建时，内核会：

1. 解析 ELF program header。
2. 按 ELF segment 建立用户页表映射。
3. 如 ELF 包含 `PT_INTERP`，加载动态链接器并设置 `AT_BASE`。
4. 构造用户栈、argv、envp 和 auxv。
5. 设置 `TrapContext`，使用户任务从 ELF entry 开始执行。

`ElfInfo` 保存 Linux ABI 用户栈需要的 `AT_PHDR`、`AT_PHENT`、`AT_PHNUM`、`AT_ENTRY`、TLS、heap bottom 等信息。

## mmap 与 lazy page fault

内核支持 `mmap`、`munmap` 和 `mprotect` 等接口。匿名 mmap 可以通过 lazy 方式建立虚拟区域，实际物理页在用户访问时由 page fault 分配。

`trap_handler()` 遇到 load/store/instruction page fault 时，会调用：

```rust
MemorySet::handle_lazy_page_fault()
```

该函数会检查 fault address 是否位于合法 `MapArea`，并根据访问类型检查 `R/W/X` 权限。无法处理时，内核向当前进程投递 `SIGSEGV`。

## 用户缓冲区访问

内核通过 `page_table.rs` 中的辅助函数访问用户空间：

```text
translated_byte_buffer
translated_ref
translated_refmut
translated_str
UserBuffer
```

系统调用实现应通过这些接口复制用户数据，不能直接解引用用户传入的裸指针。
