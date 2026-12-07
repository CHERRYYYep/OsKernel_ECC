# Root evaluation entrypoint.
# The judge runs `make all` from the repository root, so this Makefile
# performs the kernel build here and emits root-level artifacts.

ROOT_DIR := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))
OS_DIR := $(ROOT_DIR)os
RV_ARCH := rv
RV_TARGET := riscv64gc-unknown-none-elf
LA_ARCH := la
LA_TARGET := loongarch64-unknown-none
LA_RUST_SRC_VERSION := nightly-2025-01-18
LA_TOOLCHAIN ?= $(LA_RUST_SRC_VERSION)
TARGET := $(RV_TARGET)
MODE := release
CARGO_TARGET_DIR ?= $(ROOT_DIR)target
RV_TARGET_DIR ?= /tmp/osk-ecc-target-rv
LA_TARGET_DIR ?= /tmp/osk-ecc-target-la
KERNEL_RV_ELF := $(RV_TARGET_DIR)/$(RV_TARGET)/$(MODE)/os
KERNEL_RV_COMPAT_ELF := $(CARGO_TARGET_DIR)/$(RV_TARGET)/$(MODE)/os
KERNEL_LA_ELF := $(LA_TARGET_DIR)/$(LA_TARGET)/$(MODE)/os
KERNEL_RV := $(ROOT_DIR)kernel-$(RV_ARCH)
KERNEL_LA := $(ROOT_DIR)kernel-$(LA_ARCH)
KERNEL_ELF := $(KERNEL_RV_ELF)
LINKER_SCRIPT := $(abspath $(OS_DIR))/src/arch/riscv64/linker.ld
LA_LINKER_SCRIPT := $(abspath $(OS_DIR))/src/arch/loongarch64/linker.ld
RUN_TARGET_DIR ?= /tmp/osk-ecc-run-target
RUN_KERNEL_ELF := $(RUN_TARGET_DIR)/$(RV_TARGET)/$(MODE)/os
RUN_KERNEL_RV ?= /tmp/osk-ecc-run-kernel-rv
FS_IMG ?= $(ROOT_DIR)sdcard-rv.img
MEM ?= 1G
# Single-core only: kernel synchronization (`UPSafeCell`) assumes single-hart execution.
QEMU_RISCV ?= qemu-system-riscv64
QEMU_LA ?= qemu-system-loongarch64
LA_FS_IMG ?= $(ROOT_DIR)sdcard-la.img
OSKERNEL_INIT ?=
OSKERNEL_RUN_TESTS ?=
TEST_RV_TARGET_DIR ?= /tmp/osk-ecc-test-rv
TEST_LA_TARGET_DIR ?= /tmp/osk-ecc-test-la
TEST_KERNEL_RV := $(TEST_RV_TARGET_DIR)/$(RV_TARGET)/$(MODE)/os
TEST_KERNEL_LA := $(TEST_LA_TARGET_DIR)/$(LA_TARGET)/$(MODE)/os
SMOKE_RV_TARGET_DIR ?= /tmp/osk-ecc-smoke-rv
SMOKE_LA_TARGET_DIR ?= /tmp/osk-ecc-smoke-la
SMOKE_KERNEL_RV := $(SMOKE_RV_TARGET_DIR)/$(RV_TARGET)/$(MODE)/os
SMOKE_KERNEL_LA := $(SMOKE_LA_TARGET_DIR)/$(LA_TARGET)/$(MODE)/os
SELFTEST_RV_TARGET_DIR ?= /tmp/osk-ecc-selftest-rv
SELFTEST_LA_TARGET_DIR ?= /tmp/osk-ecc-selftest-la
SELFTEST_KERNEL_RV := $(SELFTEST_RV_TARGET_DIR)/$(RV_TARGET)/$(MODE)/os
SELFTEST_KERNEL_LA := $(SELFTEST_LA_TARGET_DIR)/$(LA_TARGET)/$(MODE)/os
SELFTEST_IMG_RV ?= /tmp/osk-ecc-minimal-rv.img
SELFTEST_IMG_LA ?= /tmp/osk-ecc-minimal-la.img
SELFTEST_LOG_RV ?= /tmp/osk-ecc-selftest-rv.log
SELFTEST_LOG_LA ?= /tmp/osk-ecc-selftest-la.log
DEMO_IMG_RV ?= /tmp/osk-ecc-demo-rv.img
DEMO_IMG_LA ?= /tmp/osk-ecc-demo-la.img
ALPINE_IMG_RV ?= /tmp/osk-ecc-alpine-rv.img
ALPINE_IMG_LA ?= /tmp/osk-ecc-alpine-la.img
QEMU_DISPLAY ?= gtk
GUI_XRES ?= 800
GUI_YRES ?= 600
RUN_QEMU_TESTS := $(ROOT_DIR)scripts/run-qemu-tests.py
MK_MINIMAL_ROOTFS := $(ROOT_DIR)scripts/mk-minimal-rootfs.sh
MK_DEMO_ROOTFS := $(ROOT_DIR)scripts/mk-demo-rootfs.sh
MK_ALPINE_ROOTFS := $(ROOT_DIR)scripts/mk-alpine-rootfs.sh
FULL_MAX_FAILED ?= 0
CARGO ?= cargo
RUSTC ?= rustc
LA_CARGO ?= $(shell rustup which --toolchain $(LA_TOOLCHAIN) cargo 2>/dev/null)
LA_RUSTC ?= $(shell rustup which --toolchain $(LA_TOOLCHAIN) rustc 2>/dev/null)
ENSURE_RUST_SRC := $(ROOT_DIR)scripts/ensure-vendored-rust-src.sh
LA_RUST_SRC := $(ROOT_DIR)rustsysroot/src/$(LA_RUST_SRC_VERSION)/rust
export CARGO_BUILD_TARGET := $(TARGET)
export CARGO_TARGET_DIR
export CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS := -Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)
export CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS := -Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)

