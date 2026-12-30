#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Generate minimal ARMv7 softfp C symbol-stub shared libraries into .sysroot-stub/.

Used when a device-extracted .sysroot/ is absent (for example on public CI runners)
so cross-linking and ABI checks succeed without proprietary LG webOS libraries.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

STUB_MARKER_FILENAME = ".beroe-stub-sysroot"

# (soname, unversioned/alias symlinks, exported global function symbols)
STUB_LIBRARIES: tuple[tuple[str, tuple[str, ...], tuple[str, ...]], ...] = (
    (
        "libSDL2-2.0.so.0",
        ("libSDL2.so",),
        (
            "SDL_CreateWindow",
            "SDL_DestroyWindow",
            "SDL_GL_CreateContext",
            "SDL_GL_DeleteContext",
            "SDL_GL_GetAttribute",
            "SDL_GL_GetCurrentWindow",
            "SDL_GL_GetDrawableSize",
            "SDL_GL_GetProcAddress",
            "SDL_GL_MakeCurrent",
            "SDL_GL_SetAttribute",
            "SDL_GL_SetSwapInterval",
            "SDL_GL_SwapWindow",
            "SDL_GetError",
            "SDL_Init",
            "SDL_PollEvent",
            "SDL_Quit",
            "SDL_SetHint",
            "SDL_ShowCursor",
            "SDL_StartTextInput",
            "SDL_StopTextInput",
            "SDL_webOSCreateExportedWindow",
            "SDL_webOSCursorVisibility",
            "SDL_webOSDestroyExportedWindow",
            "SDL_webOSSetExportedWindow",
        ),
    ),
    (
        "libGLESv2.so.2",
        ("libGLESv2.so",),
        (
            "glActiveTexture",
            "glAttachShader",
            "glBindAttribLocation",
            "glBindBuffer",
            "glBindFramebuffer",
            "glBindTexture",
            "glBlendEquation",
            "glBlendFuncSeparate",
            "glBufferData",
            "glBufferSubData",
            "glClear",
            "glClearColor",
            "glColorMask",
            "glCompileShader",
            "glCreateProgram",
            "glCreateShader",
            "glDeleteBuffers",
            "glDeleteProgram",
            "glDeleteShader",
            "glDeleteTextures",
            "glDisable",
            "glDisableVertexAttribArray",
            "glDrawElements",
            "glEnable",
            "glEnableVertexAttribArray",
            "glFinish",
            "glFlush",
            "glGenBuffers",
            "glGenTextures",
            "glGetError",
            "glGetIntegerv",
            "glGetProgramInfoLog",
            "glGetProgramiv",
            "glGetShaderInfoLog",
            "glGetShaderiv",
            "glGetString",
            "glGetUniformLocation",
            "glLinkProgram",
            "glPixelStorei",
            "glScissor",
            "glShaderSource",
            "glTexImage2D",
            "glTexParameteri",
            "glTexSubImage2D",
            "glUniform1f",
            "glUniform1i",
            "glUniform2f",
            "glUniform4f",
            "glUseProgram",
            "glVertexAttribPointer",
            "glViewport",
        ),
    ),
    (
        "libEGL.so.1",
        ("libEGL.so",),
        (
            "eglBindAPI",
            "eglChooseConfig",
            "eglCreateContext",
            "eglCreateWindowSurface",
            "eglDestroyContext",
            "eglDestroySurface",
            "eglGetConfigAttrib",
            "eglGetConfigs",
            "eglGetCurrentContext",
            "eglGetCurrentDisplay",
            "eglGetCurrentSurface",
            "eglGetDisplay",
            "eglGetError",
            "eglGetProcAddress",
            "eglInitialize",
            "eglMakeCurrent",
            "eglQueryAPI",
            "eglQueryString",
            "eglSwapBuffers",
            "eglSwapInterval",
            "eglTerminate",
        ),
    ),
    (
        "libNDL_media.so.1",
        ("libNDL_media.so",),
        (
            "NDL_MediaGetCurrentPosition",
            "NDL_MediaGetError",
            "NDL_MediaInit",
            "NDL_MediaLoad",
            "NDL_MediaLoadWithOption",
            "NDL_MediaPause",
            "NDL_MediaPlay",
            "NDL_MediaQuit",
            "NDL_MediaSeek",
            "NDL_MediaSeekTo",
            "NDL_MediaSelectAudioTrack",
            "NDL_MediaSelectTrack",
            "NDL_MediaSetDisplayWindow",
            "NDL_MediaSetPlaybackRate",
            "NDL_MediaSetSubtitleEnable",
            "NDL_MediaSubscribeEvents",
            "NDL_MediaUnload",
        ),
    ),
    (
        "libNDL.so.1",
        ("libNDL.so",),
        (
            "NDL_GetError",
            "NDL_Init",
            "NDL_Quit",
        ),
    ),
    (
        "libNDL_directmedia.so.1",
        ("libNDL_directmedia.so",),
        (
            "NDL_DirectAudioPlay",
            "NDL_DirectMediaGetError",
            "NDL_DirectMediaInit",
            "NDL_DirectMediaLoad",
            "NDL_DirectMediaQuit",
            "NDL_DirectMediaUnload",
            "NDL_DirectVideoPlay",
            "NDL_DirectVideoSetArea",
        ),
    ),
    (
        "libPmLogLib.so.3",
        ("libPmLogLib.so",),
        (
            "PmLogGetContext",
            "PmLogGetContextInline",
            "PmLogMsgV",
            "PmLogPrint_",
            "PmLogString_",
        ),
    ),
    (
        "libluna-service2.so.3",
        ("libluna-service2.so",),
        (
            "LSCall",
            "LSCallCancel",
            "LSCallOneReply",
            "LSErrorFree",
            "LSErrorInit",
            "LSErrorIsSet",
            "LSErrorPrint",
            "LSGmainAttach",
            "LSGmainContextAttach",
            "LSMessageGetPayload",
            "LSMessageRef",
            "LSMessageUnref",
            "LSRegister",
            "LSRegisterApplicationService",
            "LSUnregister",
        ),
    ),
    (
        "libglib-2.0.so.0",
        ("libglib-2.0.so",),
        (
            "g_main_context_default",
            "g_main_context_iteration",
            "g_main_context_new",
            "g_main_context_ref",
            "g_main_context_unref",
            "g_main_loop_new",
            "g_main_loop_quit",
            "g_main_loop_run",
            "g_main_loop_unref",
        ),
    ),
    (
        "libpbnjson_c.so.2",
        ("libpbnjson_c.so",),
        (
            "jdom_parse",
            "jvalue_release",
        ),
    ),
    (
        "libpbnjson_cpp.so.2",
        ("libpbnjson_cpp.so",),
        ("__beroe_pbnjson_cpp_stub",),
    ),
    (
        "libhelpers.so.2",
        ("libhelpers.so",),
        ("HApp_GetCurrentAppID",),
    ),
    (
        "libumedia_api.so.1",
        ("libumedia_api.so",),
        ("__beroe_umedia_api_stub",),
    ),
    (
        "libumedia_api_c.so.1",
        ("libumedia_api_c.so",),
        ("uMediaClient_load",),
    ),
    (
        "libwayland-client.so.0",
        ("libwayland-client.so",),
        (
            "wl_display_connect",
            "wl_display_disconnect",
            "wl_display_dispatch",
            "wl_display_flush",
            "wl_display_roundtrip",
        ),
    ),
    (
        "libwayland-egl.so.1",
        ("libwayland-egl.so",),
        (
            "wl_egl_window_create",
            "wl_egl_window_destroy",
            "wl_egl_window_resize",
        ),
    ),
    (
        "libwayland-cursor.so.0",
        ("libwayland-cursor.so",),
        ("wl_cursor_theme_load",),
    ),
    (
        "libwayland-webos-client.so.1",
        ("libwayland-webos-client.so",),
        ("__beroe_wayland_webos_stub",),
    ),
    (
        "libwayland-starfish-client.so.1",
        ("libwayland-starfish-client.so",),
        ("__beroe_wayland_starfish_stub",),
    ),
)

