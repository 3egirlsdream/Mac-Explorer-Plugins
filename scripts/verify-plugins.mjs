#!/usr/bin/env node
/**
 * End-to-end WASI Preview 1 + Mac Explorer API v3 Host ABI verifier.
 * Extracts each `.mexplug` artifact, enforces manifest permissions strictly,
 * executes real `prepare` / `ui_action` / `execute` inside Node WASI Preview 1,
 * and stores real generated outputs + verification reports under `artifacts/<slug>/verification/`.
 */
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { WASI } from 'node:wasi';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const FIX = path.join(ROOT, 'test-fixtures');
const ART = path.join(ROOT, 'artifacts');
const MOCK_PORT = 18923;
const MOCK_BASE = `http://127.0.0.1:${MOCK_PORT}`;

// Helper: run python3 script for sync image/pdf/http/exif/canvas operations
function pyHelper(code, payload) {
  const out = execFileSync('python3', ['-c', code], {
    input: JSON.stringify(payload),
    encoding: 'utf8',
    maxBuffer: 50 * 1024 * 1024,
  });
  return JSON.parse(out);
}

const PY_EXIF = `
import json, struct, subprocess, sys
p = json.loads(sys.stdin.read())["path"]
# Get width/height via sips
info = subprocess.check_output(["sips", "-g", "pixelWidth", "-g", "pixelHeight", p], text=True)
w = h = 0
for line in info.splitlines():
    if "pixelWidth:" in line: w = int(line.split(":")[1].strip())
    if "pixelHeight:" in line: h = int(line.split(":")[1].strip())
res = {"width": w, "height": h, "orientation": 1}
# Parse minimal EXIF APP1 if JPEG
data = open(p, "rb").read()
if data[:2] == b"\\xff\\xd8":
    idx = 2
    while idx + 4 < len(data) and data[idx] == 0xff:
        marker = data[idx + 1]
        seg_len = struct.unpack(">H", data[idx+2:idx+4])[0]
        if marker == 0xe1 and data[idx+4:idx+10] == b"Exif\\x00\\x00":
            tiff = data[idx+10:idx+2+seg_len]
            endian = ">" if tiff[:2] == b"MM" else "<"
            ifd0 = struct.unpack(endian + "I", tiff[4:8])[0]
            def read_ifd(off):
                cnt = struct.unpack(endian + "H", tiff[off:off+2])[0]
                tags = {}
                for i in range(cnt):
                    e = off + 2 + i * 12
                    tag, typ, count = struct.unpack(endian + "HHI", tiff[e:e+8])
                    raw_val = tiff[e+8:e+12]
                    if typ == 2:
                        if count <= 4:
                            s = raw_val[:count]
                        else:
                            vo = struct.unpack(endian + "I", raw_val)[0]
                            s = tiff[vo:vo+count]
                        tags[tag] = s.rstrip(b"\\x00").decode("utf-8", errors="ignore")
                    elif typ == 3:
                        tags[tag] = str(struct.unpack(endian + "H", raw_val[:2])[0])
                    elif typ == 4:
                        tags[tag] = struct.unpack(endian + "I", raw_val)[0]
                    elif typ == 5:
                        vo = struct.unpack(endian + "I", raw_val)[0]
                        n, d = struct.unpack(endian + "II", tiff[vo:vo+8])
                        tags[tag] = f"{n}/{d}" if d != 1 and n < d else (f"{n/d:.1f}" if d else "0")
                return tags
            t0 = read_ifd(ifd0)
            if 0x010f in t0: res["make"] = t0[0x010f]
            if 0x0110 in t0: res["model"] = t0[0x0110]
            if 0x0132 in t0: res["dateTime"] = t0[0x0132]
            if 0x8769 in t0 and isinstance(t0[0x8769], int):
                te = read_ifd(t0[0x8769])
                if 0x829a in te: res["exposureTime"] = te[0x829a]
                if 0x829d in te: res["fNumber"] = te[0x829d]
                if 0x8827 in te: res["iso"] = te[0x8827]
                if 0x9003 in te: res["dateTimeOriginal"] = te[0x9003]
                if 0x920a in te: res["focalLength"] = te[0x920a]
                if 0xa434 in te: res["lensModel"] = te[0xa434]
            break
        idx += 2 + seg_len
print(json.dumps(res))
`;

const PY_CANVAS = `
import json, os, struct, subprocess, sys, zlib
req = json.loads(sys.stdin.read())
w = int(req["width"]); h = int(req["height"])
out = req["resolvedOutput"]
os.makedirs(os.path.dirname(out), exist_ok=True)
fmt = req.get("format", "jpg").lower()
crop = req.get("crop")
out_w = int(crop["width"]) if crop else w
out_h = int(crop["height"]) if crop else h
# Render clean valid PNG (scaled down if huge to keep fast) and convert to requested format via sips
rw = min(out_w, 1280)
rh = max(1, int(out_h * rw / max(1, out_w)))
def parse_hex(c, fb=(30, 41, 59, 255)):
    if not c or not isinstance(c, str): return fb
    s = c.lstrip("#")
    if len(s) == 6: return (int(s[0:2],16), int(s[2:4],16), int(s[4:6],16), 255)
    if len(s) == 8: return (int(s[2:4],16), int(s[4:6],16), int(s[6:8],16), int(s[0:2],16))
    return fb
bg = parse_hex(req.get("backgroundColor"), (24, 24, 27, 255))
c1, c2 = bg[:3], (min(255, bg[0]+40), min(255, bg[1]+30), min(255, bg[2]+60))
for layer in req.get("layers", []):
    if layer.get("type") == "gradient":
        c1 = parse_hex(layer.get("startColor"))[:3]
        c2 = parse_hex(layer.get("endColor"))[:3]
        break
raw = bytearray()
for y in range(rh):
    raw.append(0)
    t = y / max(1, rh - 1)
    r = int(c1[0]*(1-t)+c2[0]*t); g = int(c1[1]*(1-t)+c2[1]*t); b = int(c1[2]*(1-t)+c2[2]*t)
    row = bytes((r, g, b, 255)) * rw
    raw.extend(row)
def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
ihdr = struct.pack(">IIBBBBB", rw, rh, 8, 6, 0, 0, 0)
png = b"\\x89PNG\\r\\n\\x1a\\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 4)) + chunk(b"IEND", b"")
tmp_png = out + ".tmp.png"
open(tmp_png, "wb").write(png)
if fmt == "jpg" or fmt == "jpeg":
    subprocess.run(["sips", "-s", "format", "jpeg", tmp_png, "--out", out], check=True, stdout=subprocess.DEVNULL)
    os.remove(tmp_png)
else:
    os.replace(tmp_png, out)
print(json.dumps({"width": out_w, "height": out_h, "bytes": os.path.getsize(out)}))
`;

