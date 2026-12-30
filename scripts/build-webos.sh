#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Cross-compile beroe-webos (armv7-unknown-linux-gnueabi, softfp, glibc <= 2.31).
# Usage: ./scripts/build-webos.sh [--package] [--check-only] [--direct] [--rebuild-image] [--sysroot <DIR>]
# Env:   SYSROOT_DIR, CONTAINER_ENGINE, WEBOS_BUILDER_IMAGE, WEBOS_CRATE

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

IMAGE="${WEBOS_BUILDER_IMAGE:-beroe-webos-builder:bullseye}"
TARGET="armv7-unknown-linux-gnueabi"
PACKAGE_CRATE="${WEBOS_CRATE:-beroe-webos}"
BIN_PATH="$REPO_ROOT/target/$TARGET/release/$PACKAGE_CRATE"

DO_PACKAGE=0
CHECK_ONLY=0
DIRECT_MODE="${BEROE_IN_CONTAINER:-0}"
REBUILD_IMAGE=0
CLI_SYSROOT="${SYSROOT_DIR:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --package)
      DO_PACKAGE=1
      shift
      ;;
    --check-only)
      CHECK_ONLY=1
      shift
      ;;
    --direct)
      DIRECT_MODE=1
      shift
      ;;
    --rebuild-image)
      REBUILD_IMAGE=1
      shift
      ;;
    --sysroot)
      if [[ $# -lt 2 ]]; then
        echo "error: --sysroot requires a directory argument" >&2
        exit 1
      fi
      CLI_SYSROOT="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '3,5p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      exit 1
      ;;
  esac
done

make_target_rustflags() {
  local sr="$1"
  local extra_remaps="${2:-}"
  printf '%s' \
    "-C link-arg=-mfloat-abi=softfp " \
    "-C link-arg=-mfpu=neon " \
    "-C link-arg=-L${sr}/usr/lib " \
    "-C link-arg=-L${sr}/lib " \
    "-C link-arg=-Wl,-rpath-link,${sr}/usr/lib:${sr}/lib " \
    "-C link-arg=-Wl,--allow-shlib-undefined " \
    '-C link-arg=-Wl,-rpath,$ORIGIN/../lib:$ORIGIN/lib ' \
    "-C link-arg=-Wl,--as-needed " \
    "--remap-path-prefix=/work=/src " \
    "--remap-path-prefix=/opt/cargo=/cargo " \
    "--remap-path-prefix=/tmp/cargo-home=/cargo" \
    "${extra_remaps:+ $extra_remaps}"
}

verify_abi() {
  local bin="$1"
  local readelf_cmd=""

  if command -v readelf >/dev/null 2>&1; then
    readelf_cmd="readelf"
  elif command -v arm-linux-gnueabi-readelf >/dev/null 2>&1; then
    readelf_cmd="arm-linux-gnueabi-readelf"
  else
    echo "error: readelf not found" >&2
    exit 1
  fi

  if [[ ! -f "$bin" ]]; then
    echo "error: binary not found: '$bin'" >&2
    exit 1
  fi

  local hdr interp vers dyn max_glibc needed
  hdr="$("$readelf_cmd" -h "$bin")"
  interp="$("$readelf_cmd" -l "$bin")"
  vers="$("$readelf_cmd" -V "$bin" || true)"
  dyn="$("$readelf_cmd" -d "$bin")"

  if ! grep -q "ELF32" <<<"$hdr" || ! grep -q "ARM" <<<"$hdr"; then
    echo "error: expected 32-bit ARM ELF32:" >&2
    echo "$hdr" >&2
    exit 1
  fi

  if grep -q "hard-float ABI" <<<"$hdr" || ! grep -q "soft-float ABI" <<<"$hdr"; then
    echo "error: expected ARM soft-float (softfp) ABI:" >&2
    echo "$hdr" >&2
    exit 1
  fi

  if ! grep -q "/lib/ld-linux.so.3" <<<"$interp"; then
    echo "error: expected /lib/ld-linux.so.3 interpreter:" >&2
    echo "$interp" >&2
    exit 1
  fi

  if grep -qE "GLIBC_2\.(3[2-9]|[4-9][0-9])" <<<"$vers"; then
    echo "error: binary requires glibc > 2.31:" >&2
    grep -oE "GLIBC_[0-9.]+" <<<"$vers" | sort -uV >&2
    exit 1
  fi

  if ! grep -Fq '$ORIGIN/../lib:$ORIGIN/lib' <<<"$dyn"; then
    echo "error: expected \$ORIGIN/../lib:\$ORIGIN/lib in ELF RPATH/RUNPATH:" >&2
    echo "$dyn" >&2
    exit 1
  fi

  max_glibc="$(grep -oE "GLIBC_[0-9.]+" <<<"$vers" | sort -uV | tail -n1 || echo "none")"
  needed="$("$readelf_cmd" -d "$bin" | awk -F'[][]' '/NEEDED/ {printf "%s%s", sep, $2; sep=", "}' || true)"
  local size_bytes
  size_bytes="$(stat -c%s "$bin" 2>/dev/null || wc -c <"$bin")"

  echo "abi ok: $bin"
  echo "  format      : ELF32 ARMv7 EABI5 softfp"
  echo "  interpreter : /lib/ld-linux.so.3"
  echo "  max glibc   : ${max_glibc:-none} (<= GLIBC_2.31)"
  echo "  dt_needed   : ${needed:-none}"
  echo "  size        : ${size_bytes} bytes"
}

if [[ -n "$CLI_SYSROOT" ]]; then
  ACTIVE_SYSROOT="$(python3 -c 'import os, sys; print(os.path.abspath(sys.argv[1]))' "$CLI_SYSROOT")"
elif [[ -f "$REPO_ROOT/.sysroot/lib/libc-2.31.so" ]]; then
  ACTIVE_SYSROOT="$REPO_ROOT/.sysroot"
else
  ACTIVE_SYSROOT="$REPO_ROOT/.sysroot-stub"
fi

if [[ -f "$ACTIVE_SYSROOT/lib/libc-2.31.so" && ! -f "$ACTIVE_SYSROOT/.beroe-stub-sysroot" ]]; then
  USE_STUB_SYSROOT=0
  echo "sysroot: $ACTIVE_SYSROOT (device sysroot)"
else
  USE_STUB_SYSROOT=1
  echo "sysroot: $ACTIVE_SYSROOT (generated C symbol stubs)"
fi

CARGO_SUBCMD=(build --release --target "$TARGET" -p "$PACKAGE_CRATE")
if [[ "$CHECK_ONLY" -eq 1 ]]; then
  CARGO_SUBCMD=(check --target "$TARGET" -p "$PACKAGE_CRATE")
fi

if [[ "$DIRECT_MODE" == "1" ]]; then
  (
    cd "$REPO_ROOT"
    if [[ "$USE_STUB_SYSROOT" -eq 1 ]]; then
      python3 "$REPO_ROOT/scripts/gen-stub-sysroot.py" --no-container "$ACTIVE_SYSROOT"
    fi
    HOST_CARGO_DIR="${CARGO_HOME:-$HOME/.cargo}"
    REAL_REPO="$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$REPO_ROOT")"
    REAL_CARGO="$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$HOST_CARGO_DIR")"
    REAL_HOME="$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$HOME")"
    DIRECT_REMAPS="--remap-path-prefix=${REPO_ROOT}=/src --remap-path-prefix=${REAL_REPO}=/src --remap-path-prefix=${HOST_CARGO_DIR}=/cargo --remap-path-prefix=${REAL_CARGO}=/cargo --remap-path-prefix=${HOME}=/cargo --remap-path-prefix=${REAL_HOME}=/cargo"
    export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_RUSTFLAGS
    CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_RUSTFLAGS="$(make_target_rustflags "$ACTIVE_SYSROOT" "$DIRECT_REMAPS")"
    export PKG_CONFIG_LIBDIR_armv7_unknown_linux_gnueabi="${ACTIVE_SYSROOT}/usr/lib/pkgconfig:/usr/share/pkgconfig"
    cargo "${CARGO_SUBCMD[@]}"
    if [[ "$CHECK_ONLY" -eq 0 ]] && command -v arm-linux-gnueabi-strip >/dev/null 2>&1; then
      arm-linux-gnueabi-strip --strip-unneeded "$BIN_PATH"
    fi
  )