.PHONY: all build kernel build-rv build-la kernel-rv kernel-la disk-img-optional run run-la demo-rv demo-la demo-gui-rv demo-gui-la demo-img-rv demo-img-la alpine-rv alpine-la alpine-gui-rv alpine-gui-la alpine-img-rv alpine-img-la selftest selftest-rv selftest-la smoke smoke-rv smoke-la test-rv test-la clean

all: kernel-rv kernel-la disk-img-optional

build: kernel

kernel: build-rv

build-rv:
	@echo Platform: qemu
	@RUSTC='$(RUSTC)' \
		OSKERNEL_INIT='$(OSKERNEL_INIT)' \
		OSKERNEL_RUN_TESTS='$(OSKERNEL_RUN_TESTS)' \
		CARGO_TARGET_DIR='$(RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
		--manifest-path $(OS_DIR)/Cargo.toml \
		--bin os \
		--release \
		--locked

build-la:
	@echo Platform: loongarch64-qemu
	@if [ -z '$(LA_CARGO)' ] || [ -z '$(LA_RUSTC)' ]; then \
		echo "missing LoongArch Rust toolchain: $(LA_TOOLCHAIN)"; \
		echo "install it or override LA_CARGO and LA_RUSTC"; \
		exit 1; \
	fi
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@RUSTC='$(LA_RUSTC)' \
		OSKERNEL_INIT='$(OSKERNEL_INIT)' \
		OSKERNEL_RUN_TESTS='$(OSKERNEL_RUN_TESTS)' \
		CARGO_TARGET_DIR='$(LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
		-Zbuild-std=core,alloc,compiler_builtins \
		--manifest-path $(OS_DIR)/Cargo.toml \
		--bin os \
		--release \
		--locked

kernel-rv: build-rv
	@rm -f $(KERNEL_RV)
	@mkdir -p $(dir $(KERNEL_RV_COMPAT_ELF))
	@cp $(KERNEL_RV_ELF) $(KERNEL_RV)
	@cp $(KERNEL_RV_ELF) $(KERNEL_RV_COMPAT_ELF)

kernel-la: build-la
	@rm -f $(KERNEL_LA)
	@cp $(KERNEL_LA_ELF) $(KERNEL_LA)