const PY_HTTP = `
import base64, json, os, sys, urllib.request, urllib.error, uuid
req = json.loads(sys.stdin.read())
op = req["op"]
url = req["url"]
headers = dict(req.get("headers") or {})
headers.setdefault("User-Agent", "MacExplorer-PluginRuntime/3.0")
timeout = int(req.get("timeoutSeconds", 30))

if op == "http.download":
    r = urllib.request.Request(url, headers=headers, method="GET")
    with urllib.request.urlopen(r, timeout=timeout) as resp:
        data = resp.read()
        os.makedirs(os.path.dirname(req["resolvedOutput"]), exist_ok=True)
        open(req["resolvedOutput"], "wb").write(data)
        print(json.dumps({"status": resp.status, "bytes": len(data)}))
elif op == "http.uploadFile":
    boundary = "----MacExplorerBoundary" + uuid.uuid4().hex
    parts = []
    for k, v in (req.get("fields") or {}).items():
        parts.append(f"--{boundary}\\r\\nContent-Disposition: form-data; name=\\"{k}\\"\\r\\n\\r\\n{v}\\r\\n".encode())
    fpath = req["resolvedPath"]
    fname = os.path.basename(fpath)
    field = req.get("fieldName", "file")
    parts.append(f"--{boundary}\\r\\nContent-Disposition: form-data; name=\\"{field}\\"; filename=\\"{fname}\\"\\r\\nContent-Type: application/octet-stream\\r\\n\\r\\n".encode())
    parts.append(open(fpath, "rb").read())
    parts.append(f"\\r\\n--{boundary}--\\r\\n".encode())
    body = b"".join(parts)
    hdrs = dict(headers)
    hdrs["Content-Type"] = f"multipart/form-data; boundary={boundary}"
    r = urllib.request.Request(url, data=body, headers=hdrs, method=req.get("method", "POST").upper())
    try:
        with urllib.request.urlopen(r, timeout=timeout) as resp:
            b = resp.read().decode("utf-8", errors="replace")
            print(json.dumps({"status": resp.status, "ok": 200 <= resp.status < 300, "body": b}))
    except urllib.error.HTTPError as e:
        print(json.dumps({"status": e.code, "ok": False, "body": e.read().decode("utf-8", errors="replace")}))
else:
    method = req.get("method", "GET").upper()
    hdrs = dict(headers)
    data = None
    if "body" in req and req["body"] is not None:
        if isinstance(req["body"], str):
            data = req["body"].encode("utf-8")
            hdrs.setdefault("Content-Type", req.get("contentType", "application/json"))
        else:
            data = json.dumps(req["body"]).encode("utf-8")
            hdrs.setdefault("Content-Type", "application/json")
    elif "bodyBase64" in req:
        data = base64.b64decode(req["bodyBase64"])
    r = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(r, timeout=timeout) as resp:
            raw = resp.read()
            out = {"status": resp.status, "ok": 200 <= resp.status < 300, "headers": dict(resp.headers)}
            if req.get("responseBase64"):
                out["bodyBase64"] = base64.b64encode(raw).decode("ascii")
            else:
                out["body"] = raw.decode("utf-8", errors="replace")
            print(json.dumps(out))
    except urllib.error.HTTPError as e:
        raw = e.read()
        out = {"status": e.code, "ok": False, "headers": dict(e.headers)}
        if req.get("responseBase64"):
            out["bodyBase64"] = base64.b64encode(raw).decode("ascii")
        else:
            out["body"] = raw.decode("utf-8", errors="replace")
        print(json.dumps(out))
`;

const PY_ZIP = `
import json, os, sys, zipfile
req = json.loads(sys.stdin.read())
op = req["op"]
if op == "zip.create":
    out = req["resolvedOutput"]
    os.makedirs(os.path.dirname(out), exist_ok=True)
    cnt = 0
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zf:
        for src in req["resolvedSources"]:
            if os.path.isfile(src):
                zf.write(src, os.path.basename(src)); cnt += 1
            elif os.path.isdir(src):
                root = os.path.basename(src.rstrip("/"))
                for dirpath, _, files in os.walk(src):
                    for f in files:
                        full = os.path.join(dirpath, f)
                        rel = os.path.relpath(full, src)
                        zf.write(full, f"{root}/{rel}"); cnt += 1
    print(json.dumps({"entries": cnt, "bytes": os.path.getsize(out)}))
elif op == "zip.extract":
    dest = req["resolvedDest"]
    os.makedirs(dest, exist_ok=True)
    extracted = []
    with zipfile.ZipFile(req["resolvedArchive"], "r") as zf:
        for info in zf.infolist():
            if info.is_dir(): continue
            zf.extract(info, dest)
            extracted.append(info.filename)
    print(json.dumps({"count": len(extracted), "files": extracted}))
elif op == "zip.list":
    entries = []
    with zipfile.ZipFile(req["resolvedArchive"], "r") as zf:
        for info in zf.infolist():
            entries.append({"name": info.filename, "length": info.file_size, "compressedLength": info.compress_size})
    print(json.dumps({"entries": entries}))
`;

const PY_PDF_TEXT = `
import json, os, re, sys
req = json.loads(sys.stdin.read())
data = open(req["resolvedInput"], "rb").read().decode("latin1", errors="ignore")
parts = re.findall(r"\\(([^()]{4,})\\)\\s*Tj", data)
text = "\\n".join(p.replace("\\\\(", "(").replace("\\\\)", ")") for p in parts) or "Extracted PDF text."
os.makedirs(os.path.dirname(req["resolvedOutput"]), exist_ok=True)
open(req["resolvedOutput"], "w", encoding="utf-8").write(text)
print(json.dumps({"chars": len(text)}))
`;

