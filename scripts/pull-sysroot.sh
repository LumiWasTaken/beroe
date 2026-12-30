#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Pull read-only webOS 5+ (32-bit ARMv7 softfp, glibc 2.31) shared libraries into .sysroot/.
#
# Usage:   ./scripts/pull-sysroot.sh [SYSROOT_DIR] <TV_HOST>
# Example: ./scripts/pull-sysroot.sh .sysroot root@192.168.1.50
# Env:     TV_HOST, SSH_AUTH_SOCK

set -euo pipefail

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  sed -n '3,7p' "$0" | sed 's/^# \{0,1\}//'
  exit 0
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

SYSROOT="${1:-$REPO_ROOT/.sysroot}"
TV_HOST="${2:-${TV_HOST:-}}"

if [[ -z "$TV_HOST" ]]; then
  echo "error: TV_HOST is required (e.g. ./scripts/pull-sysroot.sh .sysroot root@192.168.1.50)" >&2
  exit 1
fi

mkdir -p "$SYSROOT"

echo "pulling webOS sysroot from '$TV_HOST' into '$SYSROOT'"

ssh -o ConnectTimeout=5 "$TV_HOST" '
  tar -cf - \
    /lib/ld-linux.so.3 /lib/ld-2.31.so \
    /lib/libc.so.6 /lib/libc-2.31.so \
    /lib/libm.so.6 /lib/libm-2.31.so \
    /lib/libpthread.so.0 /lib/libpthread-2.31.so \
    /lib/librt.so.1 /lib/librt-2.31.so \
    /lib/libdl.so.2 /lib/libdl-2.31.so \
    /lib/libgcc_s.so.1 \
    /usr/lib/libstdc++.so* \
    /usr/lib/libunwind*.so* \
    /usr/lib/libSDL2-2.0.so* \
    /usr/lib/libEGL.so* /usr/lib/libGLESv2*.so* \
    /usr/lib/libglapi.so* /usr/lib/libgbm.so* /usr/lib/libdrm.so* \
    /usr/lib/libexpat.so* /usr/lib/libffi.so* \
    /usr/lib/libwayland-client.so* /usr/lib/libwayland-server.so* \
    /usr/lib/libwayland-cursor.so* /usr/lib/libwayland-egl.so* \
    /usr/lib/libwayland-webos-client.so* /usr/lib/libwayland-starfish-client.so* \
    /usr/lib/libNDL*.so* /usr/lib/libumedia_api*.so* \
    /usr/lib/libluna-service2.so* /usr/lib/libPmLogLib.so* \
    /usr/lib/libhelpers.so* \
    /usr/lib/libpbnjson_c.so* /usr/lib/libpbnjson_cpp.so* \
    /usr/lib/libglib-2.0.so* \
    /usr/lib/libpcre.so* /usr/lib/libyajl.so* \
    /usr/lib/liburiparser.so* /usr/lib/libgmp.so* \
    2>/dev/null || true
' | tar -xf - -C "$SYSROOT"

mkdir -p "$SYSROOT/usr/lib"
(
  cd "$SYSROOT/usr/lib"
  ln -sf libSDL2-2.0.so.0                libSDL2.so
  ln -sf libEGL.so.1                     libEGL.so
  ln -sf libGLESv2.so.2                  libGLESv2.so
  ln -sf libwayland-client.so.0          libwayland-client.so
  ln -sf libwayland-server.so.0          libwayland-server.so
  ln -sf libwayland-cursor.so.0          libwayland-cursor.so
  ln -sf libwayland-egl.so.1             libwayland-egl.so
  ln -sf libwayland-webos-client.so.1    libwayland-webos-client.so
  ln -sf libwayland-starfish-client.so.1 libwayland-starfish-client.so
  ln -sf libNDL.so.1                     libNDL.so
  ln -sf libNDL_media.so.1               libNDL_media.so
  ln -sf libNDL_directmedia.so.1         libNDL_directmedia.so
  ln -sf libumedia_api.so.1              libumedia_api.so
  ln -sf libumedia_api_c.so.1            libumedia_api_c.so
  ln -sf libluna-service2.so.3           libluna-service2.so
  ln -sf libPmLogLib.so.3                libPmLogLib.so
  ln -sf libhelpers.so.2                 libhelpers.so
  ln -sf libpbnjson_c.so.2               libpbnjson_c.so
  ln -sf libpbnjson_cpp.so.2             libpbnjson_cpp.so
  ln -sf libstdc++.so.6                  libstdc++.so
  ln -sf libglib-2.0.so.0                libglib-2.0.so
)

REQUIRED_LIBS=(
  "lib/ld-linux.so.3"
  "lib/libc-2.31.so"
  "usr/lib/libSDL2-2.0.so.0"
  "usr/lib/libGLESv2.so.2"
  "usr/lib/libEGL.so.1"
  "usr/lib/libNDL_media.so.1"
  "usr/lib/libPmLogLib.so.3"
  "usr/lib/libluna-service2.so.3"
)

for rel in "${REQUIRED_LIBS[@]}"; do
  if [[ ! -e "$SYSROOT/$rel" ]]; then
    echo "error: missing library '$SYSROOT/$rel'" >&2
    exit 1
  fi
done

TOTAL_SIZE="$(du -sh "$SYSROOT" | awk '{print $1}')"
echo "sysroot ready: $SYSROOT ($TOTAL_SIZE)"