disk-img-optional:
	@if [ -e "$(ROOT_DIR)disk.img" ]; then \
		:; \
	else \
		echo "skip disk.img: optional image not built"; \
	fi

run: kernel-rv
	@if [ ! -e "$(FS_IMG)" ]; then \
		echo "missing filesystem image: $(FS_IMG)"; \
		echo "usage: make run FS_IMG=/path/to/sdcard-rv.img"; \
		exit 1; \
	fi
	@echo "Running RISC-V kernel with $(FS_IMG)"
	@$(QEMU_RISCV) \
		-machine virt \
		-kernel $(KERNEL_RV) \
		-m $(MEM) \
		-nographic \
		-monitor none \
		-smp 1 \
		-bios default \
		-drive file=$(FS_IMG),if=none,format=raw,readonly=on,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
		-no-reboot \
		-device virtio-net-device,netdev=net \
		-netdev user,id=net \
		-rtc base=utc

run-la: kernel-la
	@if [ ! -e "$(LA_FS_IMG)" ]; then \
		echo "missing LoongArch filesystem image: $(LA_FS_IMG)"; \
		echo "usage: make run-la LA_FS_IMG=/path/to/sdcard-la.img"; \
		exit 1; \
	fi
	@echo "Running LoongArch64 kernel with $(LA_FS_IMG)"
	@$(QEMU_LA) \
		-machine virt \
		-kernel $(KERNEL_LA) \
		-m $(MEM) \
		-nographic \
		-smp 1 \
		-drive file=$(LA_FS_IMG),if=none,format=raw,readonly=on,id=la0 \
		-device virtio-blk-pci,drive=la0 \
		-no-reboot

demo-img-rv:
	@$(MK_DEMO_ROOTFS) --arch riscv64 --out $(DEMO_IMG_RV)

demo-img-la:
	@$(MK_DEMO_ROOTFS) --arch loongarch64 --out $(DEMO_IMG_LA)

demo-rv: demo-img-rv
	@echo Platform: qemu-demo-rv \(OSKERNEL_STRICT_ROOTFS=1\)
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@$(QEMU_RISCV) \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_RV) \
		-m 256M \
		-nographic \
		-monitor none \
		-smp 1 \
		-bios default \
		-drive file=$(DEMO_IMG_RV),if=none,format=raw,readonly=on,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
		-no-reboot \
		-rtc base=utc

demo-la: demo-img-la
	@echo Platform: qemu-demo-la \(OSKERNEL_STRICT_ROOTFS=1\)
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(LA_RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
			-Zbuild-std=core,alloc,compiler_builtins \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@$(QEMU_LA) \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_LA) \
		-m $(MEM) \
		-nographic \
		-smp 1 \
		-drive file=$(DEMO_IMG_LA),if=none,format=raw,readonly=on,id=la0 \
		-device virtio-blk-pci,drive=la0 \
		-no-reboot

demo-gui-rv: demo-img-rv
	@echo Platform: qemu-demo-gui-rv \(OSKERNEL_STRICT_ROOTFS=1, $(GUI_XRES)x$(GUI_YRES), display=$(QEMU_DISPLAY)\)
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@QEMU_BIN='$(QEMU_RISCV)'; \
	if ! "$$QEMU_BIN" -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
		if [ -x /usr/bin/qemu-system-riscv64 ] && /usr/bin/qemu-system-riscv64 -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
			echo "[demo-gui] '$$QEMU_BIN' lacks display '$(QEMU_DISPLAY)'; falling back to /usr/bin/qemu-system-riscv64"; \
			QEMU_BIN=/usr/bin/qemu-system-riscv64; \
		else \
			echo "[demo-gui] error: '$$QEMU_BIN' does not support -display '$(QEMU_DISPLAY)'." >&2; \
			echo "[demo-gui] available backends:" >&2; \
			"$$QEMU_BIN" -display help >&2 || true; \
			exit 1; \
		fi; \
	fi; \
	exec "$$QEMU_BIN" \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_RV) \
		-m 256M \
		-display $(QEMU_DISPLAY) \
		-serial stdio \
		-monitor none \
		-smp 1 \
		-bios default \
		-drive file=$(DEMO_IMG_RV),if=none,format=raw,readonly=on,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
		-device virtio-gpu-device,bus=virtio-mmio-bus.2,xres=$(GUI_XRES),yres=$(GUI_YRES) \
		-no-reboot \
		-rtc base=utc

