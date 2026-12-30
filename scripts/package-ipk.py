#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""LG webOS .ipk (ar + control.tar.gz + data.tar.gz) packager and manifest updater."""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
import re
import stat
import sys
import tarfile
from pathlib import Path
from typing import Iterable

EXCLUDED_APP_NAMES = {
    "__pycache__",
    ".DS_Store",
    "gen_assets.py",
}

# Compiled into beroe-ui via include_bytes!; omit external copies from .ipk.
EMBEDDED_FONT_FILENAMES = {
    "NotoSans-Regular.ttf",
    "NotoSans-Medium.ttf",
    "NotoSans-Bold.ttf",
}

# Firmware and glibc SONAME prefixes that must never be redistributed inside lib/.
FORBIDDEN_BUNDLED_LIB_PREFIXES = (
    "ld-linux",
    "ld-2.",
    "libc.so",
    "libc-2.",
    "libm.so",
    "libm-2.",
    "libpthread",
    "libdl.so",
    "libdl-2.",
    "librt.so",
    "librt-2.",
    "libresolv",
    "libnss_",
    "libgcc_s",
    "libstdc++",
    "libNDL",
    "libumedia",
    "libPmLog",
    "libluna-service",
    "libpbnjson",
    "libhelpers",
    "libwayland-webos",
    "libwayland-starfish",
    "libdile_",
    "libgm",
    "libnyx",
    "libstarfish",
    "libEGL.so",
    "libGLESv2",
    "libSDL2",
)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    repo_root = Path(__file__).resolve().parent.parent
    default_bin = repo_root / "target" / "armv7-unknown-linux-gnueabi" / "release" / "beroe-webos"
    default_app_dir = repo_root / "packaging" / "webos"
    if not default_app_dir.exists() and (repo_root / "packaging" / "app").exists():
        default_app_dir = repo_root / "packaging" / "app"

    parser = argparse.ArgumentParser(
        description="Package beroe-webos into a webOS .ipk archive and Homebrew manifest."
    )
    parser.add_argument(
        "--binary",
        type=Path,
        default=default_bin,
        help=f"Path to compiled ARMv7 binary (default: {default_bin})",
    )
    parser.add_argument(
        "--app-dir",
        type=Path,
        default=default_app_dir,
        help="Directory containing appinfo.json and app assets (default: packaging/webos)",
    )
    parser.add_argument(
        "--lib-dir",
        type=Path,
        default=None,
        help="Optional directory of redistributable shared libraries (.so*) copied into lib/",
    )
    parser.add_argument(
        "--assets-dir",
        type=Path,
        default=None,
        help="Optional extra runtime assets directory copied into assets/",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=repo_root / "dist",
        help="Output directory for .ipk and .manifest.json (default: dist/)",
    )
    parser.add_argument(
        "--app-id",
        default=None,
        help="Override application ID from appinfo.json (default: org.beroe.app)",
    )
    parser.add_argument(
        "--version",
        default=None,
        help="Override application version from appinfo.json (default: 0.1.0)",
    )
    parser.add_argument(
        "--arch",
        default="arm",
        help="Target opkg architecture field (default: arm)",
    )
    parser.add_argument(
        "--maintainer",
        default=os.environ.get(
            "APP_MAINTAINER",
            "Beroe Contributors <beroe@users.noreply.github.com>",
        ),
        help="Maintainer field in control metadata",
    )
    parser.add_argument(
        "--manifest-template",
        type=Path,
        default=None,
        help="Optional path to template <app_id>.manifest.json",
    )
    parser.add_argument(
        "--ipk-url",
        default=None,
        help="Optional explicit download URL written to manifest ipkUrl",
    )
    return parser.parse_args(argv)


def deterministic_epoch() -> int:
    raw = os.environ.get("SOURCE_DATE_EPOCH", "0")
    try:
        return max(0, int(raw))
    except ValueError:
        return 0


def is_forbidden_bundled_lib(filename: str) -> bool:
    return any(filename.startswith(prefix) for prefix in FORBIDDEN_BUNDLED_LIB_PREFIXES)


