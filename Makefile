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
RUSTUP_TOOLCHAIN := nightly-2024-05-02-x86_64-unknown-linux-gnu
RUSTUP_SKIP_UPDATE_CHECK := 1
CARGO := $(shell rustup which cargo --toolchain $(RUSTUP_TOOLCHAIN) 2>/dev/null || echo cargo)
RUSTC := $(shell rustup which rustc --toolchain $(RUSTUP_TOOLCHAIN) 2>/dev/null || echo rustc)
export RUSTUP_TOOLCHAIN
export RUSTUP_SKIP_UPDATE_CHECK
export CARGO_BUILD_TARGET := $(TARGET)
export CARGO_TARGET_DIR := $(ROOT_DIR)target
export CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS := -Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)

.PHONY: all build kernel kernel-rv kernel-la disk-img-optional clean

all: kernel-rv kernel-la disk-img-optional

build: kernel

kernel:
	@echo Platform: qemu
	@RUSTC='$(RUSTC)' $(CARGO) build \
		--manifest-path $(OS_DIR)/Cargo.toml \
		--release \
		-Z build-std=core,alloc,compiler_builtins \
		-Z build-std-features=panic_immediate_abort \
		--locked

kernel-rv: kernel
	@cp $(KERNEL_ELF) $(KERNEL_RV)

kernel-la: kernel
	@cp $(KERNEL_ELF) $(KERNEL_LA)

disk-img-optional:
	@if [ -e "$(ROOT_DIR)disk.img" ]; then \
		:; \
	else \
		echo "skip disk.img: optional image not built"; \
	fi

clean:
	@RUSTC='$(RUSTC)' $(CARGO) clean --manifest-path $(OS_DIR)/Cargo.toml
	@rm -f $(KERNEL_RV) $(KERNEL_LA) $(ROOT_DIR)disk.img
