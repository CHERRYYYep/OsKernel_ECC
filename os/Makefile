# Compatibility wrapper.
# The real evaluation entrypoint lives at the repository root.

ROOT_DIR := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/..)

.PHONY: all build kernel kernel-rv kernel-la disk-img-optional clean run run-inner debug gdbserver gdbclient disasm disasm-vim env

all build kernel kernel-rv kernel-la disk-img-optional clean run run-inner debug gdbserver gdbclient disasm disasm-vim env:
	@$(MAKE) -C $(ROOT_DIR) $@