PKGCONFIG_FILES: tuple[tuple[str, str, str, str, str], ...] = (
    ("sdl2.pc", "sdl2", "SDL2 stub", "2.0.14", "-lSDL2"),
    ("egl.pc", "egl", "EGL stub", "1.5", "-lEGL"),
    ("glesv2.pc", "glesv2", "GLESv2 stub", "3.2", "-lGLESv2"),
    ("glib-2.0.pc", "glib-2.0", "GLib stub", "2.62.6", "-lglib-2.0"),
    ("luna-service2.pc", "luna-service2", "Luna Service 2 stub", "3.21.2", "-lluna-service2"),
    ("PmLogLib.pc", "PmLogLib", "PmLogLib stub", "3.3.0", "-lPmLogLib"),
    ("wayland-client.pc", "wayland-client", "Wayland client stub", "1.18.0", "-lwayland-client"),
    ("wayland-egl.pc", "wayland-egl", "Wayland EGL stub", "18.1.0", "-lwayland-egl"),
)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    repo_root = Path(__file__).resolve().parent.parent
    env_sysroot = os.environ.get("SYSROOT_DIR", "").strip()
    default_out = Path(env_sysroot) if env_sysroot else (repo_root / ".sysroot-stub")

    parser = argparse.ArgumentParser(
        description="Generate ARMv7 softfp C symbol-stub shared libraries for beroe-webos."
    )
    parser.add_argument(
        "out_dir",
        nargs="?",
        type=Path,
        default=default_out,
        help=f"Destination stub sysroot directory (default: {default_out})",
    )
    parser.add_argument(
        "--cc",
        default=os.environ.get("CC_armv7_unknown_linux_gnueabi", "arm-linux-gnueabi-gcc"),
        help="ARMv7 softfp cross C compiler (default: arm-linux-gnueabi-gcc)",
    )
    parser.add_argument(
        "--clean",
        action="store_true",
        help="Remove existing destination directory before generating stubs",
    )
    parser.add_argument(
        "--no-container",
        action="store_true",
        help="Do not fall back to podman/docker if --cc is absent on the host",
    )
    return parser.parse_args(argv)


