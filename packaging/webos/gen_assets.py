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
CYAN_MID = (0x22, 0x9E, 0xD9)
CYAN_END = (0x00, 0xA4, 0xDC)
CREST_SPECULAR = (0x44, 0xBA, 0xE1)
WORDMARK_RGB = (0xE8, 0xEE, 0xF2)

SUBPIXEL_8 = tuple((-7.0 + 2.0 * i) / 16.0 for i in range(8))


def clamp01(val: float) -> float:
    if val <= 0.0:
        return 0.0
    if val >= 1.0:
        return 1.0
    return val


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    t = clamp01((x - edge0) / (edge1 - edge0))
    return t * t * (3.0 - 2.0 * t)


def cbrt_signed(x: float) -> float:
    if x >= 0.0:
        return x ** (1.0 / 3.0)
    return -((-x) ** (1.0 / 3.0))


def ign_tpdf(x: int, y: int) -> float:
    """2-tap triangular-PDF interleaved gradient noise in [-1.0, 1.0]."""
    u1 = (52.9829189 * ((0.06711056 * x + 0.00583715 * y) % 1.0)) % 1.0
    u2 = (52.9829189 * ((0.06711056 * (x + 17) + 0.00583715 * (y + 31)) % 1.0)) % 1.0
    return u1 - u2


def sd_quad_bezier_dist_t(
    px: float,
    py: float,
    p0x: float,
    p0y: float,
    p1x: float,
    p1y: float,
    p2x: float,
    p2y: float,
) -> tuple[float, float]:
    """Exact Euclidean distance and closest parameter t in [0, 1] to a quadratic Bezier."""
    ax, ay = p1x - p0x, p1y - p0y
    dx, dy = p0x - 2.0 * p1x + p2x, p0y - 2.0 * p1y + p2y
    mx, my = p0x - px, p0y - py

    dd = dx * dx + dy * dy
    if dd < 1e-12:
        aa = ax * ax + ay * ay
        t = 0.0 if aa < 1e-12 else clamp01(-(mx * ax + my * ay) / aa)
        qx = mx + 2.0 * ax * t
        qy = my + 2.0 * ay * t
        return math.hypot(qx, qy), t

    inv_dd = 1.0 / dd
    k2 = (ax * dx + ay * dy) * inv_dd
    k1 = (2.0 * (ax * ax + ay * ay) + mx * dx + my * dy) * inv_dd
    k0 = (mx * ax + my * ay) * inv_dd

    p = k1 / 3.0 - k2 * k2
    q = k2 * k2 * k2 - 0.5 * k2 * k1 + 0.5 * k0
    disc = q * q + p * p * p

    candidates = [0.0, 1.0]
    if disc >= 0.0:
        s = math.sqrt(disc)
        root = cbrt_signed(-q + s) + cbrt_signed(-q - s)
        candidates.append(clamp01(root - k2))
    else:
        r = math.sqrt(-p)
        cos_arg = max(-1.0, min(1.0, -q / (r * r * r)))
        theta = math.acos(cos_arg) / 3.0
        two_pi_3 = 2.0 * math.pi / 3.0
        candidates.append(clamp01(2.0 * r * math.cos(theta) - k2))
        candidates.append(clamp01(2.0 * r * math.cos(theta + two_pi_3) - k2))
        candidates.append(clamp01(2.0 * r * math.cos(theta + 2.0 * two_pi_3) - k2))

    best_d2 = float("inf")
    best_t = 0.0
    for t in candidates:
        qx = mx + (2.0 * ax + dx * t) * t
        qy = my + (2.0 * ay + dy * t) * t
        d2 = qx * qx + qy * qy
        if d2 < best_d2:
            best_d2 = d2
            best_t = t

    for _ in range(2):
        tx = ax + dx * best_t
        ty = ay + dy * best_t
        qx = mx + (2.0 * ax + dx * best_t) * best_t
        qy = my + (2.0 * ay + dy * best_t) * best_t
        f = qx * tx + qy * ty
        df = 2.0 * (tx * tx + ty * ty) + qx * dx + qy * dy
        if abs(df) > 1e-12:
            best_t = clamp01(best_t - f / df)

    qx = mx + (2.0 * ax + dx * best_t) * best_t
    qy = my + (2.0 * ay + dy * best_t) * best_t
    return math.hypot(qx, qy), best_t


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
    """Signed distance for the tapered open-oral Beroe bell arch and play core."""
    au = abs(u)
    dist, t = sd_quad_bezier_dist_t(au, v, 0.00, -0.505, 0.62, -0.505, 0.44, 0.535)
    half_wall = 0.105 - 0.039 * (t * t)
    d_bell = dist - half_wall
    d_play = sd_triangle(u, v, -0.135, -0.090, -0.135, 0.280, 0.195, 0.095) - 0.048
    return min(d_bell, d_play)