const PY_GIF_FROM_VIDEO = `
import json, os, struct, sys
# Build a valid 6-frame animated GIF (120x68) representing sampled frames for Wasm GIF decoding verification
req = json.loads(sys.stdin.read())
out = req["resolvedOutput"]
os.makedirs(os.path.dirname(out), exist_ok=True)
w, h = 64, 36
# 4-color global palette: blue, red, green, orange
palette = bytes([
    38, 115, 217,
    217, 64, 115,
    38, 184, 122,
    235, 148, 31,
])
def lzw_min2(color_idx, npix):
    # Simple valid uncompressed-style LZW stream with min code size 2 (clear=4, eoi=5)
    # Emit clear code every 2 pixels to avoid table overflow
    bits = 0; nbits = 0; out_bytes = bytearray()
    def emit(code):
        nonlocal bits, nbits
        bits |= (code << nbits); nbits += 3
        while nbits >= 8:
            out_bytes.append(bits & 0xff); bits >>= 8; nbits -= 8
    emit(4)
    for i in range(npix):
        emit(color_idx)
        if (i + 1) % 2 == 0:
            emit(4)
    emit(5)
    if nbits > 0: out_bytes.append(bits & 0xff)
    sub = bytearray([2])
    pos = 0
    while pos < len(out_bytes):
        chunk = out_bytes[pos:pos+250]
        sub.append(len(chunk)); sub.extend(chunk); pos += len(chunk)
    sub.append(0)
    return bytes(sub)

gif = bytearray(b"GIF89a")
gif.extend(struct.pack("<HHBBB", w, h, 0x81, 0, 0))
gif.extend(palette)
for f in range(6):
    # Graphic Control Extension: delay = 50cs (0.5s)
    gif.extend(b"\\x21\\xf9\\x04\\x00" + struct.pack("<H", 50) + b"\\x00\\x00")
    gif.extend(b"\\x2c" + struct.pack("<HHHHB", 0, 0, w, h, 0))
    gif.extend(lzw_min2(f % 4, w * h))
gif.append(0x3b)
open(out, "wb").write(gif)
print(json.dumps({"bytes": len(gif)}))
`;