def detect_container_engine() -> str | None:
    configured = os.environ.get("CONTAINER_ENGINE", "").strip()
    if configured:
        return configured
    for candidate in ("podman", "docker"):
        if shutil.which(candidate):
            return candidate
    return None


def delegate_to_container(repo_root: Path, out_dir: Path, clean: bool) -> int:
    engine = detect_container_engine()
    if not engine:
        print(
            "error: cross-compiler not found on host and neither podman nor docker is available",
            file=sys.stderr,
        )
        return 1

    image = os.environ.get("WEBOS_BUILDER_IMAGE", "beroe-webos-builder:bullseye")
    inspect_rc = subprocess.run(
        [engine, "image", "inspect", image],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    ).returncode
    if inspect_rc != 0:
        print(f"building image '{image}' with {engine}")
        subprocess.run(
            [
                engine,
                "build",
                "-f",
                str(repo_root / "scripts" / "Containerfile.webos"),
                "-t",
                image,
                str(repo_root / "scripts"),
            ],
            check=True,
        )

    run_cmd: list[str] = [
        engine,
        "run",
        "--rm",
        "-v",
        f"{repo_root}:/work",
        "-w",
        "/work",
        "-e",
        "BEROE_IN_CONTAINER=1",
    ]

    if engine == "podman":
        rootless = subprocess.run(
            ["podman", "info", "--format", "{{.Host.Security.Rootless}}"],
            capture_output=True,
            text=True,
            check=False,
        )
        if os.geteuid() != 0 and "true" in rootless.stdout.lower():
            run_cmd.extend(["--userns=keep-id", "--security-opt", "label=disable"])
        else:
            run_cmd.extend(["--security-opt", "label=disable"])
    else:
        run_cmd.extend(["--user", f"{os.geteuid()}:{os.getegid()}"])

    try:
        rel = out_dir.relative_to(repo_root)
        container_out = f"/work/{rel.as_posix()}" if str(rel) != "." else "/work"
    except ValueError:
        out_dir.mkdir(parents=True, exist_ok=True)
        container_out = "/tmp/beroe-stub-sysroot"
        run_cmd.extend(["-v", f"{out_dir}:{container_out}"])

    inner = ["python3", "/work/scripts/gen-stub-sysroot.py", "--no-container"]
    if clean:
        inner.append("--clean")
    inner.append(container_out)

    return subprocess.run(run_cmd + [image] + inner, check=False).returncode