def beroe_gradient_rgb(u: float, v: float) -> tuple[float, float, float]:
    raw_t = ((u + 0.56) * 0.46 + (v + 0.61) * 0.58) / 1.24
    t = smoothstep(0.0, 1.0, raw_t)

    if t < 0.52:
        k = t / 0.52
        r = VIOLET_START[0] + (CYAN_MID[0] - VIOLET_START[0]) * k
        g = VIOLET_START[1] + (CYAN_MID[1] - VIOLET_START[1]) * k
        b = VIOLET_START[2] + (CYAN_MID[2] - VIOLET_START[2]) * k
    else:
        k = (t - 0.52) / 0.48
        r = CYAN_MID[0] + (CYAN_END[0] - CYAN_MID[0]) * k
        g = CYAN_MID[1] + (CYAN_END[1] - CYAN_MID[1]) * k
        b = CYAN_MID[2] + (CYAN_END[2] - CYAN_MID[2]) * k

    crest_boost = 0.16 * clamp01(1.0 - abs(v + 0.48) * 2.6) * (1.0 - 0.35 * t)
    r += (CREST_SPECULAR[0] - r) * crest_boost
    g += (CREST_SPECULAR[1] - g) * crest_boost
    b += (CREST_SPECULAR[2] - b) * crest_boost
    return r, g, b


def sample_mark_coverage(u: float, v: float, inv_scale: float) -> float:
    d_px = sd_beroe_mark(u, v) / inv_scale
    if d_px <= -1.35:
        return 1.0
    if d_px >= 1.35:
        return 0.0

    acc = 0.0
    for oy in SUBPIXEL_8:
        vy = v + oy * inv_scale
        for ox in SUBPIXEL_8:
            ux = u + ox * inv_scale
            sub_d_px = sd_beroe_mark(ux, vy) / inv_scale
            acc += clamp01(0.5 - sub_d_px)
    return acc / 64.0


def sd_segment(px: float, py: float, ax: float, ay: float, bx: float, by: float) -> float:
    vx, vy = px - ax, py - ay
    ux, uy = bx - ax, by - ay
    denom = ux * ux + uy * uy
    t = 0.0 if denom < 1e-12 else clamp01((vx * ux + vy * uy) / denom)
    return math.hypot(vx - ux * t, vy - uy * t)


def sd_right_semicircle(px: float, py: float, cx: float, cy: float, radius: float) -> float:
    if px >= cx:
        return abs(math.hypot(px - cx, py - cy) - radius)
    return min(
        math.hypot(px - cx, py - (cy - radius)),
        math.hypot(px - cx, py - (cy + radius)),
    )


def sd_glyph_char(ch: str, gx: float, gy: float) -> float:
    """Centerline distance for geometric uppercase glyphs in BEROE (cap height 26px)."""
    if ch == "B":
        return min(
            sd_segment(gx, gy, -8.25, -13.0, -8.25, 13.0),
            sd_segment(gx, gy, -8.25, -13.0, 0.75, -13.0),
            sd_segment(gx, gy, -8.25, -0.5, 1.50, -0.5),
            sd_segment(gx, gy, -8.25, 13.0, 1.50, 13.0),
            sd_right_semicircle(gx, gy, 0.75, -6.75, 6.25),
            sd_right_semicircle(gx, gy, 1.50, 6.25, 6.75),
        )
    if ch == "E":
        return min(
            sd_segment(gx, gy, -7.5, -13.0, -7.5, 13.0),
            sd_segment(gx, gy, -7.5, -13.0, 7.5, -13.0),
            sd_segment(gx, gy, -7.5, -0.5, 5.5, -0.5),
            sd_segment(gx, gy, -7.5, 13.0, 7.5, 13.0),
        )
    if ch == "R":
        return min(
            sd_segment(gx, gy, -8.25, -13.0, -8.25, 13.0),
            sd_segment(gx, gy, -8.25, -13.0, 1.0, -13.0),
            sd_segment(gx, gy, -8.25, 0.5, 1.0, 0.5),
            sd_right_semicircle(gx, gy, 1.0, -6.25, 6.75),
            sd_segment(gx, gy, 0.5, 0.5, 8.25, 13.0),
        )
    return abs(sd_segment(gx, gy, 0.0, -3.5, 0.0, 3.5) - 9.5)