demo-gui-la: demo-img-la
	@echo Platform: qemu-demo-gui-la \(OSKERNEL_STRICT_ROOTFS=1, $(GUI_XRES)x$(GUI_YRES), display=$(QEMU_DISPLAY)\)
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(LA_RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
			-Zbuild-std=core,alloc,compiler_builtins \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@QEMU_BIN='$(QEMU_LA)'; \
	if ! "$$QEMU_BIN" -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
		if [ -x /usr/bin/qemu-system-loongarch64 ] && /usr/bin/qemu-system-loongarch64 -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
			echo "[demo-gui] '$$QEMU_BIN' lacks display '$(QEMU_DISPLAY)'; falling back to /usr/bin/qemu-system-loongarch64"; \
			QEMU_BIN=/usr/bin/qemu-system-loongarch64; \
		else \
			echo "[demo-gui] error: '$$QEMU_BIN' does not support -display '$(QEMU_DISPLAY)'." >&2; \
			echo "[demo-gui] available backends:" >&2; \
			"$$QEMU_BIN" -display help >&2 || true; \
			exit 1; \
		fi; \
	fi; \
	exec "$$QEMU_BIN" \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_LA) \
		-m $(MEM) \
		-display $(QEMU_DISPLAY) \
		-serial stdio \
		-smp 1 \
		-drive file=$(DEMO_IMG_LA),if=none,format=raw,readonly=on,id=la0 \
		-device virtio-blk-pci,drive=la0 \
		-device virtio-gpu-pci,xres=$(GUI_XRES),yres=$(GUI_YRES) \
		-no-reboot

alpine-img-rv:
	@$(MK_ALPINE_ROOTFS) --arch riscv64 --out $(ALPINE_IMG_RV)

alpine-img-la:
	@$(MK_ALPINE_ROOTFS) --arch loongarch64 --out $(ALPINE_IMG_LA)

alpine-rv: alpine-img-rv
	@echo Platform: qemu-alpine-rv \(OSKERNEL_STRICT_ROOTFS=1, official Alpine Linux minirootfs\)
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@$(QEMU_RISCV) \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_RV) \
		-m 256M \
		-nographic \
		-monitor none \
		-smp 1 \
		-bios default \
		-drive file=$(ALPINE_IMG_RV),if=none,format=raw,readonly=on,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
		-no-reboot \
		-rtc base=utc

alpine-la: alpine-img-la
	@echo Platform: qemu-alpine-la \(OSKERNEL_STRICT_ROOTFS=1, official Alpine Linux minirootfs\)
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(LA_RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
			-Zbuild-std=core,alloc,compiler_builtins \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@$(QEMU_LA) \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_LA) \
		-m $(MEM) \
		-nographic \
		-smp 1 \
		-drive file=$(ALPINE_IMG_LA),if=none,format=raw,readonly=on,id=la0 \
		-device virtio-blk-pci,drive=la0 \
		-no-reboot