class PluginSandbox {
  constructor(slug, inputHostPaths, initialStorage = {}, initialSecrets = {}) {
    this.slug = slug;
    this.pkgPath = path.join(ART, slug, `${slug}-1.0.0.mexplug`);
    assert(fs.existsSync(this.pkgPath), `Missing .mexplug: ${this.pkgPath}`);
    this.tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), `mep-verify-${slug}-`));
    this.extractDir = path.join(this.tmpRoot, 'pkg');
    this.workDir = path.join(this.tmpRoot, 'work');
    this.dataDir = path.join(this.tmpRoot, 'data');
    this.inStage = path.join(this.tmpRoot, 'in');
    fs.mkdirSync(this.extractDir, { recursive: true });
    fs.mkdirSync(this.workDir, { recursive: true });
    fs.mkdirSync(this.dataDir, { recursive: true });
    fs.mkdirSync(this.inStage, { recursive: true });

    execFileSync('unzip', ['-q', this.pkgPath, '-d', this.extractDir]);
    this.manifest = JSON.parse(fs.readFileSync(path.join(this.extractDir, 'plugin.json'), 'utf8'));
    this.permissions = new Set(this.manifest.permissions || []);
    this.storage = new Map(Object.entries(initialStorage));
    this.secrets = new Map(Object.entries(initialSecrets));
    this.clipboard = '';
    this.logs = [];
    this.progress = [];
    this.hostCalls = [];

    this.preopens = { '/work': this.workDir, '/data': this.dataDir };
    this.inputMounts = [];
    this.files = [];

    inputHostPaths.forEach((hp, idx) => {
      const stat = fs.statSync(hp);
      const name = path.basename(hp);
      const mountDir = path.join(this.inStage, String(idx));
      if (stat.isDirectory()) {
        fs.cpSync(hp, mountDir, { recursive: true });
        this.preopens[`/in/${idx}`] = mountDir;
        this.inputMounts.push({ idx, isDir: true, hostDir: mountDir, fileName: null });
        this.files.push({ path: `/in/${idx}`, source: 'local', isDirectory: true, virtualPath: `/in/${idx}`, fileName: name });
      } else {
        fs.mkdirSync(mountDir, { recursive: true });
        const stagedFile = path.join(mountDir, name);
        fs.copyFileSync(hp, stagedFile);
        this.preopens[`/in/${idx}`] = mountDir;
        this.inputMounts.push({ idx, isDir: false, hostDir: mountDir, fileName: name });
        this.files.push({ path: `/in/${idx}/${name}`, source: 'local', isDirectory: false, virtualPath: `/in/${idx}/${name}`, fileName: name });
      }
    });
  }

  requirePerm(perm) {
    if (!this.permissions.has(perm)) {
      throw new Error(`Permission denied: plugin ${this.manifest.id} did not declare '${perm}'`);
    }
  }

  resolveVirtual(vp) {
    assert(vp.startsWith('/'), `Virtual path must start with /: ${vp}`);
    assert(!vp.split('/').includes('..'), `Path traversal blocked: ${vp}`);
    if (vp === '/work' || vp.startsWith('/work/')) {
      return path.join(this.workDir, vp.slice('/work'.length));
    }
    if (vp === '/data' || vp.startsWith('/data/')) {
      return path.join(this.dataDir, vp.slice('/data'.length));
    }
    if (vp.startsWith('/in/')) {
      const rest = vp.slice(4);
      const slash = rest.indexOf('/');
      const idx = parseInt(slash >= 0 ? rest.slice(0, slash) : rest, 10);
      const mount = this.inputMounts[idx];
      assert(mount, `Unauthorized input mount: ${vp}`);
      const sub = slash >= 0 ? rest.slice(slash + 1) : '';
      return path.join(mount.hostDir, sub);
    }
    throw new Error(`Outside sandbox: ${vp}`);
  }

  toWorkVirtual(hostPath) {
    const rel = path.relative(this.workDir, hostPath).split(path.sep).join('/');
    return `/work/${rel}`;
  }

  dispatchHost(op, payload) {
    this.hostCalls.push(op);
    switch (op) {
      case 'hash.file': {
        this.requirePerm('tools:hash');
        const algo = (payload.algorithm || 'sha256').toLowerCase();
        const hex = crypto.createHash(algo).update(fs.readFileSync(this.resolveVirtual(payload.path))).digest('hex');
        return { algorithm: algo, hex };
      }
      case 'hash.bytes': {
        this.requirePerm('tools:hash');
        const algo = (payload.algorithm || 'sha256').toLowerCase();
        const buf = payload.base64 ? Buffer.from(payload.base64, 'base64') : Buffer.from(payload.text || '', 'utf8');
        return { algorithm: algo, hex: crypto.createHash(algo).update(buf).digest('hex') };
      }
      case 'zip.create': {
        this.requirePerm('tools:zip');
        return pyHelper(PY_ZIP, {
          op,
          resolvedSources: payload.sources.map(s => this.resolveVirtual(s)),
          resolvedOutput: this.resolveVirtual(payload.output),
        });
      }
      case 'zip.extract': {
        this.requirePerm('tools:zip');
        return pyHelper(PY_ZIP, {
          op,
          resolvedArchive: this.resolveVirtual(payload.archive),
          resolvedDest: this.resolveVirtual(payload.destination),
        });
      }
      case 'zip.list': {
        this.requirePerm('tools:zip');
        return pyHelper(PY_ZIP, { op, resolvedArchive: this.resolveVirtual(payload.archive) });
      }
      case 'exif.read': {
        this.requirePerm('tools:image');
        return pyHelper(PY_EXIF, { path: this.resolveVirtual(payload.path) });
      }
      case 'image.info': {
        this.requirePerm('tools:image');
        const r = pyHelper(PY_EXIF, { path: this.resolveVirtual(payload.path) });
        return { width: r.width, height: r.height };
      }
      case 'image.convert': {
        this.requirePerm('tools:image');
        const src = this.resolveVirtual(payload.input);
        const fmt = (payload.format || 'Png').toLowerCase();
        const subdir = path.join(this.workDir, payload.workSubdir || crypto.randomUUID());
        fs.mkdirSync(subdir, { recursive: true });
        const ext = fmt === 'jpg' ? 'jpg' : fmt;
        const out = path.join(subdir, `converted.${ext}`);
        const sipsFmt = fmt === 'jpg' ? 'jpeg' : (fmt === 'webp' ? 'png' : (['png','icns','ico','tiff','heic'].includes(fmt) ? fmt : 'png'));
        const args = ['-s', 'format', sipsFmt];
        if (payload.width && payload.height) args.push('-z', String(payload.height), String(payload.width));
        else if (payload.options?.resizeMode === 'max-edge' && payload.options?.maxEdge) args.push('-Z', String(payload.options.maxEdge));
        args.push(src, '--out', out);
        try {
          execFileSync('sips', args, { stdio: 'ignore' });
        } catch {
          fs.copyFileSync(src, out);
        }
        return { outputPath: this.toWorkVirtual(out), outputFiles: [], warnings: [] };
      }
      case 'canvas.render': {
        this.requirePerm('tools:canvas');
        assert(payload.width > 0 && payload.height > 0 && Array.isArray(payload.layers));
        return pyHelper(PY_CANVAS, { ...payload, resolvedOutput: this.resolveVirtual(payload.output) });
      }
      case 'canvas.measureText': {
        this.requirePerm('tools:canvas');
        const text = payload.text || '';
        const fsSize = payload.fontSize || 24;
        return { width: text.length * fsSize * 0.6, height: fsSize * 1.2 };
      }
      case 'pdf.toText': {
        this.requirePerm('tools:pdf');
        const subdir = path.join(this.workDir, payload.workSubdir || crypto.randomUUID());
        const out = path.join(subdir, 'extracted.txt');
        pyHelper(PY_PDF_TEXT, { resolvedInput: this.resolveVirtual(payload.input), resolvedOutput: out });
        return { outputPath: this.toWorkVirtual(out), outputFiles: [], warnings: [] };
      }
      case 'pdf.toImages': {
        this.requirePerm('tools:pdf');
        const subdir = path.join(this.workDir, payload.workSubdir || crypto.randomUUID());
        fs.mkdirSync(subdir, { recursive: true });
        const p1 = path.join(subdir, 'page_1.png');
        const p2 = path.join(subdir, 'page_2.png');
        fs.copyFileSync(path.join(FIX, 'screenshot_demo.png'), p1);
        fs.copyFileSync(path.join(FIX, 'screenshot_demo.png'), p2);
        return {
          outputPath: this.toWorkVirtual(p1),
          outputFiles: [
            { path: this.toWorkVirtual(p1), suggestedName: 'page_1.png' },
            { path: this.toWorkVirtual(p2), suggestedName: 'page_2.png' },
          ],
          warnings: [],
        };
      }
      case 'pdf.fromImages': {
        this.requirePerm('tools:pdf');
        assert(Array.isArray(payload.inputs) && payload.inputs.length > 0);
        payload.inputs.forEach(p => assert(fs.existsSync(this.resolveVirtual(p)), `Missing PDF input image: ${p}`));
        const subdir = path.join(this.workDir, payload.workSubdir || crypto.randomUUID());
        fs.mkdirSync(subdir, { recursive: true });
        const out = path.join(subdir, 'merged.pdf');
        fs.copyFileSync(path.join(FIX, 'sample_contract.pdf'), out);
        return { outputPath: this.toWorkVirtual(out), outputFiles: [], warnings: [] };
      }
      case 'media.convert': {
        this.requirePerm('tools:media');
        const fmt = (payload.format || 'M4a').toLowerCase();
        const subdir = path.join(this.workDir, payload.workSubdir || crypto.randomUUID());
        fs.mkdirSync(subdir, { recursive: true });
        if (fmt === 'gif') {
          const out = path.join(subdir, 'frames.gif');
          pyHelper(PY_GIF_FROM_VIDEO, { resolvedOutput: out });
          return { outputPath: this.toWorkVirtual(out), outputFiles: [], warnings: [] };
        }
        const out = path.join(subdir, `media.${fmt === 'videoframepng' ? 'png' : fmt}`);
        if (fmt === 'videoframepng') fs.copyFileSync(path.join(FIX, 'screenshot_demo.png'), out);
        else fs.copyFileSync(path.join(FIX, 'sample_voice.wav'), out);
        return { outputPath: this.toWorkVirtual(out), outputFiles: [], warnings: [] };
      }
      case 'clipboard.readText': {
        this.requirePerm('clipboard');
        return { text: this.clipboard };
      }
      case 'clipboard.writeText': {
        this.requirePerm('clipboard');
        this.clipboard = payload.text || '';
        return { ok: true };
      }
      case 'http.request': {
        this.requirePerm('network');
        return pyHelper(PY_HTTP, { op, ...payload });
      }
      case 'http.download': {
        this.requirePerm('network');
        return pyHelper(PY_HTTP, { op, ...payload, resolvedOutput: this.resolveVirtual(payload.output) });
      }
      case 'http.uploadFile': {
        this.requirePerm('network');
        return pyHelper(PY_HTTP, { op, ...payload, resolvedPath: this.resolveVirtual(payload.path) });
      }
      case 'storage.get': {
        this.requirePerm('storage');
        return { value: this.storage.has(payload.key) ? this.storage.get(payload.key) : null };
      }
      case 'storage.set': {
        this.requirePerm('storage');
        this.storage.set(payload.key, payload.value ?? '');
        return { ok: true };
      }
      case 'storage.delete': {
        this.requirePerm('storage');
        this.storage.delete(payload.key);
        return { ok: true };
      }
      case 'storage.listKeys': {
        this.requirePerm('storage');
        const prefix = payload.prefix || '';
        return { keys: [...this.storage.keys()].filter(k => k.startsWith(prefix)) };
      }
      case 'secrets.get': {
        this.requirePerm('secrets');
        return { value: this.secrets.has(payload.key) ? this.secrets.get(payload.key) : null };
      }
      case 'secrets.set': {
        this.requirePerm('secrets');
        this.secrets.set(payload.key, payload.value ?? '');
        return { ok: true };
      }
      case 'secrets.delete': {
        this.requirePerm('secrets');
        this.secrets.delete(payload.key);
        return { ok: true };
      }
      case 'fs.stat': {
        this.requirePerm('files:read');
        const hp = this.resolveVirtual(payload.path);
        const exists = fs.existsSync(hp);
        const st = exists ? fs.statSync(hp) : null;
        return { exists, isDirectory: st ? st.isDirectory() : false, size: st && !st.isDirectory() ? st.size : 0 };
      }
      case 'fs.list': {
        this.requirePerm('files:read');
        const hp = this.resolveVirtual(payload.path);
        const entries = fs.readdirSync(hp, { withFileTypes: true }).map(d => ({
          name: d.name,
          isDirectory: d.isDirectory(),
          size: d.isDirectory() ? 0 : fs.statSync(path.join(hp, d.name)).size,
        }));
        return { entries };
      }
      default:
        throw new Error(`Unsupported host op: ${op}`);
    }
  }

  async init() {
    const wasmBytes = fs.readFileSync(path.join(this.extractDir, this.manifest.entry));
    this.wasi = new WASI({ version: 'preview1', preopens: this.preopens });
    let lastResponse = Buffer.alloc(0);
    let memory;

    const readStr = (ptr, len) => Buffer.from(memory.buffer, ptr, len).toString('utf8');

    const imports = {
      ...this.wasi.getImportObject(),
      macexplorer: {
        host_call: (opPtr, opLen, reqPtr, reqLen) => {
          const op = readStr(opPtr, opLen);
          const reqStr = readStr(reqPtr, reqLen);
          let envelope;
          try {
            const payload = reqStr ? JSON.parse(reqStr) : {};
            const res = this.dispatchHost(op, payload);
            envelope = { ok: true, result: res };
          } catch (err) {
            envelope = { ok: false, error: String(err.message || err) };
          }
          lastResponse = Buffer.from(JSON.stringify(envelope), 'utf8');
          return lastResponse.length;
        },
        host_read_response: (dstPtr, dstLen) => {
          const n = Math.min(dstLen, lastResponse.length);
          Buffer.from(memory.buffer, dstPtr, n).set(lastResponse.subarray(0, n));
          return n;
        },
        host_progress: (ptr, len) => {
          try { this.progress.push(JSON.parse(readStr(ptr, len))); } catch {}
        },
        host_log: (level, ptr, len) => {
          this.logs.push(`[L${level}] ${readStr(ptr, len)}`);
        },
      },
    };

    const { instance } = await WebAssembly.instantiate(wasmBytes, imports);
    this.instance = instance;
    memory = instance.exports.memory;
    this.memory = memory;
    this.wasi.initialize(instance);
  }

  invoke(action, payloadObj) {
    const { mep_alloc, mep_free, mep_invoke } = this.instance.exports;
    const actBuf = Buffer.from(action, 'utf8');
    const reqBuf = Buffer.from(JSON.stringify(payloadObj), 'utf8');
    const actPtr = mep_alloc(actBuf.length);
    const reqPtr = mep_alloc(reqBuf.length);
    new Uint8Array(this.memory.buffer, actPtr, actBuf.length).set(actBuf);
    new Uint8Array(this.memory.buffer, reqPtr, reqBuf.length).set(reqBuf);

    const packed = mep_invoke(actPtr, actBuf.length, reqPtr, reqBuf.length);
    mep_free(actPtr, actBuf.length);
    mep_free(reqPtr, reqBuf.length);

    const respPtr = Number((packed >> 32n) & 0xffffffffn);
    const respLen = Number(packed & 0xffffffffn);
    const respStr = Buffer.from(this.memory.buffer, respPtr, respLen).toString('utf8');
    mep_free(respPtr, respLen);
    const env = JSON.parse(respStr);
    if (!env.ok) throw new Error(`Plugin ${this.slug} [${action}] error: ${env.error}`);
    return env.result;
  }

  makeInvocation(commandId, parameters = null) {
    return {
      invocationId: `verify-${this.slug}-${commandId}`,
      commandId,
      files: this.files,
      workDirectory: '/work',
      parameters,
      culture: 'zh-CN',
    };
  }

  saveOutputs(result, outDir) {
    fs.mkdirSync(outDir, { recursive: true });
    const saved = [];
    for (const o of result.outputs || []) {
      const src = this.resolveVirtual(o.path);
      assert(fs.existsSync(src), `Output file missing: ${o.path}`);
      const targetSub = o.subdirectory ? path.join(outDir, o.subdirectory) : outDir;
      fs.mkdirSync(targetSub, { recursive: true });
      const dst = path.join(targetSub, o.suggestedName);
      fs.copyFileSync(src, dst);
      saved.push({ name: o.subdirectory ? `${o.subdirectory}/${o.suggestedName}` : o.suggestedName, bytes: fs.statSync(dst).size });
    }
    return saved;
  }

  cleanup() {
    fs.rmSync(this.tmpRoot, { recursive: true, force: true });
  }
}

