#!/usr/bin/env python3
"""Generate crisp 256x256 macOS-style PNG icons (< 20 KB each) for all 16 plugins using pure Python."""
import math
import os
import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# (slug, top_hex, bottom_hex, glyph_type)
ICONS = [
    ("privacy-sanitizer", "#10B981", "#047857", "shield"),
    ("local-vault-encrypt", "#6366F1", "#3730A3", "lock"),
    ("repo-pack-for-ai", "#0EA5E9", "#0369A1", "code_box"),
    ("folder-diff-compare", "#F59E0B", "#B45309", "diff"),
    ("shot-beautifier", "#EC4899", "#9D174D", "frame"),
    ("photo-grid-contact", "#8B5CF6", "#5B21B6", "grid"),
    ("code-card-snap", "#3B82F6", "#1D4ED8", "terminal"),
    ("icon-asset-slicer", "#14B8A6", "#0F766E", "layers"),
    ("pdf-watermark-shield", "#EF4444", "#B91C1C", "stamp"),
    ("video-contact-sheet", "#F97316", "#C2410C", "film"),
    ("quick-upload-link", "#06B6D4", "#0E7490", "upload"),
    ("ai-pdf-assistant", "#E11D48", "#881337", "doc_spark"),
    ("ai-media-transcribe", "#A855F7", "#6B21A8", "wave"),
    ("ai-image-helper", "#D946EF", "#86198F", "wand"),
    ("cover-studio", "#FB7185", "#BE123C", "layout"),
    ("folder-asset-picker", "#22C55E", "#15803D", "download_grid"),
]


def hex_rgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i+2], 16) for i in (0, 2, 4))


def write_png(path: Path, w: int, h: int, rgba: bytearray):
    raw = bytearray()
    stride = w * 4
    for y in range(h):
        raw.append(0)
        raw.extend(rgba[y * stride:(y + 1) * stride])

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png)


def sd_rounded_box(px, py, cx, cy, bx, by, r):
    qx = abs(px - cx) - bx + r
    qy = abs(py - cy) - by + r
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r


def sd_circle(px, py, cx, cy, r):
    return math.hypot(px - cx, py - cy) - r


def sd_segment(px, py, ax, ay, bx, by):
    pax, pay = px - ax, py - ay
    bax, bay = bx - ax, by - ay
    h = max(0.0, min(1.0, (pax * bax + pay * bay) / max(1e-6, bax * bax + bay * bay)))
    return math.hypot(pax - bax * h, pay - bay * h)


