#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Generate PNG packaging assets (icon.png, largeIcon.png, splash.png) for Beroe on webOS."""

from __future__ import annotations

import argparse
import math
import struct
import zlib
from pathlib import Path

BG_DARK = (0x10, 0x10, 0x10)
VIOLET_START = (0xAA, 0x5C, 0xC3)
CYAN_END = (0x00, 0xA4, 0xDC)
CYAN_HIGHLIGHT = (0x3A, 0xBE, 0xEC)

# 4x4 Bayer matrix in [-0.5, 0.5] to dither 8-bit splash gradients.
BAYER_4X4 = (
    (-7.5 / 16.0, 0.5 / 16.0, -5.5 / 16.0, 2.5 / 16.0),
    (4.5 / 16.0, -3.5 / 16.0, 6.5 / 16.0, -1.5 / 16.0),
    (-4.5 / 16.0, 3.5 / 16.0, -6.5 / 16.0, 1.5 / 16.0),
    (7.5 / 16.0, -0.5 / 16.0, 5.5 / 16.0, -2.5 / 16.0),
)


def clamp01(val: float) -> float:
    if val <= 0.0:
        return 0.0
    if val >= 1.0:
        return 1.0
    return val


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    t = clamp01((x - edge0) / (edge1 - edge0))
    return t * t * (3.0 - 2.0 * t)


def sd_rounded_box_uneven(
    px: float,
    py: float,
    bx: float,
    by: float,
    r_tl: float,
    r_tr: float,
    r_bl: float,
    r_br: float,
) -> float:
    if px > 0.0:
        r = r_br if py > 0.0 else r_tr
    else:
        r = r_bl if py > 0.0 else r_tl
    qx = abs(px) - bx + r
    qy = abs(py) - by + r
    out_d = math.hypot(max(qx, 0.0), max(qy, 0.0))
    in_d = min(max(qx, qy), 0.0)
    return out_d + in_d - r


def sd_triangle(
    px: float,
    py: float,
    ax: float,
    ay: float,
    bx: float,
    by: float,
    cx: float,
    cy: float,
) -> float:
    e0x, e0y = bx - ax, by - ay
    e1x, e1y = cx - bx, cy - by
    e2x, e2y = ax - cx, ay - cy

    v0x, v0y = px - ax, py - ay
    v1x, v1y = px - bx, py - by
    v2x, v2y = px - cx, py - cy

    t0 = clamp01((v0x * e0x + v0y * e0y) / (e0x * e0x + e0y * e0y))
    t1 = clamp01((v1x * e1x + v1y * e1y) / (e1x * e1x + e1y * e1y))
    t2 = clamp01((v2x * e2x + v2y * e2y) / (e2x * e2x + e2y * e2y))

    pq0x, pq0y = v0x - e0x * t0, v0y - e0y * t0
    pq1x, pq1y = v1x - e1x * t1, v1y - e1y * t1
    pq2x, pq2y = v2x - e2x * t2, v2y - e2y * t2

    s = 1.0 if (e0x * e2y - e0y * e2x) > 0.0 else -1.0

    min_d2 = min(
        pq0x * pq0x + pq0y * pq0y,
        pq1x * pq1x + pq1y * pq1y,
        pq2x * pq2x + pq2y * pq2y,
    )
    min_c = min(
        s * (v0x * e0y - v0y * e0x),
        s * (v1x * e1y - v1y * e1x),
        s * (v2x * e2y - v2y * e2x),
    )
    sign = -1.0 if min_c > 0.0 else 1.0
    return math.sqrt(min_d2) * sign


def sd_beroe_mark(u: float, v: float) -> float:
    """Signed distance for the Beroe dome ring and play triangle."""
    d_bell = sd_rounded_box_uneven(u, v, 0.62, 0.66, 0.58, 0.58, 0.32, 0.32)
    d_ring = abs(d_bell + 0.090) - 0.090
    d_play = sd_triangle(u - 0.035, v - 0.015, -0.145, -0.185, -0.145, 0.185, 0.195, 0.0) - 0.032
    return min(d_ring, d_play)