WORDMARK_LAYOUT: tuple[tuple[str, float, float], ...] = (
    ("B", -66.0, 16.5),
    ("E", -36.5, 15.0),
    ("R", -7.0, 16.5),
    ("O", 25.0, 19.0),
    ("E", 57.5, 15.0),
)


def sd_beroe_wordmark_px(dx: float, dy: float) -> float:
    half_stroke = 2.15
    best = float("inf")
    for ch, cx, w in WORDMARK_LAYOUT:
        if abs(dx - cx) <= w + 6.0:
            d = sd_glyph_char(ch, dx - cx, dy) - half_stroke
            if d < best:
                best = d
    return best


def sample_wordmark_coverage(dx: float, dy: float) -> float:
    if abs(dx) > 78.0 or abs(dy) > 17.5:
        return 0.0
    d = sd_beroe_wordmark_px(dx, dy)
    if d <= -1.35:
        return 1.0
    if d >= 1.35:
        return 0.0
    acc = 0.0
    for oy in SUBPIXEL_8:
        for ox in SUBPIXEL_8:
            acc += clamp01(0.5 - sd_beroe_wordmark_px(dx + ox, dy + oy))
    return acc / 64.0


def png_chunk(chunk_type: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(chunk_type)
    crc = zlib.crc32(payload, crc) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + chunk_type + payload + struct.pack(">I", crc)


def verify_png_chunks(png_bytes: bytes) -> None:
    if png_bytes[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("invalid PNG signature")
    pos = 8
    seen: list[bytes] = []
    while pos < len(png_bytes):
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        ctype = png_bytes[pos + 4 : pos + 8]
        seen.append(ctype)
        pos += 12 + length
    if pos != len(png_bytes) or seen != [b"IHDR", b"IDAT", b"IEND"]:
        raise ValueError(f"unexpected PNG chunk list: {seen}")


def encode_png(width: int, height: int, color_type: int, raw_scanlines: bytes) -> bytes:
    """Encode an RGB or RGBA PNG containing strictly IHDR, IDAT, and IEND chunks."""
    ihdr = struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0)
    compressed = zlib.compress(raw_scanlines, level=9)
    out = b"".join(
        (
            b"\x89PNG\r\n\x1a\n",
            png_chunk(b"IHDR", ihdr),
            png_chunk(b"IDAT", compressed),
            png_chunk(b"IEND", b""),
        )
    )
    verify_png_chunks(out)
    return out


def render_icon_rgba(size: int) -> bytes:
    half = size * 0.5
    mark_radius_px = size * 0.37
    inv_mark_scale = 1.0 / mark_radius_px

    rows = bytearray()
    bg_r, bg_g, bg_b = BG_DARK

    for y in range(size):
        rows.append(0)
        cy_px = (y + 0.5) - half
        v_mark = cy_px * inv_mark_scale

        for x in range(size):
            cx_px = (x + 0.5) - half
            u_mark = cx_px * inv_mark_scale
            cov = 0.0
            if abs(u_mark) <= 0.85 and abs(v_mark) <= 0.85:
                cov = sample_mark_coverage(u_mark, v_mark, inv_mark_scale)

            if cov <= 0.0:
                r_out, g_out, b_out = bg_r, bg_g, bg_b
            else:
                mr, mg, mb = beroe_gradient_rgb(u_mark, v_mark)
                r_out = int(round(bg_r + (mr - bg_r) * cov))
                g_out = int(round(bg_g + (mg - bg_g) * cov))
                b_out = int(round(bg_b + (mb - bg_b) * cov))

            rows.extend(
                (
                    max(0, min(255, r_out)),
                    max(0, min(255, g_out)),
                    max(0, min(255, b_out)),
                    255,
                )
            )

    return encode_png(size, size, 6, bytes(rows))


def render_splash_rgb(width: int = 1920, height: int = 1080) -> bytes:
    cx_center = width * 0.5
    cy_mark = height * 0.5 - 44.0
    cy_word = cy_mark + 160.0

    mark_radius_px = 112.0
    inv_mark_scale = 1.0 / mark_radius_px
    glow_radius_px = 340.0
    glow_r2 = glow_radius_px * glow_radius_px
    inv_two_sigma2 = 1.0 / (2.0 * 110.0 * 110.0)

    x_min = max(0, int(math.floor(cx_center - glow_radius_px - 2)))
    x_max = min(width, int(math.ceil(cx_center + glow_radius_px + 2)))
    y_min = max(0, int(math.floor(cy_mark - glow_radius_px - 2)))
    y_max = min(height, int(math.ceil(max(cy_mark + glow_radius_px, cy_word + 24.0) + 2)))

    bg_pixel = bytes(BG_DARK)
    empty_row = b"\x00" + (bg_pixel * width)
    left_pad = bg_pixel * x_min
    right_pad = bg_pixel * (width - x_max)

    bg_r, bg_g, bg_b = BG_DARK
    wr, wg, wb = WORDMARK_RGB
    scanlines: list[bytes] = []

    for y in range(height):
        if y < y_min or y >= y_max:
            scanlines.append(empty_row)
            continue

        py = y + 0.5
        dy_mark = py - cy_mark
        dy_mark2 = dy_mark * dy_mark
        v_mark = dy_mark * inv_mark_scale
        dy_word = py - cy_word
        in_word_y = abs(dy_word) <= 18.0

        mid = bytearray()
        for x in range(x_min, x_max):
            dx = (x + 0.5) - cx_center
            dist2 = dx * dx + dy_mark2
            word_cov = sample_wordmark_coverage(dx, dy_word) if in_word_y else 0.0

            if dist2 >= glow_r2 and word_cov <= 0.0:
                mid.extend(bg_pixel)
                continue

            if dist2 < glow_r2:
                edge_taper = clamp01((glow_radius_px - math.sqrt(dist2)) / 64.0)
                glow_strength = 0.032 * math.exp(-dist2 * inv_two_sigma2) * edge_taper
                glow_mix = clamp01(0.5 + 0.42 * (dx / glow_radius_px) + 0.35 * (dy_mark / glow_radius_px))
                gr = VIOLET_START[0] + (CYAN_END[0] - VIOLET_START[0]) * glow_mix
                gg = VIOLET_START[1] + (CYAN_END[1] - VIOLET_START[1]) * glow_mix
                gb = VIOLET_START[2] + (CYAN_END[2] - VIOLET_START[2]) * glow_mix
                base_r = bg_r + (gr - bg_r) * glow_strength
                base_g = bg_g + (gg - bg_g) * glow_strength
                base_b = bg_b + (gb - bg_b) * glow_strength
            else:
                base_r, base_g, base_b = float(bg_r), float(bg_g), float(bg_b)

            u_mark = dx * inv_mark_scale
            mark_cov = 0.0
            if abs(u_mark) <= 0.85 and abs(v_mark) <= 0.85:
                mark_cov = sample_mark_coverage(u_mark, v_mark, inv_mark_scale)

            out_r, out_g, out_b = base_r, base_g, base_b
            if mark_cov > 0.0:
                mr, mg, mb = beroe_gradient_rgb(u_mark, v_mark)
                out_r += (mr - out_r) * mark_cov
                out_g += (mg - out_g) * mark_cov
                out_b += (mb - out_b) * mark_cov

            if word_cov > 0.0:
                wa = 0.88 * word_cov
                out_r += (wr - out_r) * wa
                out_g += (wg - out_g) * wa
                out_b += (wb - out_b) * wa

            fg_cov = max(mark_cov, word_cov)
            dither = ign_tpdf(x, y) * (1.0 - fg_cov)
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