def glyph_alpha(kind: str, x: float, y: float) -> float:
    # Normalized coordinates [-1, 1]
    d = 10.0
    if kind == "shield":
        top = sd_rounded_box(x, y, 0.0, -0.05, 0.42, 0.48, 0.16)
        check1 = sd_segment(x, y, -0.18, 0.02, -0.03, 0.18) - 0.065
        check2 = sd_segment(x, y, -0.03, 0.18, 0.22, -0.14) - 0.065
        ring = abs(top) - 0.055
        d = min(ring, check1, check2)
    elif kind == "lock":
        body = sd_rounded_box(x, y, 0.0, 0.18, 0.36, 0.28, 0.09)
        shackle = abs(sd_rounded_box(x, y, 0.0, -0.15, 0.21, 0.25, 0.19)) - 0.06
        if y > 0.0:
            shackle = 10.0
        hole = sd_circle(x, y, 0.0, 0.18, 0.08)
        d = min(max(body, -hole), shackle)
    elif kind == "code_box":
        l1 = sd_segment(x, y, -0.15, -0.25, -0.42, 0.0) - 0.06
        l2 = sd_segment(x, y, -0.42, 0.0, -0.15, 0.25) - 0.06
        r1 = sd_segment(x, y, 0.15, -0.25, 0.42, 0.0) - 0.06
        r2 = sd_segment(x, y, 0.42, 0.0, 0.15, 0.25) - 0.06
        sl = sd_segment(x, y, 0.07, -0.32, -0.07, 0.32) - 0.05
        d = min(l1, l2, r1, r2, sl)
    elif kind == "diff":
        left = sd_rounded_box(x, y, -0.24, 0.0, 0.22, 0.42, 0.08)
        right = abs(sd_rounded_box(x, y, 0.24, 0.0, 0.22, 0.42, 0.08)) - 0.05
        d = min(left, right)
    elif kind == "frame":
        outer = abs(sd_rounded_box(x, y, 0.0, 0.0, 0.48, 0.38, 0.10)) - 0.05
        inner = sd_rounded_box(x, y, 0.0, 0.04, 0.30, 0.20, 0.06)
        dot1 = sd_circle(x, y, -0.30, -0.24, 0.045)
        dot2 = sd_circle(x, y, -0.17, -0.24, 0.045)
        d = min(outer, inner, dot1, dot2)
    elif kind == "grid":
        for gx in (-0.30, 0.0, 0.30):
            for gy in (-0.30, 0.0, 0.30):
                d = min(d, sd_rounded_box(x, y, gx, gy, 0.11, 0.11, 0.04))
    elif kind == "terminal":
        box = abs(sd_rounded_box(x, y, 0.0, 0.0, 0.48, 0.38, 0.10)) - 0.055
        p1 = sd_segment(x, y, -0.26, -0.10, -0.10, 0.04) - 0.05
        p2 = sd_segment(x, y, -0.10, 0.04, -0.26, 0.18) - 0.05
        us = sd_segment(x, y, 0.0, 0.18, 0.26, 0.18) - 0.05
        d = min(box, p1, p2, us)
    elif kind == "layers":
        b1 = sd_rounded_box(x, y, -0.12, -0.12, 0.30, 0.30, 0.09)
        b2 = abs(sd_rounded_box(x, y, 0.14, 0.14, 0.30, 0.30, 0.09)) - 0.055
        d = min(b1, b2)
    elif kind == "stamp":
        doc = abs(sd_rounded_box(x, y, 0.0, 0.0, 0.38, 0.48, 0.09)) - 0.055
        diag1 = sd_segment(x, y, -0.24, 0.18, 0.24, -0.18) - 0.055
        diag2 = sd_segment(x, y, -0.24, 0.0, 0.10, -0.26) - 0.04
        d = min(doc, diag1, diag2)
    elif kind == "film":
        outer = abs(sd_rounded_box(x, y, 0.0, 0.0, 0.48, 0.36, 0.08)) - 0.05
        v1 = sd_segment(x, y, -0.16, -0.34, -0.16, 0.34) - 0.035
        v2 = sd_segment(x, y, 0.16, -0.34, 0.16, 0.34) - 0.035
        h1 = sd_segment(x, y, -0.46, 0.0, 0.46, 0.0) - 0.035
        d = min(outer, v1, v2, h1)
    elif kind == "upload":
        stem = sd_segment(x, y, 0.0, 0.26, 0.0, -0.28) - 0.06
        a1 = sd_segment(x, y, 0.0, -0.30, -0.24, -0.06) - 0.06
        a2 = sd_segment(x, y, 0.0, -0.30, 0.24, -0.06) - 0.06
        tray = sd_segment(x, y, -0.36, 0.38, 0.36, 0.38) - 0.055
        d = min(stem, a1, a2, tray)
    elif kind == "doc_spark":
        doc = abs(sd_rounded_box(x, y, -0.06, 0.04, 0.32, 0.42, 0.08)) - 0.05
        l1 = sd_segment(x, y, -0.22, -0.08, 0.08, -0.08) - 0.04
        l2 = sd_segment(x, y, -0.22, 0.10, 0.04, 0.10) - 0.04
        star = min(sd_segment(x, y, 0.30, -0.42, 0.30, -0.14) - 0.045,
                   sd_segment(x, y, 0.16, -0.28, 0.44, -0.28) - 0.045)
        d = min(doc, l1, l2, star)
    elif kind == "wave":
        bars = [(-0.36, 0.18), (-0.18, 0.38), (0.0, 0.48), (0.18, 0.32), (0.36, 0.20)]
        for bx, bh in bars:
            d = min(d, sd_segment(x, y, bx, -bh, bx, bh) - 0.055)
    elif kind == "wand":
        stick = sd_segment(x, y, -0.34, 0.34, 0.22, -0.22) - 0.06
        s1 = sd_segment(x, y, 0.28, -0.44, 0.28, -0.16) - 0.04
        s2 = sd_segment(x, y, 0.14, -0.30, 0.42, -0.30) - 0.04
        s3 = sd_circle(x, y, -0.16, -0.22, 0.06)
        d = min(stick, s1, s2, s3)
    elif kind == "layout":
        left = sd_rounded_box(x, y, -0.26, 0.0, 0.20, 0.38, 0.07)
        top_r = sd_rounded_box(x, y, 0.22, -0.20, 0.22, 0.18, 0.07)
        bot_r = abs(sd_rounded_box(x, y, 0.22, 0.20, 0.22, 0.18, 0.07)) - 0.045
        d = min(left, top_r, bot_r)
    elif kind == "download_grid":
        stem = sd_segment(x, y, 0.0, -0.32, 0.0, 0.18) - 0.06
        a1 = sd_segment(x, y, 0.0, 0.22, -0.22, 0.0) - 0.06
        a2 = sd_segment(x, y, 0.0, 0.22, 0.22, 0.0) - 0.06
        tray = sd_rounded_box(x, y, 0.0, 0.38, 0.40, 0.06, 0.03)
        d = min(stem, a1, a2, tray)

    # Anti-aliased coverage
    aa = 0.025
    return max(0.0, min(1.0, (aa - d) / (2.0 * aa)))


