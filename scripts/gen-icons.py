#!/usr/bin/env python3
"""
Generate 16 bespoke, Apple-inspired, clean functional app icons (128x128 PNG, strictly <= 10 KB each)
for all plugins in Mac-Explorer-Plugins.

Renders at 512x512 (4x supersampling) with smooth diagonal gradients, soft top sheen,
layered translucent glass details, and subtle glyph drop shadows, then downsamples with
LANCZOS and optimizes to stay strictly under 10 KB while preserving full alpha transparency.
"""
import io
import math
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
S = 512  # 4x supersampled canvas
OUT = 128  # 2x Retina for 52-64px detail cards and ultra-crisp for 18px context menus
MAX_BYTES = 10 * 1024


def hex_rgb(h: str):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def lerp(a, b, t):
    return a + (b - a) * t


def make_squircle_mask(size: int, margin: int = 18, radius: int = 112) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(mask)
    d.rounded_rectangle([margin, margin, size - margin, size - margin], radius=radius, fill=255)
    return mask


def make_base(top_hex: str, bot_hex: str, glow_hex: str | None = None) -> Image.Image:
    c1 = hex_rgb(top_hex)
    c2 = hex_rgb(bot_hex)
    # Fast gradient built at 64x64 then smoothly resized to 512x512
    g = Image.new("RGBA", (64, 64))
    px = g.load()
    for y in range(64):
        for x in range(64):
            t = min(1.0, max(0.0, (y * 0.72 + x * 0.28) / 63.0))
            r = int(lerp(c1[0], c2[0], t))
            gr = int(lerp(c1[1], c2[1], t))
            b = int(lerp(c1[2], c2[2], t))
            px[x, y] = (r, gr, b, 255)
    bg = g.resize((S, S), Image.Resampling.BICUBIC)

    # Soft top-left ambient highlight for Apple-like depth
    sheen = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    sd = ImageDraw.Draw(sheen)
    gc = hex_rgb(glow_hex) if glow_hex else (255, 255, 255)
    sd.ellipse([-80, -140, 420, 300], fill=(gc[0], gc[1], gc[2], 62))
    sheen = sheen.filter(ImageFilter.GaussianBlur(58))
    bg = Image.alpha_composite(bg, sheen)

    # Subtle bottom-right depth shade
    shade = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    shd = ImageDraw.Draw(shade)
    shd.ellipse([180, 260, 620, 640], fill=(0, 0, 0, 46))
    shade = shade.filter(ImageFilter.GaussianBlur(64))
    bg = Image.alpha_composite(bg, shade)

    # Subtle inner border highlight
    ring = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    rd = ImageDraw.Draw(ring)
    rd.rounded_rectangle([20, 20, S - 20, S - 20], radius=110, outline=(255, 255, 255, 58), width=4)
    bg = Image.alpha_composite(bg, ring)

    # Clip to squircle
    mask = make_squircle_mask(S, margin=18, radius=112)
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    out.paste(bg, (0, 0), mask)
    return out


def composite_glyph(base: Image.Image, glyph: Image.Image, shadow_alpha: int = 60) -> Image.Image:
    # Soft drop shadow behind white glyph for legibility at 18px
    alpha = glyph.split()[3]
    sh = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    sh.paste((0, 0, 0, shadow_alpha), (0, 12), alpha)
    sh = sh.filter(ImageFilter.GaussianBlur(14))
    res = Image.alpha_composite(base, sh)
    return Image.alpha_composite(res, glyph)


def draw_sparkle(d: ImageDraw.ImageDraw, cx: float, cy: float, r: float, fill=(255, 255, 255, 255)):
    # Crisp 4-point AI star
    k = r * 0.28
    pts = [
        (cx, cy - r),
        (cx + k, cy - k),
        (cx + r, cy),
        (cx + k, cy + k),
        (cx, cy + r),
        (cx - k, cy + k),
        (cx - r, cy),
        (cx - k, cy - k),
    ]
    d.polygon(pts, fill=fill)