alpine-gui-rv: alpine-img-rv
	@echo Platform: qemu-alpine-gui-rv \(OSKERNEL_STRICT_ROOTFS=1, $(GUI_XRES)x$(GUI_YRES), display=$(QEMU_DISPLAY)\)
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@QEMU_BIN='$(QEMU_RISCV)'; \
	if ! "$$QEMU_BIN" -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
		if [ -x /usr/bin/qemu-system-riscv64 ] && /usr/bin/qemu-system-riscv64 -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
			echo "[alpine-gui] '$$QEMU_BIN' lacks display '$(QEMU_DISPLAY)'; falling back to /usr/bin/qemu-system-riscv64"; \
			QEMU_BIN=/usr/bin/qemu-system-riscv64; \
		else \
			echo "[alpine-gui] error: '$$QEMU_BIN' does not support -display '$(QEMU_DISPLAY)'." >&2; \
			exit 1; \
		fi; \
	fi; \
	exec "$$QEMU_BIN" \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_RV) \
		-m 256M \
		-display $(QEMU_DISPLAY) \
		-serial stdio \
		-monitor none \
		-smp 1 \
		-bios default \
		-drive file=$(ALPINE_IMG_RV),if=none,format=raw,readonly=on,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
		-device virtio-gpu-device,bus=virtio-mmio-bus.2,xres=$(GUI_XRES),yres=$(GUI_YRES) \
		-device virtio-tablet-device,bus=virtio-mmio-bus.3 \
		-no-reboot \
		-rtc base=utc