def beroe_gradient_rgb(u: float, v: float) -> tuple[float, float, float]:
    raw_t = ((u + 0.62) * 0.50 + (v + 0.66) * 0.56) / 1.35
    t = smoothstep(0.0, 1.0, raw_t)

    r = VIOLET_START[0] + (CYAN_END[0] - VIOLET_START[0]) * t
    g = VIOLET_START[1] + (CYAN_END[1] - VIOLET_START[1]) * t
    b = VIOLET_START[2] + (CYAN_END[2] - VIOLET_START[2]) * t

    crest_boost = 0.14 * clamp01(1.0 - abs(v + 0.42) * 2.4) * (1.0 - 0.35 * t)
    r += (CYAN_HIGHLIGHT[0] - r) * crest_boost
    g += (CYAN_HIGHLIGHT[1] - g) * crest_boost
    b += (CYAN_HIGHLIGHT[2] - b) * crest_boost
    return r, g, b


def sample_mark_coverage(u: float, v: float, inv_scale: float) -> float:
    d_px = sd_beroe_mark(u, v) / inv_scale
    if d_px <= -1.25:
        return 1.0
    if d_px >= 1.25:
        return 0.0

    acc = 0.0
    offsets = (-0.375, -0.125, 0.125, 0.375)
    for oy in offsets:
        vy = v + oy * inv_scale
        for ox in offsets:
            ux = u + ox * inv_scale
            sub_d_px = sd_beroe_mark(ux, vy) / inv_scale
            acc += clamp01(0.5 - sub_d_px)
    return acc / 16.0


def sample_badge_alpha(u_tile: float, v_tile: float, inv_tile_scale: float) -> float:
    d_px = sd_rounded_box_uneven(u_tile, v_tile, 0.96, 0.96, 0.40, 0.40, 0.40, 0.40) / inv_tile_scale
    if d_px <= -1.2:
        return 1.0
    if d_px >= 1.2:
        return 0.0
    acc = 0.0
    offsets = (-0.375, -0.125, 0.125, 0.375)
    for oy in offsets:
        vy = v_tile + oy * inv_tile_scale
        for ox in offsets:
            ux = u_tile + ox * inv_tile_scale
            sub_px = sd_rounded_box_uneven(ux, vy, 0.96, 0.96, 0.40, 0.40, 0.40, 0.40) / inv_tile_scale
            acc += clamp01(0.5 - sub_px)
    return acc / 16.0


def png_chunk(chunk_type: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(chunk_type)
    crc = zlib.crc32(payload, crc) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + chunk_type + payload + struct.pack(">I", crc)


def encode_png(width: int, height: int, color_type: int, raw_scanlines: bytes) -> bytes:
    """Encode an RGB or RGBA PNG containing only IHDR, IDAT, and IEND chunks."""
    ihdr = struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0)
    compressed = zlib.compress(raw_scanlines, level=9)
    return b"".join(
        (
            b"\x89PNG\r\n\x1a\n",
            png_chunk(b"IHDR", ihdr),
            png_chunk(b"IDAT", compressed),
            png_chunk(b"IEND", b""),
        )
    )


def render_icon_rgba(size: int) -> bytes:
    half = size * 0.5
    inv_tile_scale = 1.0 / half
    # Leave margin so webOS launcher tile masks do not clip the glyph.
    mark_radius_px = size * 0.39
    inv_mark_scale = 1.0 / mark_radius_px

    rows = bytearray()
    bg_r, bg_g, bg_b = BG_DARK

    for y in range(size):
        rows.append(0)
        cy_px = (y + 0.5) - half
        v_tile = cy_px * inv_tile_scale
        v_mark = cy_px * inv_mark_scale

        for x in range(size):
            cx_px = (x + 0.5) - half
            u_tile = cx_px * inv_tile_scale
            badge_a = sample_badge_alpha(u_tile, v_tile, inv_tile_scale)
            if badge_a <= 0.0:
                rows.extend((0, 0, 0, 0))
                continue

            u_mark = cx_px * inv_mark_scale
            cov = 0.0
            if abs(u_mark) <= 0.95 and abs(v_mark) <= 0.95:
                cov = sample_mark_coverage(u_mark, v_mark, inv_mark_scale)

            if cov <= 0.0:
                r_out, g_out, b_out = bg_r, bg_g, bg_b
            else:
                mr, mg, mb = beroe_gradient_rgb(u_mark, v_mark)
                r_out = int(round(bg_r + (mr - bg_r) * cov))
                g_out = int(round(bg_g + (mg - bg_g) * cov))
                b_out = int(round(bg_b + (mb - bg_b) * cov))

            a_out = int(round(badge_a * 255.0))
            rows.extend(
                (
                    max(0, min(255, r_out)),
                    max(0, min(255, g_out)),
                    max(0, min(255, b_out)),
                    max(0, min(255, a_out)),
                )
            )

    return encode_png(size, size, 6, bytes(rows))