else
  ENGINE="${CONTAINER_ENGINE:-}"
  if [[ -z "$ENGINE" ]]; then
    if command -v podman >/dev/null 2>&1; then
      ENGINE="podman"
    elif command -v docker >/dev/null 2>&1; then
      ENGINE="docker"
    else
      echo "error: podman or docker required (or pass --direct)" >&2
      exit 1
    fi
  fi

  if [[ "$REBUILD_IMAGE" -eq 1 ]] || ! "$ENGINE" image inspect "$IMAGE" >/dev/null 2>&1; then
    echo "building image '$IMAGE' with $ENGINE"
    "$ENGINE" build -f "$REPO_ROOT/scripts/Containerfile.webos" -t "$IMAGE" "$REPO_ROOT/scripts"
  fi

  RUN_FLAGS=(
    --rm
    -v "$REPO_ROOT:/work"
    -w /work
    -e RUSTUP_HOME=/opt/rustup
    -e CARGO_HOME=/opt/cargo
    -e PATH=/opt/rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
  )

  if [[ "$ACTIVE_SYSROOT" == "$REPO_ROOT" ]]; then
    CONTAINER_SYSROOT="/work"
  elif [[ "$ACTIVE_SYSROOT" == "$REPO_ROOT/"* ]]; then
    CONTAINER_SYSROOT="/work/${ACTIVE_SYSROOT#"$REPO_ROOT/"}"
  else
    mkdir -p "$ACTIVE_SYSROOT"
    CONTAINER_SYSROOT="/tmp/beroe-sysroot"
    RUN_FLAGS+=(-v "$ACTIVE_SYSROOT:$CONTAINER_SYSROOT")
  fi

  TARGET_RUSTFLAGS="$(make_target_rustflags "$CONTAINER_SYSROOT")"
  RUN_FLAGS+=(
    -e "CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_RUSTFLAGS=$TARGET_RUSTFLAGS"
    -e "PKG_CONFIG_LIBDIR_armv7_unknown_linux_gnueabi=${CONTAINER_SYSROOT}/usr/lib/pkgconfig:/usr/share/pkgconfig"
  )

  if [[ "$ENGINE" == "podman" ]]; then
    if [[ "$(id -u)" -ne 0 ]] && podman info --format '{{.Host.Security.Rootless}}' 2>/dev/null | grep -qi "true"; then
      mkdir -p "${TMPDIR:-/tmp}/beroe-cargo-home"
      RUN_FLAGS+=(
        --userns=keep-id
        --security-opt label=disable
        -v "${TMPDIR:-/tmp}/beroe-cargo-home:/opt/cargo"
      )
    else
      RUN_FLAGS+=(
        --security-opt label=disable
        -v beroe-webos-cargo-registry:/opt/cargo/registry
        -v beroe-webos-cargo-git:/opt/cargo/git
      )
    fi
  else
    mkdir -p "${TMPDIR:-/tmp}/beroe-cargo-home"
    RUN_FLAGS+=(
      --user "$(id -u):$(id -g)"
      -v "${TMPDIR:-/tmp}/beroe-cargo-home:/opt/cargo"
    )
  fi

  INNER_CMD=""
  if [[ "$USE_STUB_SYSROOT" -eq 1 ]]; then
    QUOTED_CONTAINER_SYSROOT="$(printf '%q' "$CONTAINER_SYSROOT")"
    INNER_CMD="python3 /work/scripts/gen-stub-sysroot.py --no-container $QUOTED_CONTAINER_SYSROOT && "
  fi
  INNER_CMD="${INNER_CMD}cargo ${CARGO_SUBCMD[*]}"
  if [[ "$CHECK_ONLY" -eq 0 ]]; then
    INNER_CMD="$INNER_CMD && arm-linux-gnueabi-strip --strip-unneeded 'target/$TARGET/release/$PACKAGE_CRATE'"
  fi

  "$ENGINE" run "${RUN_FLAGS[@]}" "$IMAGE" bash -c "$INNER_CMD"
fi

if [[ "$CHECK_ONLY" -eq 0 ]]; then
  verify_abi "$BIN_PATH"
  if [[ "$DO_PACKAGE" -eq 1 ]]; then
    "$REPO_ROOT/scripts/package-ipk.py" --binary "$BIN_PATH"
  fi
fi
