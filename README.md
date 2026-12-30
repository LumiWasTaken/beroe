# Beroe

Unofficial native Jellyfin TV client for Linux, Windows, macOS, and LG webOS. Written in Rust with an OpenGL ES 2.0 / OpenGL 2.1+ 10-foot interface, using `libmpv` on desktop and the native Starfish Media Pipeline (`libNDL_media`) on webOS.

See [ARCHITECTURE.md](ARCHITECTURE.md) for crate boundaries, rendering, and media pipeline internals.

## Desktop Build and Run

### Dependencies

- Rust `1.82` or newer
- `SDL2` development headers and `pkg-config`
- `libmpv` (`libmpv.so.2`, `libmpv-2.dll`, or `libmpv.2.dylib`) installed at runtime for video playback

Debian / Ubuntu:

```sh
sudo apt-get install pkg-config libsdl2-dev libgl1-mesa-dev libegl1-mesa-dev libgles2-mesa-dev libwayland-dev libmpv2
```

Fedora:

```sh
sudo dnf install pkgconf-pkg-config SDL2-devel mesa-libGL-devel mesa-libEGL-devel mesa-libGLES-devel mpv-libs
```

macOS (Homebrew):

```sh
brew install pkg-config sdl2 mpv
```

### Build and Run

```sh
make build-desktop
./target/release/beroe
```

CLI options:

```text
-s, --server <URL>          Connect directly to a Jellyfin server URL
-f, --fullscreen            Start in borderless fullscreen mode
-w, --windowed              Start in resizable windowed mode (default: 1280x720)
    --scale <0.25..4.0>     Scale initial logical window dimensions
    --gl-profile <PROFILE>  OpenGL context profile: auto, gl33, or gles2
    --check-mpv             Probe runtime libmpv availability and exit
```

## LG webOS Cross-Build and `.ipk` Install (webOS 5+)

`beroe-webos` compiles to 32-bit ARMv7 `softfp` (`armv7-unknown-linux-gnueabi`, `/lib/ld-linux.so.3`, `glibc <= 2.31`) inside a Debian 11 (`bullseye`) container using Podman or Docker.

1. *(Optional)* Extract a read-only shared library sysroot from a rooted TV over SSH:
   ```sh
   ./scripts/pull-sysroot.sh .sysroot root@192.168.1.50
   ```
   When `.sysroot/` is absent, `scripts/build-webos.sh` runs `scripts/gen-stub-sysroot.py` inside the container to generate minimal C symbol-stub shared libraries in `.sysroot-stub/` without proprietary libraries.

2. Cross-compile, verify ELF ABI (`soft-float ABI`, `GLIBC <= 2.31`), and build `dist/org.beroe.app_0.1.0_arm.ipk`:
   ```sh
   make ipk
   ```

3. Install on a webOS 5+ TV (Homebrew Channel, webOS Dev Manager, `ares-install`, or SSH):
   - With webOS Dev Manager or `ares-install` (no root required):
     ```sh
     ares-install --device tv dist/org.beroe.app_0.1.0_arm.ipk
     ```
   - Over SSH via `com.webos.appInstallService`:
     ```sh
     make TV_HOST=root@192.168.1.50 deploy
     make TV_HOST=root@192.168.1.50 launch
     ```

## Controls

| Action | LG Magic / IR Remote | Desktop Keyboard | Gamepad (SDL2) |
| --- | --- | --- | --- |
| Navigate focus | D-Pad | Arrow keys | D-Pad / Left Stick |
| Select / Confirm | Wheel Click (OK) | `Enter` | `A` |
| Back / Close OSD | `Back` | `Escape` / `Alt+Left` | `B` |
| Play / Pause | `Play` / `Pause` | `Space` / `K` / `P` | `X` |
| Seek back / forward | `Rewind` / `FastForward` | `J` / `L` (or Left/Right in OSD) | `LB` / `RB` |
| Previous / Next item | `Ch Down` / `Ch Up` | `B` / `N` | `-` |
| Subtitles picker | `Green` / Subtitles | `S` / `F2` | `R3` |
| Playback info / OSD | `Info` / `Yellow` | `I` / `F8` / `F3` | `Back` (View) |
| Context / Options | `Red` / `Blue` | `C` / `Menu` / `F1` / `F4` | `Start` / `L3` |
| Search | Search | `/` / `Ctrl+F` | `Y` |
| Home | `-` | `Home` | `Guide` |
| Page up / down | `Ch Up` / `Ch Down` | `PageUp` / `PageDown` | `LT` / `RT` |
| Toggle fullscreen | `-` | `F11` / `Alt+Enter` | `-` |
| Pointer / Scroll | Magic Remote cursor & wheel | Mouse cursor & wheel | `-` |

## License

Licensed under the [Mozilla Public License 2.0](LICENSE) (`MPL-2.0`). Third-party font and library notices are listed in [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt).