def render_splash_rgb(width: int = 1920, height: int = 1080) -> bytes:
    cx_center = width * 0.5
    cy_center = height * 0.5

    mark_radius_px = 148.0
    inv_mark_scale = 1.0 / mark_radius_px
    glow_radius_px = 340.0
    glow_r2 = glow_radius_px * glow_radius_px

    x_min = max(0, int(math.floor(cx_center - glow_radius_px - 2)))
    x_max = min(width, int(math.ceil(cx_center + glow_radius_px + 2)))
    y_min = max(0, int(math.floor(cy_center - glow_radius_px - 2)))
    y_max = min(height, int(math.ceil(cy_center + glow_radius_px + 2)))

    bg_pixel = bytes(BG_DARK)
    empty_row = b"\x00" + (bg_pixel * width)
    left_pad = bg_pixel * x_min
    right_pad = bg_pixel * (width - x_max)

    bg_r, bg_g, bg_b = BG_DARK
    scanlines: list[bytes] = []

    for y in range(height):
        if y < y_min or y >= y_max:
            scanlines.append(empty_row)
            continue

        dy = (y + 0.5) - cy_center
        dy2 = dy * dy
        v_mark = dy * inv_mark_scale
        bayer_row = BAYER_4X4[y & 3]

        mid = bytearray()
        for x in range(x_min, x_max):
            dx = (x + 0.5) - cx_center
            dist2 = dx * dx + dy2
            if dist2 >= glow_r2:
                mid.extend(bg_pixel)
                continue

            norm_d = math.sqrt(dist2) / glow_radius_px
            falloff = 1.0 - norm_d
            glow_strength = 0.115 * (falloff * falloff * falloff)
            glow_mix = clamp01(0.5 + 0.45 * (dx / glow_radius_px) + 0.35 * (dy / glow_radius_px))
            gr = VIOLET_START[0] + (CYAN_END[0] - VIOLET_START[0]) * glow_mix
            gg = VIOLET_START[1] + (CYAN_END[1] - VIOLET_START[1]) * glow_mix
            gb = VIOLET_START[2] + (CYAN_END[2] - VIOLET_START[2]) * glow_mix

            base_r = bg_r + (gr - bg_r) * glow_strength
            base_g = bg_g + (gg - bg_g) * glow_strength
            base_b = bg_b + (gb - bg_b) * glow_strength

            u_mark = dx * inv_mark_scale
            cov = 0.0
            if abs(u_mark) <= 0.90 and abs(v_mark) <= 0.90:
                cov = sample_mark_coverage(u_mark, v_mark, inv_mark_scale)

            if cov > 0.0:
                mr, mg, mb = beroe_gradient_rgb(u_mark, v_mark)
                out_r = base_r + (mr - base_r) * cov
                out_g = base_g + (mg - base_g) * cov
                out_b = base_b + (mb - base_b) * cov
            else:
                out_r, out_g, out_b = base_r, base_g, base_b

            dither = bayer_row[x & 3] * (1.0 - cov)
            mid.extend(
                (
                    max(0, min(255, int(round(out_r + dither)))),
                    max(0, min(255, int(round(out_g + dither)))),
                    max(0, min(255, int(round(out_b + dither)))),
                )
            )

        scanlines.append(b"\x00" + left_pad + bytes(mid) + right_pad)

    return encode_png(width, height, 2, b"".join(scanlines))


def main(argv: list[str] | None = None) -> int:
    default_out = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(
        description="Generate PNG packaging assets for Beroe on LG webOS."
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=default_out,
        help=f"Output directory for generated PNGs (default: {default_out})",
    )
    args = parser.parse_args(argv)

    out_dir = args.out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    assets = (
        ("icon.png", render_icon_rgba(80)),
        ("largeIcon.png", render_icon_rgba(130)),
        ("splash.png", render_splash_rgb(1920, 1080)),
    )

    for filename, png_bytes in assets:
        dest = out_dir / filename
        dest.write_bytes(png_bytes)
        print(f"generated {dest} ({len(png_bytes)} bytes)")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