def render_stub_c(soname: str, symbols: tuple[str, ...]) -> str:
    lines = [
        "/* SPDX-License-Identifier: MPL-2.0 */",
        f"/* Auto-generated C symbol stub for {soname}. */",
        "",
    ]
    for sym in symbols:
        lines.append(f'__attribute__((visibility("default"))) int {sym}(void) {{ return 0; }}')
    lines.append("")
    return "\n".join(lines)


def write_symlink(link_path: Path, target_name: str) -> None:
    if link_path.is_symlink() or link_path.exists():
        link_path.unlink()
    link_path.symlink_to(target_name)


def build_stubs(out_dir: Path, cc: str, clean: bool) -> int:
    if (out_dir / "lib" / "libc-2.31.so").is_file() and not (out_dir / STUB_MARKER_FILENAME).exists():
        print(
            f"error: refusing to overwrite device sysroot '{out_dir}' (found lib/libc-2.31.so)",
            file=sys.stderr,
        )
        return 1

    if clean and out_dir.exists():
        shutil.rmtree(out_dir)

    usr_lib = out_dir / "usr" / "lib"
    pkgconfig_dir = usr_lib / "pkgconfig"
    root_lib = out_dir / "lib"

    usr_lib.mkdir(parents=True, exist_ok=True)
    pkgconfig_dir.mkdir(parents=True, exist_ok=True)
    # Keep lib/ present for -L<sysroot>/lib and -Wl,-rpath-link; glibc 2.31 CRT and
    # versioned libc/libpthread/libdl/libm/libgcc_s resolve from libc6-dev-armel-cross.
    root_lib.mkdir(parents=True, exist_ok=True)

    (out_dir / STUB_MARKER_FILENAME).write_text(
        "# Generated by scripts/gen-stub-sysroot.py\n",
        encoding="utf-8",
    )

    with tempfile.TemporaryDirectory(prefix="beroe-stub-") as tmp_str:
        tmp_dir = Path(tmp_str)
        for soname, aliases, symbols in STUB_LIBRARIES:
            c_file = tmp_dir / f"{soname}.c"
            c_file.write_text(render_stub_c(soname, symbols), encoding="utf-8")
            so_path = usr_lib / soname

            cmd = [
                cc,
                "-shared",
                "-fPIC",
                "-nostdlib",
                "-fno-builtin",
                "-march=armv7-a",
                "-mfloat-abi=softfp",
                "-mfpu=neon",
                f"-Wl,-soname,{soname}",
                str(c_file),
                "-o",
                str(so_path),
            ]
            subprocess.run(cmd, check=True)

            for alias in aliases:
                write_symlink(usr_lib / alias, soname)

    for filename, name, description, version, libs_flag in PKGCONFIG_FILES:
        pc_text = (
            "prefix=/usr\n"
            f"libdir={usr_lib.as_posix()}\n"
            "includedir=${prefix}/include\n"
            f"Name: {name}\n"
            f"Description: {description}\n"
            f"Version: {version}\n"
            f"Libs: -L${{libdir}} {libs_flag}\n"
            "Cflags: -I${includedir}\n"
        )
        (pkgconfig_dir / filename).write_text(pc_text, encoding="utf-8")

    print(f"stub sysroot ready: {out_dir} ({len(STUB_LIBRARIES)} stub libraries in usr/lib)")
    return 0


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    repo_root = Path(__file__).resolve().parent.parent
    out_dir = Path(os.path.abspath(str(args.out_dir)))

    if shutil.which(args.cc) is None:
        if args.no_container or os.environ.get("BEROE_IN_CONTAINER") == "1":
            print(f"error: cross-compiler '{args.cc}' not found in PATH", file=sys.stderr)
            return 1
        return delegate_to_container(repo_root=repo_root, out_dir=out_dir, clean=args.clean)

    return build_stubs(out_dir=out_dir, cc=args.cc, clean=args.clean)


if __name__ == "__main__":
    raise SystemExit(main())