alpine-gui-la: alpine-img-la
	@echo Platform: qemu-alpine-gui-la \(OSKERNEL_STRICT_ROOTFS=1, $(GUI_XRES)x$(GUI_YRES), display=$(QEMU_DISPLAY)\)
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(LA_RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
			-Zbuild-std=core,alloc,compiler_builtins \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@QEMU_BIN='$(QEMU_LA)'; \
	if ! "$$QEMU_BIN" -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
		if [ -x /usr/bin/qemu-system-loongarch64 ] && /usr/bin/qemu-system-loongarch64 -display help 2>/dev/null | grep -qx '$(QEMU_DISPLAY)'; then \
			echo "[alpine-gui] '$$QEMU_BIN' lacks display '$(QEMU_DISPLAY)'; falling back to /usr/bin/qemu-system-loongarch64"; \
			QEMU_BIN=/usr/bin/qemu-system-loongarch64; \
		else \
			echo "[alpine-gui] error: '$$QEMU_BIN' does not support -display '$(QEMU_DISPLAY)'." >&2; \
			exit 1; \
		fi; \
	fi; \
	exec "$$QEMU_BIN" \
		-machine virt \
		-kernel $(SELFTEST_KERNEL_LA) \
		-m $(MEM) \
		-display $(QEMU_DISPLAY) \
		-serial stdio \
		-smp 1 \
		-drive file=$(ALPINE_IMG_LA),if=none,format=raw,readonly=on,id=la0 \
		-device virtio-blk-pci,drive=la0 \
		-device virtio-gpu-pci,xres=$(GUI_XRES),yres=$(GUI_YRES) \
		-device virtio-tablet-pci \
		-no-reboot

selftest: selftest-rv selftest-la

selftest-rv:
	@echo Platform: qemu-selftest-rv \(OSKERNEL_STRICT_ROOTFS=1\)
	@$(MK_MINIMAL_ROOTFS) --arch riscv64 --out $(SELFTEST_IMG_RV)
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@python3 $(RUN_QEMU_TESTS) \
		--arch riscv64 \
		--kernel $(SELFTEST_KERNEL_RV) \
		--img $(SELFTEST_IMG_RV) \
		--suite minimal \
		--mem 256M \
		--qemu $(QEMU_RISCV) \
		--timeout 60 \
		--min-total 19 \
		--max-failed 0 \
		--log $(SELFTEST_LOG_RV)

selftest-la:
	@echo Platform: qemu-selftest-la \(OSKERNEL_STRICT_ROOTFS=1\)
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@$(MK_MINIMAL_ROOTFS) --arch loongarch64 --out $(SELFTEST_IMG_LA)
	@OSKERNEL_STRICT_ROOTFS=1 \
		RUSTC='$(LA_RUSTC)' \
		CARGO_TARGET_DIR='$(SELFTEST_LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
			-Zbuild-std=core,alloc,compiler_builtins \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@python3 $(RUN_QEMU_TESTS) \
		--arch loongarch64 \
		--kernel $(SELFTEST_KERNEL_LA) \
		--img $(SELFTEST_IMG_LA) \
		--suite minimal \
		--mem $(MEM) \
		--qemu $(QEMU_LA) \
		--timeout 60 \
		--min-total 19 \
		--max-failed 0 \
		--log $(SELFTEST_LOG_LA)

smoke: smoke-rv smoke-la

smoke-rv:
	@echo Platform: qemu-smoke-rv
	@OSKERNEL_RUN_TESTS=smoke \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(SMOKE_RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@python3 $(RUN_QEMU_TESTS) \
		--arch riscv64 \
		--kernel $(SMOKE_KERNEL_RV) \
		--img $(FS_IMG) \
		--suite smoke \
		--mem $(MEM) \
		--qemu $(QEMU_RISCV) \
		--timeout 60 \
		--max-failed 0

smoke-la:
	@echo Platform: qemu-smoke-la
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@OSKERNEL_RUN_TESTS=smoke \
		RUSTC='$(LA_RUSTC)' \
		CARGO_TARGET_DIR='$(SMOKE_LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
			-Zbuild-std=core,alloc,compiler_builtins \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@python3 $(RUN_QEMU_TESTS) \
		--arch loongarch64 \
		--kernel $(SMOKE_KERNEL_LA) \
		--img $(LA_FS_IMG) \
		--suite smoke \
		--mem $(MEM) \
		--qemu $(QEMU_LA) \
		--timeout 60 \
		--max-failed 0

test-rv:
	@echo Platform: qemu-test-rv
	@OSKERNEL_RUN_TESTS=1 \
		RUSTC='$(RUSTC)' \
		CARGO_TARGET_DIR='$(TEST_RV_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(RV_TARGET)' \
		CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LINKER_SCRIPT)' \
		$(CARGO) build \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@python3 $(RUN_QEMU_TESTS) \
		--arch riscv64 \
		--kernel $(TEST_KERNEL_RV) \
		--img $(FS_IMG) \
		--suite full \
		--mem $(MEM) \
		--qemu $(QEMU_RISCV) \
		--timeout 300 \
		--max-failed $(FULL_MAX_FAILED)

test-la:
	@echo Platform: qemu-test-la
	@$(ENSURE_RUST_SRC) '$(LA_RUSTC)' '$(LA_RUST_SRC)'
	@OSKERNEL_RUN_TESTS=1 \
		RUSTC='$(LA_RUSTC)' \
		CARGO_TARGET_DIR='$(TEST_LA_TARGET_DIR)' \
		CARGO_BUILD_TARGET='$(LA_TARGET)' \
		CARGO_TARGET_LOONGARCH64_UNKNOWN_NONE_RUSTFLAGS='-Cforce-frame-pointers=yes -Clink-arg=-T$(LA_LINKER_SCRIPT)' \
		$(LA_CARGO) build \
			-Zbuild-std=core,alloc,compiler_builtins \
			--manifest-path $(OS_DIR)/Cargo.toml \
			--bin os \
			--release \
			--locked
	@python3 $(RUN_QEMU_TESTS) \
		--arch loongarch64 \
		--kernel $(TEST_KERNEL_LA) \
		--img $(LA_FS_IMG) \
		--suite full \
		--mem $(MEM) \
		--qemu $(QEMU_LA) \
		--timeout 300 \
		--max-failed $(FULL_MAX_FAILED)

clean:
	@RUSTC='$(RUSTC)' $(CARGO) clean --manifest-path $(OS_DIR)/Cargo.toml
	@rm -rf $(CARGO_TARGET_DIR) $(OS_DIR)/target $(RV_TARGET_DIR) $(LA_TARGET_DIR) $(RUN_TARGET_DIR) $(TEST_RV_TARGET_DIR) $(TEST_LA_TARGET_DIR) $(SMOKE_RV_TARGET_DIR) $(SMOKE_LA_TARGET_DIR) $(SELFTEST_RV_TARGET_DIR) $(SELFTEST_LA_TARGET_DIR)
	@rm -f $(KERNEL_RV) $(KERNEL_LA) $(RUN_KERNEL_RV) $(SELFTEST_IMG_RV) $(SELFTEST_IMG_LA) $(DEMO_IMG_RV) $(DEMO_IMG_LA) $(ROOT_DIR)disk.img