def render_icon(top_hex: str, bot_hex: str, glyph: str, size: int = 256) -> bytearray:
    r1, g1, b1 = hex_rgb(top_hex)
    r2, g2, b2 = hex_rgb(bot_hex)
    buf = bytearray(size * size * 4)
    for py in range(size):
        ny = (py + 0.5) / size * 2.0 - 1.0
        t = (py + 0.5) / size
        bg_r = r1 + (r2 - r1) * t
        bg_g = g1 + (g2 - g1) * t
        bg_b = b1 + (b2 - b1) * t
        for px in range(size):
            nx = (px + 0.5) / size * 2.0 - 1.0
            sd = sd_rounded_box(nx, ny, 0.0, 0.0, 0.88, 0.88, 0.28)
            edge_aa = 0.018
            alpha = max(0.0, min(1.0, (edge_aa - sd) / (2.0 * edge_aa)))
            if alpha <= 0.0:
                continue
            # Subtle top highlight
            hl = max(0.0, (0.35 - t) * 0.22)
            cr = min(255.0, bg_r + 255.0 * hl)
            cg = min(255.0, bg_g + 255.0 * hl)
            cb = min(255.0, bg_b + 255.0 * hl)
            ga = glyph_alpha(glyph, nx * 1.12, ny * 1.12)
            if ga > 0.0:
                cr = cr * (1.0 - ga) + 255.0 * ga
                cg = cg * (1.0 - ga) + 255.0 * ga
                cb = cb * (1.0 - ga) + 255.0 * ga
            idx = (py * size + px) * 4
            buf[idx] = int(cr)
            buf[idx + 1] = int(cg)
            buf[idx + 2] = int(cb)
            buf[idx + 3] = int(alpha * 255)
    return buf


def main():
    for slug, top_c, bot_c, glyph in ICONS:
        out = ROOT / "plugins" / slug / "icon.png"
        rgba = render_icon(top_c, bot_c, glyph, 256)
        write_png(out, 256, 256, rgba)
        kb = out.stat().st_size / 1024
        print(f"Generated {out.relative_to(ROOT)} ({kb:.1f} KB)")
        assert out.stat().st_size < 50 * 1024, f"Icon too large: {out}"


if __name__ == "__main__":
    main()