def should_skip_app_file(rel_path: Path) -> bool:
    for part in rel_path.parts:
        if part in EXCLUDED_APP_NAMES or part.startswith("."):
            return True
    name = rel_path.name
    if name in EMBEDDED_FONT_FILENAMES:
        return True
    if (
        name.endswith(".manifest.json")
        or name.endswith(".yml")
        or name.endswith(".yaml")
        or name.endswith(".pyc")
        or name.endswith(".pyo")
    ):
        return True
    if len(rel_path.parts) == 1 and name.endswith(".py"):
        return True
    return False


def add_tar_dir(tf: tarfile.TarFile, arcname: str, mtime: int, mode: int = 0o755) -> None:
    ti = tarfile.TarInfo(name=arcname)
    ti.type = tarfile.DIRTYPE
    ti.mode = mode
    ti.uid = 0
    ti.gid = 0
    ti.uname = "root"
    ti.gname = "root"
    ti.mtime = mtime
    ti.size = 0
    tf.addfile(ti)


def add_tar_bytes(tf: tarfile.TarFile, arcname: str, payload: bytes, mode: int, mtime: int) -> None:
    ti = tarfile.TarInfo(name=arcname)
    ti.type = tarfile.REGTYPE
    ti.mode = mode
    ti.uid = 0
    ti.gid = 0
    ti.uname = "root"
    ti.gname = "root"
    ti.mtime = mtime
    ti.size = len(payload)
    tf.addfile(ti, io.BytesIO(payload))


def add_tar_symlink(tf: tarfile.TarFile, arcname: str, linkname: str, mtime: int) -> None:
    ti = tarfile.TarInfo(name=arcname)
    ti.type = tarfile.SYMTYPE
    ti.mode = 0o777
    ti.uid = 0
    ti.gid = 0
    ti.uname = "root"
    ti.gname = "root"
    ti.mtime = mtime
    ti.linkname = linkname
    tf.addfile(ti)


def gzip_deterministic(raw_tar: bytes, mtime: int) -> bytes:
    out = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=out, compresslevel=9, mtime=mtime) as gz:
        gz.write(raw_tar)
    return out.getvalue()


def build_ar_archive(members: Iterable[tuple[str, bytes]], mtime: int) -> bytes:
    buf = io.BytesIO()
    buf.write(b"!<arch>\n")
    for name, data in members:
        if len(name) > 16:
            raise ValueError(f"ar member name exceeds 16 bytes: {name!r}")
        header = (
            f"{name:<16}"
            f"{mtime:<12d}"
            f"{0:<6d}"
            f"{0:<6d}"
            f"{0o100644:<8o}"
            f"{len(data):<10d}"
            "`\n"
        ).encode("ascii")
        if len(header) != 60:
            raise AssertionError(f"invalid ar header length {len(header)}")
        buf.write(header)
        buf.write(data)
        if len(data) % 2 == 1:
            buf.write(b"\n")
    return buf.getvalue()


def load_or_default_appinfo(app_dir: Path, override_id: str | None, override_ver: str | None) -> dict:
    appinfo_path = app_dir / "appinfo.json"
    if appinfo_path.is_file():
        appinfo = json.loads(appinfo_path.read_text(encoding="utf-8"))
    else:
        appinfo = {
            "id": override_id or "org.beroe.app",
            "version": override_ver or "0.1.0",
            "vendor": "Beroe Contributors",
            "type": "native",
            "main": "bin/beroe-webos",
            "title": "Beroe",
            "appDescription": "Unofficial native Jellyfin client for LG webOS",
            "icon": "icon.png",
            "largeIcon": "largeIcon.png",
            "splashBackground": "splash.png",
            "bgColor": "#101010",
            "iconColor": "#00a4dc",
            "resolution": "1920x1080",
            "transparent": True,
            "nativeLifeCycleInterfaceVersion": 2,
            "handlesRelaunch": True,
            "supportTouchMode": "full",
            "disableBackHistoryAPI": True,
        }

    if override_id:
        appinfo["id"] = override_id
    if override_ver:
        appinfo["version"] = override_ver

    appinfo.setdefault("id", "org.beroe.app")
    appinfo.setdefault("version", "0.1.0")
    appinfo.setdefault("type", "native")
    appinfo.setdefault("main", "bin/beroe-webos")
    appinfo.setdefault("title", "Beroe")
    appinfo.setdefault("transparent", True)
    return appinfo


