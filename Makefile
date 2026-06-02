# Root Makefile for evaluation environments.
# It forwards top-level make targets into the real OS build directory.

ROOT_DIR := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))
OS_DIR := $(ROOT_DIR)os

.PHONY: all build clean run run-inner debug gdbserver gdbclient kernel-rv kernel-la disk-img-optional env kernel disasm disasm-vim

all build clean run run-inner debug gdbserver gdbclient kernel-rv kernel-la disk-img-optional env kernel disasm disasm-vim:
	@$(MAKE) -C $(OS_DIR) $@
