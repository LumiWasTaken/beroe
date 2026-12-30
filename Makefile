# SPDX-License-Identifier: MPL-2.0
APP_ID       ?= org.beroe.app
APP_VERSION  ?= 0.1.0
BIN_NAME     ?= beroe-webos
DESKTOP_PKG  ?= beroe-desktop
DESKTOP_BIN  ?= beroe
TARGET       := armv7-unknown-linux-gnueabi
BIN_PATH     := target/$(TARGET)/release/$(BIN_NAME)
IPK_PATH     := dist/$(APP_ID)_$(APP_VERSION)_arm.ipk
IMAGE        ?= beroe-webos-builder:bullseye
TV_HOST      ?=

SSH          := ssh -o ConnectTimeout=5 $(TV_HOST)
# webOS Dropbear lacks sftp-server; -O forces legacy SCP.
SCP          := scp -O -o ConnectTimeout=5
TV_APP_DIR   := /media/developer/apps/usr/palm/applications/$(APP_ID)

CARGO_DIR    := $(if $(CARGO_HOME),$(CARGO_HOME),$(HOME)/.cargo)
REMAP_FLAGS  := --remap-path-prefix=$(CURDIR)=/src --remap-path-prefix=$(realpath $(CURDIR))=/src --remap-path-prefix=$(CARGO_DIR)=/cargo --remap-path-prefix=$(realpath $(CARGO_DIR))=/cargo --remap-path-prefix=$(HOME)=/cargo --remap-path-prefix=$(realpath $(HOME))=/cargo

require_tv_host = $(if $(strip $(TV_HOST)),,$(error TV_HOST is required, e.g. make TV_HOST=root@192.168.1.50 $@))

.PHONY: check test build-desktop run-desktop sysroot builder build build-webos check-abi ipk deploy deploy-opkg deploy-bin launch stop logs mem clean

check:
	cargo check --workspace

test:
	cargo test --workspace

build-desktop:
	RUSTFLAGS="$(strip $(REMAP_FLAGS) $(RUSTFLAGS))" cargo build --release -p $(DESKTOP_PKG) --bin $(DESKTOP_BIN)

run-desktop:
	cargo run --release -p $(DESKTOP_PKG) --bin $(DESKTOP_BIN)

sysroot:
	$(call require_tv_host)
	./scripts/pull-sysroot.sh .sysroot $(TV_HOST)

builder:
	./scripts/build-webos.sh --rebuild-image --check-only

build: build-webos

build-webos:
	./scripts/build-webos.sh

check-abi:
	@readelf -h $(BIN_PATH) | grep -q "soft-float ABI" || (echo "error: not soft-float ABI"; exit 1)
	@readelf -l $(BIN_PATH) | grep -q "/lib/ld-linux.so.3" || (echo "error: wrong dynamic linker"; exit 1)
	@! readelf -V $(BIN_PATH) | grep -qE "GLIBC_2\.(3[2-9]|[4-9][0-9])" || (echo "error: symbol requires glibc > 2.31"; exit 1)
	@echo "abi ok: ELF32 ARMv7 softfp, /lib/ld-linux.so.3, glibc <= 2.31"

ipk: build-webos
	./scripts/package-ipk.py --binary $(BIN_PATH) --app-id $(APP_ID) --version $(APP_VERSION)

deploy: ipk
	$(call require_tv_host)
	$(SCP) $(IPK_PATH) $(TV_HOST):/tmp/$(APP_ID).ipk
	$(SSH) 'rm -rf $(TV_APP_DIR)/bin/$(BIN_NAME) && luna-send -n 1 luna://com.webos.appInstallService/dev/install "{\"id\":\"$(APP_ID)\",\"ipkUrl\":\"/tmp/$(APP_ID).ipk\",\"subscribe\":false}" && for i in $$(seq 1 20); do [ -x $(TV_APP_DIR)/bin/$(BIN_NAME) ] && break; sleep 1; done && rm -f /tmp/$(APP_ID).ipk'

deploy-opkg: ipk
	$(call require_tv_host)
	$(SCP) $(IPK_PATH) $(TV_HOST):/tmp/$(APP_ID).ipk
	$(SSH) 'opkg -f /etc/palm/appinstalld/opkg.conf -o /media/developer/apps install --force-reinstall /tmp/$(APP_ID).ipk && (luna-send -n 1 luna://com.webos.applicationManager/rescan "{}" >/dev/null 2>&1 || true) && rm -f /tmp/$(APP_ID).ipk'

deploy-bin: build-webos
	$(call require_tv_host)
	$(SCP) $(BIN_PATH) $(TV_HOST):$(TV_APP_DIR)/bin/$(BIN_NAME).new
	$(SSH) 'chmod 0755 $(TV_APP_DIR)/bin/$(BIN_NAME).new && mv $(TV_APP_DIR)/bin/$(BIN_NAME).new $(TV_APP_DIR)/bin/$(BIN_NAME)'

launch:
	$(call require_tv_host)
	$(SSH) 'luna-send -n 1 luna://com.webos.applicationManager/launch "{\"id\":\"$(APP_ID)\"}"'

stop:
	$(call require_tv_host)
	$(SSH) 'luna-send -n 1 luna://com.webos.applicationManager/closeByAppId "{\"id\":\"$(APP_ID)\"}"'

logs:
	$(call require_tv_host)
	$(SSH) 'PmLogCtl def beroe debug 2>/dev/null || true; PmLogCtl set beroe debug; tail -F /var/log/messages /var/log/legacy-log | grep --line-buffered -iE "beroe|$(APP_ID)|$(BIN_NAME)|NDL|smp\.api|SegFault"'

mem:
	$(call require_tv_host)
	$(SSH) 'ps -o pid,rss,vsz,comm | grep -E "beroe|starfish-media"'

clean:
	cargo clean
	rm -rf dist