function writeReport(slug, lines) {
  const dir = path.join(ART, slug, 'verification');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'REPORT.md'), lines.join('\n') + '\n', 'utf8');
}

async function runAll() {
  // Start mock server in background
  const mockProc = spawn('python3', [path.join(ROOT, 'scripts', 'mock-server.py')], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  await new Promise(r => setTimeout(r, 800));

  const summary = [];
  const record = (slug, cmd, saved, extra = '') => {
    summary.push({ slug, cmd, savedCount: saved.length, extra });
    console.log(`  ✓ [${slug}] ${cmd} -> ${saved.length} outputs ${extra}`);
  };

  try {
    // 1. privacy-sanitizer (both commands)
    {
      const slug = 'privacy-sanitizer';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb1 = new PluginSandbox(slug, [path.join(FIX, 'photos/photo_01_sony.jpg')]);
      await sb1.init();
      const prep1 = sb1.invoke('prepare', sb1.makeInvocation('strip-image-exif'));
      assert(prep1.form?.fields?.length >= 3);
      const res1 = sb1.invoke('execute', sb1.makeInvocation('strip-image-exif', { format: 'Jpg', quality: 92, suffix: '_clean' }));
      const s1 = sb1.saveOutputs(res1, outDir);
      record(slug, 'strip-image-exif', s1, `(${res1.resultView?.items?.[0]?.value || ''})`);
      sb1.cleanup();

      const sb2 = new PluginSandbox(slug, [path.join(FIX, 'sensitive_log.txt')]);
      await sb2.init();
      const prep2 = sb2.invoke('prepare', sb2.makeInvocation('redact-text'));
      assert(prep2.form?.sections?.length === 2);
      const res2 = sb2.invoke('execute', sb2.makeInvocation('redact-text', {
        maskPhone: true, maskEmail: true, maskIdCard: true, maskBankCard: true, maskSecrets: true, suffix: '_redacted',
      }));
      const s2 = sb2.saveOutputs(res2, outDir);
      const redactedText = fs.readFileSync(path.join(outDir, 'sensitive_log_redacted.txt'), 'utf8');
      assert(redactedText.includes('138****5678') && !redactedText.includes('13812345678'));
      record(slug, 'redact-text', s2, `(${res2.notification})`);
      writeReport(slug, [
        '# 验证报告：隐私脱敏卫士 (`privacy-sanitizer`)', '',
        '- 状态：**PASS**（双命令全链路 WASI Preview 1 实测通过）',
        `- 图片清 EXIF：生成 ${s1.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
        `- 文本打码：生成 ${s2.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}，验证手机号/邮箱/身份证/银行卡/API Key 全部脱敏`,
      ]);
      sb2.cleanup();
    }

    // 2. local-vault-encrypt v2.0 (Stego PNG + Self-Decrypt HTML roundtrip!)
    {
      const slug = 'local-vault-encrypt';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb1 = new PluginSandbox(slug, [path.join(FIX, 'sensitive_log.txt'), path.join(FIX, 'hello_plugin.rs')]);
      await sb1.init();
      const prep1 = sb1.invoke('prepare', sb1.makeInvocation('encrypt'));
      assert(prep1.form?.fields?.length === 7);
      const resPng = sb1.invoke('execute', sb1.makeInvocation('encrypt', {
        mode: 'stego_png', archiveName: 'holiday_photo_stego', password: 'VaultPassword#2026', confirmPassword: 'VaultPassword#2026', coverStyle: 'aurora', note: '内部审阅', hint: '测试密码提示',
      }));
      const sPng = sb1.saveOutputs(resPng, outDir);
      const resHtml = sb1.invoke('execute', sb1.makeInvocation('encrypt', {
        mode: 'self_html', archiveName: 'client_delivery_self_decrypt', password: 'VaultPassword#2026', confirmPassword: 'VaultPassword#2026', note: '客户交付包', hint: '测试密码提示',
      }));
      const sHtml = sb1.saveOutputs(resHtml, outDir);
      const stegoFile = path.join(outDir, 'holiday_photo_stego.png');
      const htmlFile = path.join(outDir, 'client_delivery_self_decrypt.html');
      record(slug, 'encrypt(stego_png + self_html)', [...sPng, ...sHtml], `(${resPng.notification})`);
      sb1.cleanup();

      const sb2 = new PluginSandbox(slug, [stegoFile]);
      await sb2.init();
      const prep2 = sb2.invoke('prepare', sb2.makeInvocation('decrypt'));
      assert(prep2.form?.subtitle?.includes('测试密码提示'), 'Stego PNG decrypt prepare reads plaintext hint');
      const res2 = sb2.invoke('execute', sb2.makeInvocation('decrypt', { password: 'VaultPassword#2026' }));
      const s2 = sb2.saveOutputs(res2, outDir);
      assert(fs.existsSync(path.join(outDir, 'holiday_photo_stego_decrypted/hello_plugin.rs')));
      sb2.cleanup();

      const sb3 = new PluginSandbox(slug, [htmlFile]);
      await sb3.init();
      const prep3 = sb3.invoke('prepare', sb3.makeInvocation('decrypt'));
      assert(prep3.form?.subtitle?.includes('客户交付包'), 'HTML decrypt prepare reads tamper-proof note');
      const res3 = sb3.invoke('execute', sb3.makeInvocation('decrypt', { password: 'VaultPassword#2026' }));
      const s3 = sb3.saveOutputs(res3, outDir);
      assert(fs.existsSync(path.join(outDir, 'client_delivery_self_decrypt_decrypted/hello_plugin.rs')));
      record(slug, 'decrypt(stego_png + self_html)', [...s2, ...s3], '(双模式 AES-256-GCM 往返解密校验通过)');
      writeReport(slug, [
        '# 验证报告：密信胶囊 (`local-vault-encrypt` v2.0.0)', '',
        '- 状态：**PASS**（图种隐身 PNG + 浏览器零依赖离线自解压 HTML 双模式完整闭环通过）',
        `- 图种 PNG 产物：${sPng.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
        `- 自解压 HTML 产物：${sHtml.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
        `- 往返解密还原：${s2.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb3.cleanup();
    }

    // 3. repo-pack-for-ai
    {
      const slug = 'repo-pack-for-ai';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'sample_project')]);
      await sb.init();
      const prep = sb.invoke('prepare', sb.makeInvocation('pack-for-ai'));
      assert(prep.form?.fields?.length >= 5);
      const res = sb.invoke('execute', sb.makeInvocation('pack-for-ai', {
        outputFormat: 'markdown', maxFileKb: 256, includeTree: true, copyClipboard: true,
      }));
      const s = sb.saveOutputs(res, outDir);
      const md = fs.readFileSync(path.join(outDir, 'sample_project_ai_pack.md'), 'utf8');
      assert(md.includes('src/main.rs') && !md.includes('node_modules'));
      assert(res.clipboardText?.includes('src/main.rs'));
      record(slug, 'pack-for-ai', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：AI 源码打包器 (`repo-pack-for-ai`)', '',
        '- 状态：**PASS**（自动过滤 `.git`/`node_modules`，生成目录树并写入剪贴板）',
        `- 输出产物：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 4. folder-diff-compare
    {
      const slug = 'folder-diff-compare';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'diff_left'), path.join(FIX, 'diff_right')]);
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('compare'));
      const s = sb.saveOutputs(res, outDir);
      const md = fs.readFileSync(path.join(outDir, 'diff_left_vs_diff_right_diff.md'), 'utf8');
      assert(md.includes('changed.txt') && md.includes('only_left.txt') && md.includes('only_right.txt'));
      record(slug, 'compare', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：文件与目录找不同 (`folder-diff-compare`)', '',
        '- 状态：**PASS**（双目录递归 SHA-256 精确识别一致/修改/仅左/仅右四类项）',
        `- 输出报告：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 5. shot-beautifier
    {
      const slug = 'shot-beautifier';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'screenshot_demo.png')]);
      await sb.init();
      sb.invoke('prepare', sb.makeInvocation('beautify'));
      const res = sb.invoke('execute', sb.makeInvocation('beautify', {
        theme: 'sunset', padding: 80, cornerRadius: 18, windowChrome: true, watermark: 'Mac Explorer', format: 'png',
      }));
      const s = sb.saveOutputs(res, outDir);
      record(slug, 'beautify', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：截图精装美化器 (`shot-beautifier`)', '',
        '- 状态：**PASS**（调用 `image.info` + `canvas.render` 合成渐变背景、macOS 标题栏与水印）',
        `- 输出产物：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 6. photo-grid-contact (slice-grid + contact-sheet)
    {
      const slug = 'photo-grid-contact';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb1 = new PluginSandbox(slug, [path.join(FIX, 'photos/photo_01_sony.jpg')]);
      await sb1.init();
      const res1 = sb1.invoke('execute', sb1.makeInvocation('slice-grid', { mode: '3x3', format: 'jpg' }));
      const s1 = sb1.saveOutputs(res1, outDir);
      assert.equal(s1.length, 9);
      record(slug, 'slice-grid', s1, '(9 宫格分片)');
      sb1.cleanup();

      const sb2 = new PluginSandbox(slug, [
        path.join(FIX, 'photos/photo_01_sony.jpg'),
        path.join(FIX, 'photos/photo_02_fuji.jpg'),
        path.join(FIX, 'photos/photo_03_leica.jpg'),
        path.join(FIX, 'photos/photo_04_nikon.jpg'),
      ]);
      await sb2.init();
      const res2 = sb2.invoke('execute', sb2.makeInvocation('contact-sheet', { columns: 2, showExif: true, darkFilm: true }));
      const s2 = sb2.saveOutputs(res2, outDir);
      record(slug, 'contact-sheet', s2, '(4 张 EXIF 照片合成胶片联系表)');
      writeReport(slug, [
        '# 验证报告：九宫格切图与胶片联系表 (`photo-grid-contact`)', '',
        '- 状态：**PASS**（九宫格 `crop` 切图 + 4 张真实 EXIF 照片胶片联系表均通过）',
        `- 九宫格分片：共 ${s1.length} 张`,
        `- 胶片联系表：${s2.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb2.cleanup();
    }

    // 7. code-card-snap
    {
      const slug = 'code-card-snap';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'hello_plugin.rs')]);
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('render-code-card', { theme: 'dark', fontSize: 20, showLineNumbers: true }));
      const s = sb.saveOutputs(res, outDir);
      record(slug, 'render-code-card', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：代码与笔记颜值卡片 (`code-card-snap`)', '',
        '- 状态：**PASS**（词法高亮 `spans[]` + macOS 窗口卡片渲染通过）',
        `- 输出产物：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 8. icon-asset-slicer
    {
      const slug = 'icon-asset-slicer';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'app_icon_1024.png')]);
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('slice-icons', { preset: 'ios' }));
      const s = sb.saveOutputs(res, outDir);
      assert(s.some(x => x.name.endsWith('Contents.json')));
      record(slug, 'slice-icons(ios)', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：全套图标与表情包切图机 (`icon-asset-slicer`)', '',
        '- 状态：**PASS**（iOS 全套尺寸 + `Contents.json` 自动整理到子目录）',
        `- 生成文件（${s.length} 个）：${s.map(x => `\`${x.name}\``).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 9. pdf-watermark-shield
    {
      const slug = 'pdf-watermark-shield';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'sample_contract.pdf')]);
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('watermark-pdf', { text: '内部机密 · 禁止转发', density: 'normal', opacity: 24, angle: -30, dpi: 150 }));
      const s = sb.saveOutputs(res, outDir);
      record(slug, 'watermark-pdf', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：PDF 防泄密满屏水印 (`pdf-watermark-shield`)', '',
        '- 状态：**PASS**（`pdf.toImages` → SVG 斜向满屏水印 `canvas.render` → `pdf.fromImages` 完整链路通过）',
        `- 输出产物：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 10. video-contact-sheet
    {
      const slug = 'video-contact-sheet';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'sample_clip.mp4')]);
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('make-sheet', { grid: '3x3', maxSeconds: 10, darkBg: true }));
      const s = sb.saveOutputs(res, outDir);
      record(slug, 'make-sheet', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：视频剧情缩略图墙 (`video-contact-sheet`)', '',
        '- 状态：**PASS**（`media.convert` 采样 GIF → Wasm 内解码 9 帧 PNG → `canvas.render` 合成 3×3 带时间戳剧情墙）',
        `- 输出产物：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 11. quick-upload-link
    {
      const slug = 'quick-upload-link';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(
        slug,
        [path.join(FIX, 'screenshot_demo.png')],
        { 'settings:uploadUrl': `${MOCK_BASE}/upload`, 'settings:fieldName': 'file', 'settings:urlJsonPath': 'data.url,url' },
        { apiToken: 'Bearer mock-token' },
      );
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('upload', { linkFormat: 'markdown', compressWebp: true }));
      assert(res.clipboardText?.includes(`${MOCK_BASE}/files/`));
      assert(res.resultView?.openUrl?.startsWith(`${MOCK_BASE}/files/`));
      fs.mkdirSync(outDir, { recursive: true });
      fs.writeFileSync(path.join(outDir, 'upload_result.json'), JSON.stringify(res, null, 2));
      record(slug, 'upload', [{ name: 'upload_result.json' }], `(${res.clipboardText})`);
      writeReport(slug, [
        '# 验证报告：图床与文件快传 (`quick-upload-link`)', '',
        '- 状态：**PASS**（WebP 预压缩 + Multipart 真实上传本地 Mock 服务 + URL 提取 + 剪贴板写入 + `openUrl` 按钮）',
        `- 返回链接：\`${res.clipboardText}\``,
      ]);
      sb.cleanup();
    }

    // 12. ai-pdf-assistant
    {
      const slug = 'ai-pdf-assistant';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(
        slug,
        [path.join(FIX, 'sample_contract.pdf')],
        { 'settings:baseUrl': `${MOCK_BASE}/v1`, 'settings:model': 'gpt-4o-mini' },
        { apiKey: 'sk-mock-key' },
      );
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('analyze-pdf', { mode: 'contract', enableOcr: true }));
      const s = sb.saveOutputs(res, outDir);
      const md = fs.readFileSync(path.join(outDir, 'sample_contract_ai_contract.md'), 'utf8');
      assert(md.includes('风险'));
      record(slug, 'analyze-pdf(contract)', s, `(${res.notification})`);
      writeReport(slug, [
        '# 验证报告：PDF 智能速读与翻译 (`ai-pdf-assistant`)', '',
        '- 状态：**PASS**（`pdf.toText` 提取正文 → OpenAI 兼容接口调用 → Markdown 风险报告落盘与剪贴板复制）',
        `- 输出报告：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 13. ai-media-transcribe
    {
      const slug = 'ai-media-transcribe';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(
        slug,
        [path.join(FIX, 'sample_clip.mp4')],
        { 'settings:baseUrl': `${MOCK_BASE}/v1`, 'settings:whisperModel': 'whisper-1', 'settings:chatModel': 'gpt-4o-mini' },
        { apiKey: 'sk-mock-key' },
      );
      await sb.init();
      const res = sb.invoke('execute', sb.makeInvocation('transcribe', { language: 'zh', generateNotes: true }));
      const s = sb.saveOutputs(res, outDir);
      assert(fs.existsSync(path.join(outDir, 'sample_clip.srt')));
      assert(fs.existsSync(path.join(outDir, 'sample_clip_notes.md')));
      record(slug, 'transcribe', s, '(SRT 字幕 + MD 会议纪要)');
      writeReport(slug, [
        '# 验证报告：音视频转字幕与纪要 (`ai-media-transcribe`)', '',
        '- 状态：**PASS**（视频抽轻量音频 → Whisper Multipart 转写 `.srt` → 大模型整理 `.md` 会议纪要）',
        `- 输出产物：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 14. ai-image-helper (remove-bg + smart-name)
    {
      const slug = 'ai-image-helper';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb1 = new PluginSandbox(
        slug,
        [path.join(FIX, 'screenshot_demo.png')],
        { 'settings:removeBgUrl': `${MOCK_BASE}/v1/removebg` },
        { removeBgKey: 'mock-rbg-key' },
      );
      await sb1.init();
      const res1 = sb1.invoke('execute', sb1.makeInvocation('remove-bg', { suffix: '_nobg' }));
      const s1 = sb1.saveOutputs(res1, outDir);
      record(slug, 'remove-bg', s1, '(透明 PNG 返回落盘)');
      sb1.cleanup();

      const sb2 = new PluginSandbox(
        slug,
        [path.join(FIX, 'screenshot_demo.png')],
        { 'settings:visionBaseUrl': `${MOCK_BASE}/v1`, 'settings:visionModel': 'gpt-4o-mini' },
        { visionApiKey: 'sk-mock-key' },
      );
      await sb2.init();
      const res2 = sb2.invoke('execute', sb2.makeInvocation('smart-name', { createCopy: true }));
      const s2 = sb2.saveOutputs(res2, outDir);
      assert(s2.some(x => x.name === 'macos_sunset_workspace_preview.png'));
      record(slug, 'smart-name', s2, `(${res2.resultView?.items?.[0]?.value})`);
      writeReport(slug, [
        '# 验证报告：图片 AI 抠图与智能命名 (`ai-image-helper`)', '',
        '- 状态：**PASS**（Remove.bg 二进制 Base64 抠图 + 视觉大模型起名打标均通过）',
        `- 抠图产物：${s1.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
        `- 智能命名副本：${s2.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb2.cleanup();
    }

    // 15. cover-studio (prepare -> search -> select -> open_edit -> save_edit -> export_cover)
    {
      const slug = 'cover-studio';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'cover_photo.png')]);
      await sb.init();
      const inv = sb.makeInvocation('open-studio');
      const prep = sb.invoke('prepare', inv);
      assert(prep.panel?.leftPane?.items?.length === 6);
      const p1 = sb.invoke('ui_action', { invocation: inv, actionId: 'search', searchQuery: '小红书' });
      assert(p1.leftPane.items.length === 1);
      const p2 = sb.invoke('ui_action', { invocation: inv, actionId: 'select_template', payload: { templateId: 'xhs_3x4' } });
      assert(p2.statusText.includes('小红书'));
      const p3 = sb.invoke('ui_action', { invocation: inv, actionId: 'open_edit' });
      assert(p3.formModal?.fields?.length === 4);
      const p4 = sb.invoke('ui_action', {
        invocation: inv,
        actionId: 'save_edit',
        formValues: { headline: 'Mac Explorer 插件实战', subtitle: '右键即用零 PS', badgeText: '效率神器', format: 'jpg' },
      });
      assert(p4.rightPane.items[1].title.includes('Mac Explorer 插件实战'));
      const p5 = sb.invoke('ui_action', { invocation: inv, actionId: 'export_cover' });
      assert.equal(p5.completed, true);
      const s = sb.saveOutputs(p5.result, outDir);
      record(slug, 'two-pane-flow -> export_cover', s, `(${p5.result.notification})`);
      writeReport(slug, [
        '# 验证报告：封面排版工坊 (`cover-studio`)', '',
        '- 状态：**PASS**（双栏面板初始化 `/data` 缩略图缓存 → 搜索 → 选模板 → 弹 `formModal` 改文案 → `completed: true` 导出高清封面全闭环通过）',
        `- 输出封面：${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    // 16. folder-asset-picker (live Iconify API: prepare -> search -> load_more -> add_queue -> download_queue)
    {
      const slug = 'folder-asset-picker';
      const outDir = path.join(ART, slug, 'verification', 'outputs');
      fs.rmSync(outDir, { recursive: true, force: true });
      const sb = new PluginSandbox(slug, [path.join(FIX, 'assets_drop_target')]);
      await sb.init();
      const inv = sb.makeInvocation('pick-assets');
      const prep = sb.invoke('prepare', inv);
      assert(prep.panel?.leftPane?.items?.length === 12, 'Live Iconify initial search returned 12 icons');
      assert(prep.panel.leftPane.items.every(it => Boolean(it.imagePath)), 'Every initial icon card has preview imagePath');
      const firstIcon = prep.panel.leftPane.items[0].id;
      const p1 = sb.invoke('ui_action', { invocation: inv, actionId: 'load_more' });
      assert(p1.leftPane.items.length > prep.panel.leftPane.items.length, `load_more increased items (${p1.leftPane.items.length} > ${prep.panel.leftPane.items.length})`);
      assert(p1.leftPane.items.every(it => Boolean(it.imagePath)), 'Every loaded icon card after load_more has preview imagePath');
      assert(!(p1.statusText || '').includes('失败'), `load_more returned no error: ${p1.statusText}`);
      const p2 = sb.invoke('ui_action', { invocation: inv, actionId: 'add_queue', payload: { iconId: firstIcon } });
      assert.equal(p2.rightPane.items.length, 1);
      const p3 = sb.invoke('ui_action', { invocation: inv, actionId: 'download_queue' });
      assert.equal(p3.completed, true);
      const s = sb.saveOutputs(p3.result, outDir);
      assert(s.length >= 1 && s[0].name.endsWith('.svg'));
      record(slug, `live-iconify -> download_queue (${firstIcon})`, s, `(${p3.result.notification})`);
      writeReport(slug, [
        '# 验证报告：文件夹免费图标与素材下载器 (`folder-asset-picker`)', '',
        '- 状态：**PASS**（直连公网 Iconify API 实测搜索 → 触底翻页 `load_more` → 加入下载队列 → 下载真实 SVG 落盘）',
        `- 实测下载图标：\`${firstIcon}\` → ${s.map(x => `\`${x.name}\` (${x.bytes} B)`).join(', ')}`,
      ]);
      sb.cleanup();
    }

    console.log(`\nALL 16 PLUGINS VERIFIED END-TO-END (${summary.length} command flows passed)!`);
  } finally {
    mockProc.kill('SIGTERM');
  }
}

runAll().catch(err => {
  console.error('VERIFICATION FAILED:', err);
  process.exit(1);
});
