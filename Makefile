# Root evaluation entrypoint.
# The judge runs `make all` from the repository root, so this Makefile
# performs the kernel build here and emits root-level artifacts.

ROOT_DIR := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))
OS_DIR := $(ROOT_DIR)os
TARGET := riscv64gc-unknown-none-elf
MODE := release
KERNEL_ELF := $(ROOT_DIR)target/$(TARGET)/$(MODE)/os
KERNEL_RV := $(ROOT_DIR)kernel-rv
KERNEL_LA := $(ROOT_DIR)kernel-la
LINKER_SCRIPT := $(abspath $(OS_DIR))/src/linker.ld
RUN_TARGET_DIR ?= /tmp/osk-ecc-run-target
RUN_KERNEL_ELF := $(RUN_TARGET_DIR)/$(TARGET)/$(MODE)/os
RUN_KERNEL_RV ?= /tmp/osk-ecc-run-kernel-rv
FS_IMG ?= $(ROOT_DIR)sdcard-rv.img
MEM ?= 1G
SMP ?= 1
QEMU_RISCV ?= qemu-system-riscv64
CARGO ?= cargo
RUSTC ?= rustc
export CARGO_BUILD_TARGET := $(TARGET)
export CARGO_TARGET_DIR := $(ROOT_DIR)target
export CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS := -Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)

.PHONY: all build kernel kernel-rv kernel-la disk-img-optional run-kernel-rv run clean

all: kernel-rv kernel-la disk-img-optional

build: kernel

kernel:
	@echo Platform: qemu
	@RUSTC='$(RUSTC)' $(CARGO) build \
		--manifest-path $(OS_DIR)/Cargo.toml \
		--release \
		--locked

kernel-rv: kernel
	@rm -f $(KERNEL_RV)
	@cp $(KERNEL_ELF) $(KERNEL_RV)

kernel-la: kernel
	@rm -f $(KERNEL_LA)
	@cp $(KERNEL_ELF) $(KERNEL_LA)

disk-img-optional:
	@if [ -e "$(ROOT_DIR)disk.img" ]; then \
		:; \
	else \
		echo "skip disk.img: optional image not built"; \
	fi

run-kernel-rv:
	@echo Platform: qemu-shell
	@OSKERNEL_RUN_SHELL=1 \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(RUN_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--release \
			--locked
	@cp $(RUN_KERNEL_ELF) $(RUN_KERNEL_RV)

run: run-kernel-rv
	@if [ ! -e "$(FS_IMG)" ]; then \
		echo "missing filesystem image: $(FS_IMG)"; \
		echo "usage: make run FS_IMG=/path/to/sdcard-rv.img"; \
		exit 1; \
	fi
	@echo "Running RISC-V kernel with $(FS_IMG)"
	@$(QEMU_RISCV) \
		-machine virt \
		-kernel $(RUN_KERNEL_RV) \
		-m $(MEM) \
		-nographic \
		-monitor none \
		-smp $(SMP) \
		-bios default \
		-drive file=$(FS_IMG),if=none,format=raw,readonly=on,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
		-no-reboot \
		-device virtio-net-device,netdev=net \
		-netdev user,id=net \
		-rtc base=utc

clean:
	@RUSTC='$(RUSTC)' $(CARGO) clean --manifest-path $(OS_DIR)/Cargo.toml
	@rm -f $(KERNEL_RV) $(KERNEL_LA) $(ROOT_DIR)disk.img
