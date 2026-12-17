#!/usr/bin/env python3
"""Generate standard local test fixtures for verifying all 16 Mac Explorer plugins."""
import json
import os
import shutil
import struct
import subprocess
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FIX = ROOT / "test-fixtures"


def write_png(path: Path, w: int, h: int, rgba: bytearray):
    raw = bytearray()
    stride = w * 4
    for y in range(h):
        raw.append(0)
        raw.extend(rgba[y * stride:(y + 1) * stride])

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png)


def make_gradient_png(path: Path, w: int, h: int, c1, c2, stripe_c=None):
    buf = bytearray(w * h * 4)
    for y in range(h):
        ty = y / max(1, h - 1)
        for x in range(w):
            tx = x / max(1, w - 1)
            r = int(c1[0] * (1 - tx) + c2[0] * tx)
            g = int(c1[1] * (1 - ty) + c2[1] * ty)
            b = int(c1[2] * (1 - 0.5 * (tx + ty)) + c2[2] * 0.5 * (tx + ty))
            if stripe_c and (x // 40 + y // 40) % 2 == 0 and 40 < x < w - 40 and 40 < y < h - 40:
                r = (r * 3 + stripe_c[0]) // 4
                g = (g * 3 + stripe_c[1]) // 4
                b = (b * 3 + stripe_c[2]) // 4
            i = (y * w + x) * 4
            buf[i:i + 4] = bytes((r, g, b, 255))
    write_png(path, w, h, buf)


def build_minimal_exif_app1(make="SONY", model="ILCE-7M4", lens="FE 35mm F1.4 GM", dt="2026:12:17 09:30:00", iso=400) -> bytes:
    """Build a valid big-endian TIFF/EXIF APP1 segment with Make, Model, DateTimeOriginal, ISO, FNumber, ExposureTime, FocalLength, LensModel."""
    # Little-endian or Big-endian ("MM" = big-endian)
    entries_ifd0 = []
    entries_exif = []

    extra_data = bytearray()
    # We'll lay out:
    # [0..8] TIFF header: MM, 00 2A, offset=8
    # IFD0 starts at 8
    # To keep offsets clean, build in two passes.
    def ascii_bytes(s: str) -> bytes:
        return s.encode("ascii") + b"\x00"

    ifd0_specs = [
        (0x010F, 2, ascii_bytes(make)),     # Make
        (0x0110, 2, ascii_bytes(model)),    # Model
        (0x0112, 3, struct.pack(">H", 1)),  # Orientation = 1
        (0x0132, 2, ascii_bytes(dt)),       # DateTime
        # ExifIFDPointer (0x8769) added below
    ]
    exif_specs = [
        (0x829A, 5, struct.pack(">II", 1, 250)),   # ExposureTime 1/250
        (0x829D, 5, struct.pack(">II", 14, 10)),   # FNumber f/1.4
        (0x8827, 3, struct.pack(">H", iso)),       # ISOSpeedRatings
        (0x9003, 2, ascii_bytes(dt)),              # DateTimeOriginal
        (0x920A, 5, struct.pack(">II", 35, 1)),    # FocalLength 35mm
        (0xA434, 2, ascii_bytes(lens)),            # LensModel
    ]

    ifd0_count = len(ifd0_specs) + 1
    ifd0_offset = 8
    ifd0_size = 2 + ifd0_count * 12 + 4
    exif_offset = ifd0_offset + ifd0_size
    exif_size = 2 + len(exif_specs) * 12 + 4
    data_cursor = exif_offset + exif_size

    def pack_ifd(specs, extra_entry=None):
        nonlocal data_cursor
        all_specs = list(specs)
        if extra_entry:
            all_specs.append(extra_entry)
        all_specs.sort(key=lambda t: t[0])
        out = bytearray(struct.pack(">H", len(all_specs)))
        for tag, typ, val in all_specs:
            if typ == 2:
                count = len(val)
            elif typ == 3:
                count = len(val) // 2
            elif typ == 4:
                count = len(val) // 4
            elif typ == 5:
                count = len(val) // 8
            else:
                count = len(val)
            if len(val) <= 4:
                out.extend(struct.pack(">HHI", tag, typ, count))
                out.extend(val.ljust(4, b"\x00"))
            else:
                out.extend(struct.pack(">HHII", tag, typ, count, data_cursor))
                extra_data.extend(val)
                data_cursor += len(val)
                if len(val) % 2 == 1:
                    extra_data.append(0)
                    data_cursor += 1
        out.extend(struct.pack(">I", 0))  # next IFD offset = 0
        return bytes(out)

    ifd0_bytes = pack_ifd(ifd0_specs, (0x8769, 4, struct.pack(">I", exif_offset)))
    exif_bytes = pack_ifd(exif_specs)
    tiff = b"MM\x00\x2a" + struct.pack(">I", 8) + ifd0_bytes + exif_bytes + bytes(extra_data)
    payload = b"Exif\x00\x00" + tiff
    return b"\xff\xe1" + struct.pack(">H", len(payload) + 2) + payload


def inject_exif_into_jpeg(jpg_path: Path, make="SONY", model="ILCE-7M4", lens="FE 35mm F1.4 GM", iso=400):
    data = jpg_path.read_bytes()
    assert data[:2] == b"\xff\xd8"
    app1 = build_minimal_exif_app1(make=make, model=model, lens=lens, iso=iso)
    jpg_path.write_bytes(data[:2] + app1 + data[2:])


def make_sample_pdf(path: Path):
    """Generate a clean 2-page PDF with real extractable text (pure Python, zero dependencies)."""
    pages_text = [
        "Mac Explorer Plugin SDK v2.0.3 Verification Document - Page 1. Confidential Contract Draft.",
        "Page 2: Delivery timeline is 30 days. Contact legal@example.com or 13800138000 for review."
    ]
    objs = []

    def add_obj(body: str) -> int:
        objs.append(body)
        return len(objs)

    font_id = add_obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    page_ids = []
    pages_id_placeholder = None

    content_ids = []
    for idx, text in enumerate(pages_text, 1):
        esc = text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
        stream = f"BT /F1 18 Tf 50 740 Td ({esc}) Tj 0 -36 Td (Sample paragraph for PDF tools verification #{idx}.) Tj ET"
        cid = add_obj(f"<< /Length {len(stream)} >>\nstream\n{stream}\nendstream")
        content_ids.append(cid)

    pages_obj_num = len(objs) + 1
    kids = []
    for cid in content_ids:
        pid = pages_obj_num + 1 + len(kids)
        kids.append(pid)

    add_obj(f"<< /Type /Pages /Kids [{' '.join(f'{k} 0 R' for k in kids)}] /Count {len(kids)} >>")
    for cid in content_ids:
        add_obj(
            f"<< /Type /Page /Parent {pages_obj_num} 0 R /MediaBox [0 0 595 842] "
            f"/Resources << /Font << /F1 {font_id} 0 R >> >> /Contents {cid} 0 R >>"
        )
    catalog_id = add_obj(f"<< /Type /Catalog /Pages {pages_obj_num} 0 R >>")

    out = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out.extend(f"{i} 0 obj\n{body}\nendobj\n".encode("latin1"))
    xref_pos = len(out)
    out.extend(f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode("latin1"))
    for off in offsets[1:]:
        out.extend(f"{off:010d} 00000 n \n".encode("latin1"))
    out.extend(f"trailer\n<< /Size {len(objs) + 1} /Root {catalog_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode("latin1"))
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(bytes(out))


def make_sample_video(path: Path):
    """Create a short 4-second 640x360 MP4 test clip (with audio track if ffmpeg is available)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    if shutil.which("ffmpeg"):
        subprocess.run([
            "ffmpeg", "-y", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=15:duration=4",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=4",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest",
            str(path)
        ], check=True)
        return
    # Fallback: use Swift AVFoundation on macOS to synthesize a real valid MP4
    swift_code = r'''
import AVFoundation
import CoreGraphics
import Foundation

let outURL = URL(fileURLWithPath: CommandLine.arguments[1])
try? FileManager.default.removeItem(at: outURL)
let writer = try AVAssetWriter(outputURL: outURL, fileType: .mp4)
let settings: [String: Any] = [
    AVVideoCodecKey: AVVideoCodecType.h264,
    AVVideoWidthKey: 640,
    AVVideoHeightKey: 360
]
let input = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32ARGB,
    kCVPixelBufferWidthKey as String: 640,
    kCVPixelBufferHeightKey as String: 360
])
writer.add(input)
writer.startWriting()
writer.startSession(atSourceTime: .zero)
let colors: [(CGFloat, CGFloat, CGFloat)] = [
    (0.15, 0.45, 0.85), (0.85, 0.25, 0.45), (0.15, 0.72, 0.48), (0.92, 0.58, 0.12)
]
for i in 0..<40 {
    while !input.isReadyForMoreMediaData { Thread.sleep(forTimeInterval: 0.01) }
    var pb: CVPixelBuffer?
    CVPixelBufferCreate(kCFAllocatorDefault, 640, 360, kCVPixelFormatType_32ARGB, nil, &pb)
    if let buf = pb {
        CVPixelBufferLockBaseAddress(buf, [])
        if let ctx = CGContext(data: CVPixelBufferGetBaseAddress(buf), width: 640, height: 360, bitsPerComponent: 8,
                               bytesPerRow: CVPixelBufferGetBytesPerRow(buf), space: CGColorSpaceCreateDeviceRGB(),
                               bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue) {
            let c = colors[(i / 10) % colors.count]
            ctx.setFillColor(red: c.0, green: c.1, blue: c.2, alpha: 1.0)
            ctx.fill(CGRect(x: 0, y: 0, width: 640, height: 360))
            ctx.setFillColor(red: 1, green: 1, blue: 1, alpha: 0.9)
            ctx.fill(CGRect(x: CGFloat(40 + i * 12), y: 140, width: 80, height: 80))
        }
        CVPixelBufferUnlockBaseAddress(buf, [])
        adaptor.append(buf, withPresentationTime: CMTime(value: CMTimeValue(i), timescale: 10))
    }
}
input.markAsFinished()
let sem = DispatchSemaphore(value: 0)
writer.finishWriting { sem.signal() }
sem.wait()
'''
    tmp_swift = FIX / "_make_video.swift"
    tmp_swift.write_text(swift_code)
    try:
        subprocess.run(["swift", str(tmp_swift), str(path)], check=True)
    finally:
        tmp_swift.unlink(missing_ok=True)


def make_sample_wav(path: Path):
    """Create a 2-second 16kHz mono PCM WAV file for audio transcription testing."""
    import math
    sr = 16000
    dur = 2
    n = sr * dur
    pcm = bytearray()
    for i in range(n):
        v = int(12000 * math.sin(2 * math.pi * 440.0 * i / sr))
        pcm.extend(struct.pack("<h", v))
    data_size = len(pcm)
    hdr = struct.pack("<4sI4s4sIHHIIHH4sI", b"RIFF", 36 + data_size, b"WAVE", b"fmt ", 16, 1, 1, sr, sr * 2, 2, 16, b"data", data_size)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(hdr + bytes(pcm))


def main():
    if FIX.exists():
        shutil.rmtree(FIX)
    FIX.mkdir(parents=True)

    # 1. Screenshot & square icon source & cover photo
    make_gradient_png(FIX / "screenshot_demo.png", 960, 600, (30, 41, 59), (56, 189, 248), (248, 250, 252))
    make_gradient_png(FIX / "app_icon_1024.png", 1024, 1024, (16, 185, 129), (59, 130, 246), (255, 255, 255))
    make_gradient_png(FIX / "cover_photo.png", 1200, 800, (244, 63, 94), (99, 102, 241), (255, 237, 213))

    # 2. Photos with real EXIF metadata (convert PNG -> JPG via macOS sips then inject EXIF)
    photos_dir = FIX / "photos"
    photos_dir.mkdir(parents=True)
    specs = [
        ("photo_01_sony.jpg", (239, 68, 68), (245, 158, 11), "SONY", "ILCE-7M4", "FE 35mm F1.4 GM", 200),
        ("photo_02_fuji.jpg", (16, 185, 129), (6, 182, 212), "FUJIFILM", "X-T5", "XF23mmF1.4 R LM WR", 400),
        ("photo_03_leica.jpg", (99, 102, 241), (168, 85, 247), "LEICA CAMERA AG", "LEICA Q3", "SUMMILUX 1:1.7/28 ASPH.", 100),
        ("photo_04_nikon.jpg", (236, 72, 153), (249, 115, 22), "NIKON CORPORATION", "NIKON Z8", "NIKKOR Z 50mm f/1.2 S", 800),
    ]
    for name, c1, c2, mk, md, ln, iso in specs:
        tmp_png = photos_dir / f"{name}.tmp.png"
        jpg = photos_dir / name
        make_gradient_png(tmp_png, 900, 600, c1, c2, (255, 255, 255))
        subprocess.run(["sips", "-s", "format", "jpeg", str(tmp_png), "--out", str(jpg)], check=True, stdout=subprocess.DEVNULL)
        tmp_png.unlink()
        inject_exif_into_jpeg(jpg, mk, md, ln, iso)

    # 3. Sensitive text/log fixture for privacy-sanitizer
    (FIX / "sensitive_log.txt").write_text(
        "2026-12-17 INFO User Alice logged in\n"
        "Phone: 13812345678, Backup: +86-13987654321\n"
        "Email: alice.wang@example.com, ops@company.org\n"
        "ID Card: 11010119900307123X\n"
        "Bank Card: 6222021234567890123\n"
        "OpenAI Key: sk-proj-abc1234567890XYZ9876543210\n"
        "GitHub Token: ghp_1234567890abcdefABCDEF1234567890ab\n"
        "AWS Key: AKIAIOSFODNN7EXAMPLE\n",
        encoding="utf-8",
    )

    # 4. Sample code file for code-card-snap
    (FIX / "hello_plugin.rs").write_text(
        'use macexplorer_plugin_sdk::*;\n\n'
        '/// Compute SHA-256 and copy to clipboard.\n'
        'pub fn digest_file(file: &PluginFile) -> Result<String, String> {\n'
        '    let name = file.display_name();\n'
        '    let hex = host::hash_file("sha256", file.effective_path())?;\n'
        '    host::clipboard_write_text(&hex)?;\n'
        '    Ok(format!("{name}: {hex}"))\n'
        '}\n',
        encoding="utf-8",
    )

    # 5. Sample PDF
    make_sample_pdf(FIX / "sample_contract.pdf")

    # 6. Sample Video & Audio
    make_sample_video(FIX / "sample_clip.mp4")
    make_sample_wav(FIX / "sample_voice.wav")

    # 7. Sample Project Folder for repo-pack-for-ai
    proj = FIX / "sample_project"
    (proj / "src").mkdir(parents=True)
    (proj / "node_modules" / "pkg").mkdir(parents=True)
    (proj / ".git").mkdir(parents=True)
    (proj / "README.md").write_text("# Sample Project\n\nA tiny demo repo for AI packing.\n", encoding="utf-8")
    (proj / "src" / "main.rs").write_text("fn main() {\n    println!(\"Hello Mac Explorer!\");\n}\n", encoding="utf-8")
    (proj / "src" / "utils.ts").write_text("export const add = (a: number, b: number) => a + b;\n", encoding="utf-8")
    (proj / "node_modules" / "pkg" / "index.js").write_text("module.exports = 'should be ignored';\n", encoding="utf-8")
    (proj / ".git" / "HEAD").write_text("ref: refs/heads/main\n", encoding="utf-8")

    # 8. Two folders for folder-diff-compare
    fa = FIX / "diff_left"
    fb = FIX / "diff_right"
    (fa / "sub").mkdir(parents=True)
    (fb / "sub").mkdir(parents=True)
    (fa / "same.txt").write_text("identical content\n", encoding="utf-8")
    (fb / "same.txt").write_text("identical content\n", encoding="utf-8")
    (fa / "changed.txt").write_text("version 1\n", encoding="utf-8")
    (fb / "changed.txt").write_text("version 2 updated\n", encoding="utf-8")
    (fa / "only_left.txt").write_text("left only\n", encoding="utf-8")
    (fb / "only_right.txt").write_text("right only\n", encoding="utf-8")
    (fa / "sub" / "nested.json").write_text('{"v":1}\n', encoding="utf-8")
    (fb / "sub" / "nested.json").write_text('{"v":2}\n', encoding="utf-8")

    # 9. Empty target folder for folder-asset-picker
    (FIX / "assets_drop_target").mkdir(parents=True)

    print(f"All fixtures generated in {FIX}")


if __name__ == "__main__":
    main()