def collect_data_tar_gz(
    binary_path: Path,
    app_dir: Path,
    appinfo: dict,
    lib_dir: Path | None,
    assets_dir: Path | None,
    mtime: int,
    repo_root: Path | None = None,
) -> tuple[bytes, int]:
    if repo_root is None:
        repo_root = Path(__file__).resolve().parent.parent

    app_id = appinfo["id"]
    main_rel = Path(appinfo["main"].lstrip("/"))

    created_dirs: set[str] = set()
    added_files: set[str] = set()
    installed_bytes = 0

    raw_tar_io = io.BytesIO()
    with tarfile.open(fileobj=raw_tar_io, mode="w", format=tarfile.USTAR_FORMAT) as tf:

        def ensure_dir(path_obj: Path, leaf_mode: int = 0o755) -> None:
            ancestors: list[Path] = []
            cur = path_obj
            while str(cur) not in ("", "."):
                ancestors.append(cur)
                cur = cur.parent
            if "." not in created_dirs:
                add_tar_dir(tf, "./", mtime)
                created_dirs.add(".")
            for idx, anc in enumerate(reversed(ancestors)):
                key = anc.as_posix()
                if key not in created_dirs:
                    is_leaf = idx == len(ancestors) - 1
                    add_tar_dir(tf, f"./{key}", mtime, leaf_mode if is_leaf else 0o755)
                    created_dirs.add(key)

        def put_bytes(rel_under_app: Path, payload: bytes, mode: int) -> None:
            nonlocal installed_bytes
            full_rel = Path("usr") / "palm" / "applications" / app_id / rel_under_app
            ensure_dir(full_rel.parent)
            arc = f"./{full_rel.as_posix()}"
            if arc in added_files:
                return
            add_tar_bytes(tf, arc, payload, mode, mtime)
            added_files.add(arc)
            installed_bytes += len(payload)

        def put_symlink(rel_under_app: Path, target: str) -> None:
            full_rel = Path("usr") / "palm" / "applications" / app_id / rel_under_app
            ensure_dir(full_rel.parent)
            arc = f"./{full_rel.as_posix()}"
            if arc in added_files:
                return
            add_tar_symlink(tf, arc, target, mtime)
            added_files.add(arc)

        # webOS jailer runs each app under an isolated dynamic UID (prisoner);
        # pre-create writable config/ and cache/ dirs while keeping bin/ 0755 root.
        ensure_dir(Path("usr") / "palm" / "applications" / app_id, 0o777)
        ensure_dir(Path("usr") / "palm" / "applications" / app_id / "config", 0o777)
        ensure_dir(Path("usr") / "palm" / "applications" / app_id / "cache", 0o777)
        ensure_dir(Path("usr") / "palm" / "applications" / app_id / "lib")

        appinfo_bytes = (json.dumps(appinfo, indent=2) + "\n").encode("utf-8")
        put_bytes(Path("appinfo.json"), appinfo_bytes, 0o644)
        put_bytes(main_rel, binary_path.read_bytes(), 0o755)

        for notice_name in ("LICENSE", "THIRD_PARTY_NOTICES.txt"):
            notice_src = repo_root / notice_name
            if notice_src.is_file():
                put_bytes(Path(notice_name), notice_src.read_bytes(), 0o644)

        if app_dir.is_dir():
            for src in sorted(app_dir.rglob("*")):
                rel = src.relative_to(app_dir)
                if rel == Path("appinfo.json") or should_skip_app_file(rel):
                    continue
                if src.is_symlink():
                    put_symlink(rel, os.readlink(src))
                elif src.is_dir():
                    ensure_dir(Path("usr") / "palm" / "applications" / app_id / rel)
                elif src.is_file():
                    st_mode = src.stat().st_mode
                    mode = 0o755 if (st_mode & stat.S_IXUSR) else 0o644
                    put_bytes(rel, src.read_bytes(), mode)

        repo_assets = assets_dir
        if repo_assets is None:
            candidate = repo_root / "assets"
            if candidate.is_dir():
                repo_assets = candidate
        if repo_assets is not None and repo_assets.is_dir():
            for src in sorted(repo_assets.rglob("*")):
                if src.is_dir():
                    continue
                rel_in_assets = src.relative_to(repo_assets)
                if any(part.startswith(".") for part in rel_in_assets.parts):
                    continue
                if src.name in EMBEDDED_FONT_FILENAMES:
                    continue
                if src.is_file():
                    put_bytes(Path("assets") / rel_in_assets, src.read_bytes(), 0o644)

        resolved_lib_dir = lib_dir
        if resolved_lib_dir is None:
            candidate_lib = repo_root / "packaging" / "lib"
            if candidate_lib.is_dir():
                resolved_lib_dir = candidate_lib
        if resolved_lib_dir is not None and resolved_lib_dir.is_dir():
            for src in sorted(resolved_lib_dir.iterdir()):
                if src.name.startswith("."):
                    continue
                if is_forbidden_bundled_lib(src.name):
                    raise ValueError(
                        f"refusing to bundle system/firmware library in .ipk: {src.name}"
                    )
                rel = Path("lib") / src.name
                if src.is_symlink():
                    put_symlink(rel, os.readlink(src))
                elif src.is_file():
                    put_bytes(rel, src.read_bytes(), 0o755)

    return gzip_deterministic(raw_tar_io.getvalue(), mtime), max(1, installed_bytes)