def draw_star5(d: ImageDraw.ImageDraw, cx: float, cy: float, r_out: float, r_in: float, fill=(255, 255, 255, 255)):
    pts = []
    for i in range(10):
        ang = -math.pi / 2 + i * math.pi / 5
        r = r_out if i % 2 == 0 else r_in
        pts.append((cx + r * math.cos(ang), cy + r * math.sin(ang)))
    d.polygon(pts, fill=fill)


def draw_shield(d: ImageDraw.ImageDraw, cx, cy, w, h, fill):
    pts = [
        (cx, cy - h * 0.52),
        (cx + w * 0.50, cy - h * 0.32),
        (cx + w * 0.45, cy + h * 0.14),
        (cx + w * 0.24, cy + h * 0.38),
        (cx, cy + h * 0.54),
        (cx - w * 0.24, cy + h * 0.38),
        (cx - w * 0.45, cy + h * 0.14),
        (cx - w * 0.50, cy - h * 0.32),
    ]
    d.polygon(pts, fill=fill)


def render_glyph(slug: str) -> Image.Image:
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    W = (255, 255, 255, 255)
    G1 = (255, 255, 255, 190)
    G2 = (255, 255, 255, 115)

    if slug == "privacy-sanitizer":
        # Shield with clean cutout checkmark + privacy bar
        draw_shield(d, 256, 258, 250, 276, W)
        # Cutout dark-tinted check inside using alpha-clear mask
        m = Image.new("L", (S, S), 0)
        md = ImageDraw.Draw(m)
        md.line([(194, 258), (240, 304), (326, 206)], fill=255, width=30, joint="curve")
        for px, py in [(194, 258), (240, 304), (326, 206)]:
            md.ellipse([px - 15, py - 15, px + 15, py + 15], fill=255)
        a = im.split()[3]
        a = ImageChops.subtract(a, m)
        im.putalpha(a)

    elif slug == "local-vault-encrypt":
        # Stealth Capsule: photo card (mountain) + crisp padlock badge in corner
        d.rounded_rectangle([104, 128, 356, 344], radius=34, fill=G2)
        d.rounded_rectangle([104, 128, 356, 344], radius=34, outline=W, width=16)
        # Minimal mountain & sun inside stealth photo
        d.ellipse([152, 174, 198, 220], fill=W)
        d.polygon([(128, 324), (206, 232), (274, 324)], fill=G1)
        d.polygon([(222, 324), (288, 250), (336, 324)], fill=W)
        # Lock badge bottom-right
        d.rounded_rectangle([258, 252, 412, 404], radius=34, fill=(49, 46, 129, 240))
        d.rounded_rectangle([264, 258, 406, 398], radius=30, outline=W, width=10)
        # Shackle + body
        d.arc([304, 276, 366, 336], 180, 360, fill=W, width=14)
        d.line([(304, 306), (304, 322)], fill=W, width=14)
        d.line([(366, 306), (366, 322)], fill=W, width=14)
        d.rounded_rectangle([294, 318, 376, 376], radius=14, fill=W)

    elif slug == "repo-pack-for-ai":
        # Clean code brackets < /> + AI 4-point sparkle
        lw = 26
        # Left <
        d.line([(186, 190), (112, 266), (186, 342)], fill=W, width=lw, joint="curve")
        # Right >
        d.line([(326, 190), (400, 266), (326, 342)], fill=W, width=lw, joint="curve")
        # Slash /
        d.line([(278, 178), (234, 354)], fill=G1, width=22)
        for pt in [(186, 190), (112, 266), (186, 342), (326, 190), (400, 266), (326, 342)]:
            d.ellipse([pt[0] - lw // 2, pt[1] - lw // 2, pt[0] + lw // 2, pt[1] + lw // 2], fill=W)
        # AI Sparkle top-right
        draw_sparkle(d, 386, 134, 46, W)

    elif slug == "folder-diff-compare":
        # Two crisp side-by-side folder cards + bidirectional diff arrows
        d.rounded_rectangle([96, 144, 236, 372], radius=28, fill=W)
        d.rounded_rectangle([276, 144, 416, 372], radius=28, fill=G2)
        d.rounded_rectangle([276, 144, 416, 372], radius=28, outline=W, width=14)
        # Diff lines on left (tinted) and right (white)
        d.rounded_rectangle([126, 194, 206, 214], radius=10, fill=(234, 88, 12, 210))
        d.rounded_rectangle([126, 240, 190, 260], radius=10, fill=(234, 88, 12, 130))
        d.rounded_rectangle([126, 286, 206, 306], radius=10, fill=(234, 88, 12, 210))
        d.rounded_rectangle([306, 194, 386, 214], radius=10, fill=W)
        d.rounded_rectangle([306, 240, 386, 260], radius=10, fill=W)
        d.rounded_rectangle([306, 286, 362, 306], radius=10, fill=G1)

    elif slug == "shot-beautifier":
        # macOS rounded window card + 3 traffic dots + beauty sparkle
        d.rounded_rectangle([100, 142, 412, 374], radius=32, fill=W)
        # Inner content pane
        d.rounded_rectangle([124, 202, 388, 350], radius=18, fill=(236, 72, 153, 55))
        # Traffic lights
        d.ellipse([132, 162, 154, 184], fill=(239, 68, 68, 235))
        d.ellipse([166, 162, 188, 184], fill=(245, 158, 11, 235))
        d.ellipse([200, 162, 222, 184], fill=(34, 197, 94, 235))
        # Mountain photo motif inside window
        d.polygon([(156, 338), (236, 246), (312, 338)], fill=(139, 92, 246, 160))
        d.polygon([(248, 338), (316, 266), (372, 338)], fill=(236, 72, 153, 180))
        draw_sparkle(d, 392, 124, 46, W)

    elif slug == "photo-grid-contact":
        # Clean 3x3 rounded photo grid
        gap = 20
        cell = 84
        start = (S - (3 * cell + 2 * gap)) // 2
        for r in range(3):
            for c in range(3):
                x0 = start + c * (cell + gap)
                y0 = start + r * (cell + gap)
                fill = W if (r + c) % 2 == 0 else G1
                d.rounded_rectangle([x0, y0, x0 + cell, y0 + cell], radius=20, fill=fill)

    elif slug == "code-card-snap":
        # Sleek dark code card with colored syntax pills
        d.rounded_rectangle([96, 134, 416, 378], radius=34, fill=(15, 23, 42, 210))
        d.rounded_rectangle([96, 134, 416, 378], radius=34, outline=G1, width=10)
        d.ellipse([132, 164, 154, 186], fill=(248, 113, 113, 255))
        d.ellipse([166, 164, 188, 186], fill=(251, 191, 36, 255))
        d.ellipse([200, 164, 222, 186], fill=(74, 222, 128, 255))
        # Syntax code bars
        d.rounded_rectangle([134, 218, 226, 240], radius=11, fill=(56, 189, 248, 255))
        d.rounded_rectangle([244, 218, 356, 240], radius=11, fill=W)
        d.rounded_rectangle([162, 262, 290, 284], radius=11, fill=(192, 132, 252, 255))
        d.rounded_rectangle([308, 262, 374, 284], radius=11, fill=G1)
        d.rounded_rectangle([134, 306, 258, 328], radius=11, fill=(52, 211, 153, 255))

    elif slug == "icon-asset-slicer":
        # Multi-size sliced app icons (1 big + 2 small + 4 tiny)
        d.rounded_rectangle([104, 108, 272, 276], radius=38, fill=W)
        d.rounded_rectangle([296, 108, 408, 220], radius=28, fill=G1)
        d.rounded_rectangle([296, 244, 408, 356], radius=28, fill=G2)
        d.rounded_rectangle([104, 300, 180, 376], radius=20, fill=G1)
        d.rounded_rectangle([196, 300, 272, 376], radius=20, fill=G2)
        # Small center glyph inside large icon
        d.ellipse([156, 160, 220, 224], fill=(6, 182, 212, 220))

    elif slug == "pdf-watermark-shield":
        # Clean document page + bold diagonal watermark stripes + shield seal
        d.rounded_rectangle([126, 98, 366, 406], radius=30, fill=W)
        # Diagonal watermark stripes across page
        wm = Image.new("RGBA", (S, S), (0, 0, 0, 0))
        wd = ImageDraw.Draw(wm)
        wd.line([(146, 276), (344, 162)], fill=(220, 38, 38, 175), width=24)
        wd.line([(146, 344), (344, 230)], fill=(220, 38, 38, 115), width=22)
        wd.line([(146, 208), (280, 130)], fill=(220, 38, 38, 115), width=22)
        page_mask = Image.new("L", (S, S), 0)
        ImageDraw.Draw(page_mask).rounded_rectangle([126, 98, 366, 406], radius=30, fill=255)
        im.paste(Image.alpha_composite(im, wm), (0, 0), page_mask)
        # Mini shield seal bottom-right
        draw_shield(d, 356, 356, 116, 128, (185, 28, 28, 255))
        draw_shield(d, 356, 356, 96, 106, W)

    elif slug == "video-contact-sheet":
        # Filmstrip sprockets + 2x2 video storyboard + play triangle
        d.rounded_rectangle([94, 120, 418, 392], radius=30, fill=G2)
        d.rounded_rectangle([94, 120, 418, 392], radius=30, outline=W, width=14)
        # Sprocket holes top & bottom
        for x in (132, 198, 264, 330):
            d.rounded_rectangle([x, 140, x + 36, 160], radius=6, fill=W)
            d.rounded_rectangle([x, 352, x + 36, 372], radius=6, fill=W)
        # 2x2 frame tiles
        d.rounded_rectangle([124, 180, 246, 254], radius=14, fill=W)
        d.rounded_rectangle([266, 180, 388, 254], radius=14, fill=G1)
        d.rounded_rectangle([124, 268, 246, 334], radius=14, fill=G1)
        d.rounded_rectangle([266, 268, 388, 334], radius=14, fill=W)
        # Center play badge
        d.ellipse([210, 210, 302, 302], fill=(147, 51, 234, 245), outline=W, width=8)
        d.polygon([(242, 234), (242, 278), (280, 256)], fill=W)

    elif slug == "quick-upload-link":
        # Smooth cloud + bold upward arrow
        d.ellipse([112, 214, 252, 354], fill=G1)
        d.ellipse([174, 144, 344, 314], fill=W)
        d.ellipse([268, 204, 404, 340], fill=G1)
        d.rounded_rectangle([172, 254, 344, 354], radius=36, fill=W)
        # Cutout / colored upward arrow in cloud
        ac = (2, 132, 199, 255)
        d.line([(256, 326), (256, 218)], fill=ac, width=26)
        d.line([(212, 260), (256, 214), (300, 260)], fill=ac, width=26, joint="curve")
        for pt in [(256, 326), (212, 260), (256, 214), (300, 260)]:
            d.ellipse([pt[0] - 13, pt[1] - 13, pt[0] + 13, pt[1] + 13], fill=ac)

    elif slug == "ai-pdf-assistant":
        # Clean document page + text lines + glowing AI sparkle
        d.rounded_rectangle([118, 102, 354, 408], radius=32, fill=W)
        d.rounded_rectangle([156, 162, 272, 184], radius=11, fill=(225, 29, 72, 210))
        d.rounded_rectangle([156, 216, 314, 236], radius=10, fill=(148, 163, 184, 170))
        d.rounded_rectangle([156, 262, 296, 282], radius=10, fill=(148, 163, 184, 170))
        d.rounded_rectangle([156, 308, 246, 328], radius=10, fill=(148, 163, 184, 170))
        # Prominent AI badge bottom-right
        d.ellipse([292, 282, 422, 412], fill=(124, 58, 237, 255), outline=W, width=10)
        draw_sparkle(d, 357, 347, 42, W)

    elif slug == "ai-media-transcribe":
        # 5-bar rounded audio waveform + subtitle bars underneath
        bars = [(132, 92), (194, 164), (256, 224), (318, 152), (380, 96)]
        for bx, bh in bars:
            y0 = 216 - bh // 2
            y1 = 216 + bh // 2
            d.rounded_rectangle([bx - 19, y0, bx + 19, y1], radius=19, fill=W)
        # Subtitle caption pills below waveform
        d.rounded_rectangle([136, 352, 284, 376], radius=12, fill=G1)
        d.rounded_rectangle([302, 352, 376, 376], radius=12, fill=G2)

    elif slug == "ai-image-helper":
        # Cutout frame with subtle checkerboard + magic wand & sparkles
        d.rounded_rectangle([104, 118, 356, 370], radius=34, fill=G2)
        d.rounded_rectangle([104, 118, 356, 370], radius=34, outline=W, width=14)
        # Checkerboard squares inside top-left to symbolize transparent cutout
        for r in range(3):
            for c in range(3):
                if (r + c) % 2 == 0:
                    x0 = 132 + c * 40
                    y0 = 146 + r * 40
                    d.rounded_rectangle([x0, y0, x0 + 34, y0 + 34], radius=6, fill=(255, 255, 255, 95))
        # Clean subject silhouette circle + shoulders clipped inside the rounded frame
        subj = Image.new("RGBA", (S, S), (0, 0, 0, 0))
        sd = ImageDraw.Draw(subj)
        sd.ellipse([190, 172, 270, 252], fill=W)
        sd.pieslice([144, 260, 316, 408], 180, 360, fill=W)
        frame_mask = Image.new("L", (S, S), 0)
        ImageDraw.Draw(frame_mask).rounded_rectangle([118, 132, 342, 356], radius=24, fill=255)
        im.paste(Image.alpha_composite(im, subj), (0, 0), frame_mask)
        # Magic AI sparkles
        draw_sparkle(d, 384, 134, 52, W)
        draw_sparkle(d, 396, 226, 26, G1)

    elif slug == "cover-studio":
        # Editorial magazine cover layout: hero poster + typography blocks
        d.rounded_rectangle([118, 96, 394, 416], radius=32, fill=W)
        # Hero art box
        d.rounded_rectangle([144, 124, 368, 286], radius=20, fill=(251, 113, 133, 210))
        d.ellipse([268, 148, 344, 224], fill=(253, 224, 71, 235))
        d.polygon([(144, 286), (232, 186), (324, 286)], fill=(249, 115, 22, 220))
        # Editorial headline & subtitle bars
        d.rounded_rectangle([146, 314, 344, 342], radius=12, fill=(30, 41, 59, 230))
        d.rounded_rectangle([146, 360, 272, 380], radius=10, fill=(100, 116, 139, 180))

    elif slug == "folder-asset-picker":
        # 2x2 geometric icon showcase (circle, 5-point star, triangle, rounded square)
        # Top-left: circle
        d.ellipse([116, 116, 232, 232], fill=W)
        # Top-right: 5-point star
        draw_star5(d, 338, 174, 62, 28, W)
        # Bottom-left: rounded square
        d.rounded_rectangle([120, 278, 228, 386], radius=26, fill=G1)
        # Bottom-right: download circle badge
        d.ellipse([280, 276, 396, 392], fill=W)
        ac = (5, 150, 105, 255)
        d.line([(338, 304), (338, 358)], fill=ac, width=18)
        d.line([(312, 336), (338, 364), (364, 336)], fill=ac, width=18, joint="curve")
        for pt in [(338, 304), (312, 336), (338, 364), (364, 336)]:
            d.ellipse([pt[0] - 9, pt[1] - 9, pt[0] + 9, pt[1] + 9], fill=ac)

    return im


SPECS = [
    ("privacy-sanitizer", "#10B981", "#0F766E", "#A7F3D0"),
    ("local-vault-encrypt", "#4F46E5", "#7C3AED", "#C4B5FD"),
    ("repo-pack-for-ai", "#2563EB", "#1E40AF", "#93C5FD"),
    ("folder-diff-compare", "#F59E0B", "#EA580C", "#FDE68A"),
    ("shot-beautifier", "#EC4899", "#8B5CF6", "#FBCFE8"),
    ("photo-grid-contact", "#F97316", "#E11D48", "#FED7AA"),
    ("code-card-snap", "#334155", "#0F172A", "#94A3B8"),
    ("icon-asset-slicer", "#06B6D4", "#0284C7", "#A5F3FC"),
    ("pdf-watermark-shield", "#EF4444", "#B91C1C", "#FECACA"),
    ("video-contact-sheet", "#9333EA", "#C026D3", "#E9D5FF"),
    ("quick-upload-link", "#0EA5E9", "#2563EB", "#BAE6FD"),
    ("ai-pdf-assistant", "#E11D48", "#7C3AED", "#FDA4AF"),
    ("ai-media-transcribe", "#7C3AED", "#4338CA", "#DDD6FE"),
    ("ai-image-helper", "#14B8A6", "#0284C7", "#99F6E4"),
    ("cover-studio", "#FB7185", "#F59E0B", "#FECDD3"),
    ("folder-asset-picker", "#22C55E", "#059669", "#BBF7D0"),
]


def save_under_10kb(im_512: Image.Image, out_path: Path) -> int:
    # Prefer silky-smooth lossless true-color RGBA PNG (zero gradient banding!) strictly <= 10 KB
    for size in (128, 112, 96, 88, 80, 72, 64):
        resized = im_512.resize((size, size), Image.Resampling.LANCZOS)
        buf = io.BytesIO()
        resized.save(buf, format="PNG", optimize=True, compress_level=9)
        if buf.tell() <= MAX_BYTES:
            out_path.write_bytes(buf.getvalue())
            return buf.tell()
    # Fallback to high-color quantized PNG only if needed
    resized = im_512.resize((96, 96), Image.Resampling.LANCZOS)
    for colors in (256, 192, 128):
        q = resized.quantize(colors=colors, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.FLOYDSTEINBERG)
        buf = io.BytesIO()
        q.save(buf, format="PNG", optimize=True, compress_level=9)
        if buf.tell() <= MAX_BYTES:
            out_path.write_bytes(buf.getvalue())
            return buf.tell()
    raise RuntimeError(f"Failed to compress {out_path} under {MAX_BYTES} bytes")


def main():
    thumbs = []
    for slug, c1, c2, glow in SPECS:
        base = make_base(c1, c2, glow)
        glyph = render_glyph(slug)
        final = composite_glyph(base, glyph)
        out_path = ROOT / "plugins" / slug / "icon.png"
        sz = save_under_10kb(final, out_path)
        assert sz <= MAX_BYTES, f"{slug}: {sz} > {MAX_BYTES}"
        print(f"  ✓ {slug:22s} -> {sz:5d} B ({sz / 1024:.2f} KB)")
        thumbs.append((slug, Image.open(out_path).convert("RGBA")))

    # Also build a 4x4 contact preview in /tmp for quick visual QA
    cell = 160
    sheet = Image.new("RGBA", (cell * 4, cell * 4), (245, 245, 247, 255))
    for i, (_, im) in enumerate(thumbs):
        r, c = divmod(i, 4)
        im_show = im.resize((112, 112), Image.Resampling.LANCZOS)
        sheet.alpha_composite(im_show, (c * cell + 24, r * cell + 24))
    sheet.save("/tmp/plugin_icons_preview.png")
    print("Preview sheet saved to /tmp/plugin_icons_preview.png")


if __name__ == "__main__":
    main()