def collect_control_tar_gz(
    app_id: str,
    version: str,
    arch: str,
    maintainer: str,
    installed_bytes: int,
    description: str,
    mtime: int,
) -> bytes:
    control_text = (
        f"Package: {app_id}\n"
        f"Version: {version}\n"
        f"Section: misc\n"
        f"Priority: optional\n"
        f"Architecture: {arch}\n"
        f"Installed-Size: {installed_bytes}\n"
        f"Maintainer: {maintainer}\n"
        f"Description: {description}\n"
        f"webOS-Package-Format-Version: 2\n"
    ).encode("utf-8")

    raw_tar_io = io.BytesIO()
    with tarfile.open(fileobj=raw_tar_io, mode="w", format=tarfile.USTAR_FORMAT) as tf:
        add_tar_dir(tf, "./", mtime)
        add_tar_bytes(tf, "./control", control_text, 0o644, mtime)
    return gzip_deterministic(raw_tar_io.getvalue(), mtime)


def update_manifest_ipk_url(
    existing_url: object,
    old_version: str | None,
    new_version: str,
    ipk_filename: str,
    ipk_url_override: str | None,
) -> str:
    if ipk_url_override:
        return ipk_url_override.strip()

    raw = str(existing_url or "").strip()
    if not raw or "PLACEHOLDER" in raw.upper() or "/" not in raw:
        return ipk_filename

    prefix, _sep, _tail = raw.rpartition("/")
    if old_version and old_version != new_version:
        prefix = prefix.replace(f"/v{old_version}", f"/v{new_version}")
        prefix = prefix.replace(f"/{old_version}", f"/{new_version}")
    else:
        prefix = re.sub(r"/v\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?(?=/|$)", f"/v{new_version}", prefix)
    return f"{prefix}/{ipk_filename}"


def write_homebrew_manifest(
    out_dir: Path,
    app_dir: Path,
    manifest_template: Path | None,
    appinfo: dict,
    ipk_filename: str,
    ipk_sha256: str,
    ipk_size: int,
    ipk_url_override: str | None = None,
) -> Path:
    app_id = appinfo["id"]
    version = appinfo["version"]

    template_path = manifest_template
    if template_path is None:
        candidate = app_dir / f"{app_id}.manifest.json"
        if candidate.is_file():
            template_path = candidate

    old_version: str | None = None
    if template_path is not None and template_path.is_file():
        manifest = json.loads(template_path.read_text(encoding="utf-8"))
        if isinstance(manifest.get("version"), str):
            old_version = manifest["version"]
    else:
        manifest = {
            "id": app_id,
            "version": version,
            "type": appinfo.get("type", "native"),
            "title": appinfo.get("title", "Beroe"),
            "appDescription": appinfo.get(
                "appDescription",
                "Unofficial native Jellyfin client for LG webOS",
            ),
            "iconUri": appinfo.get("icon", "icon.png"),
            "sourceUrl": "https://github.com/LumiWasTaken/beroe",
            "rootRequired": False,
            "ipkUrl": ipk_filename,
            "ipkHash": {"sha256": ipk_sha256},
            "ipkSize": ipk_size,
        }

    manifest["id"] = app_id
    manifest["version"] = version
    manifest["ipkUrl"] = update_manifest_ipk_url(
        manifest.get("ipkUrl"),
        old_version=old_version,
        new_version=version,
        ipk_filename=ipk_filename,
        ipk_url_override=ipk_url_override,
    )

    if isinstance(manifest.get("ipkHash"), dict):
        manifest["ipkHash"]["sha256"] = ipk_sha256
    else:
        manifest["ipkHash"] = {"sha256": ipk_sha256}

    manifest["ipkSize"] = ipk_size

    manifest_out = out_dir / f"{app_id}.manifest.json"
    manifest_out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return manifest_out


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    binary_path = args.binary.resolve()
    if not binary_path.is_file():
        print(f"error: binary not found: '{binary_path}'", file=sys.stderr)
        return 1

    app_dir = args.app_dir.resolve()
    out_dir = args.out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    repo_root = Path(__file__).resolve().parent.parent

    mtime = deterministic_epoch()
    appinfo = load_or_default_appinfo(app_dir, args.app_id, args.version)
    app_id = appinfo["id"]
    version = appinfo["version"]
    description = appinfo.get(
        "appDescription",
        "Unofficial native Jellyfin client for LG webOS",
    )

    try:
        data_tar_gz, installed_bytes = collect_data_tar_gz(
            binary_path=binary_path,
            app_dir=app_dir,
            appinfo=appinfo,
            lib_dir=args.lib_dir.resolve() if args.lib_dir else None,
            assets_dir=args.assets_dir.resolve() if args.assets_dir else None,
            mtime=mtime,
            repo_root=repo_root,
        )
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    control_tar_gz = collect_control_tar_gz(
        app_id=app_id,
        version=version,
        arch=args.arch,
        maintainer=args.maintainer,
        installed_bytes=installed_bytes,
        description=description,
        mtime=mtime,
    )

    ipk_bytes = build_ar_archive(
        [
            ("debian-binary", b"2.0\n"),
            ("control.tar.gz", control_tar_gz),
            ("data.tar.gz", data_tar_gz),
        ],
        mtime=mtime,
    )

    ipk_filename = f"{app_id}_{version}_{args.arch}.ipk"
    ipk_path = out_dir / ipk_filename
    ipk_path.write_bytes(ipk_bytes)

    ipk_sha256 = hashlib.sha256(ipk_bytes).hexdigest()
    manifest_path = write_homebrew_manifest(
        out_dir=out_dir,
        app_dir=app_dir,
        manifest_template=args.manifest_template.resolve() if args.manifest_template else None,
        appinfo=appinfo,
        ipk_filename=ipk_filename,
        ipk_sha256=ipk_sha256,
        ipk_size=len(ipk_bytes),
        ipk_url_override=args.ipk_url,
    )

    print(f"packaged {ipk_path} ({len(ipk_bytes)} bytes, installed={installed_bytes} bytes)")
    print(f"  sha256   : {ipk_sha256}")
    print(f"  manifest : {manifest_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
