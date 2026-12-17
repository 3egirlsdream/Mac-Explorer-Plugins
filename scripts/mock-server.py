#!/usr/bin/env python3
"""Local mock HTTP server for end-to-end verification of network & AI Mac Explorer plugins."""
import base64
import json
import os
import re
import struct
import zlib
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

PORT = int(os.environ.get("MOCK_PORT", "18923"))
UPLOAD_DIR = Path(__file__).resolve().parents[1] / "test-fixtures" / ".mock-uploads"
UPLOAD_DIR.mkdir(parents=True, exist_ok=True)


def tiny_transparent_png() -> bytes:
    w, h = 128, 128
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            dx, dy = x - 64, y - 64
            if dx * dx + dy * dy <= 44 * 44:
                raw.extend((99, 102, 241, 255))
            else:
                raw.extend((0, 0, 0, 0))

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def extract_multipart_filename(body: bytes) -> str:
    m = re.search(rb'filename="([^"]+)"', body)
    return m.group(1).decode("utf-8", errors="replace") if m else "uploaded.bin"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        print(f"[mock-server] {self.command} {self.path} -> " + (fmt % args))

    def send_json(self, code: int, obj: dict):
        data = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/health":
            self.send_json(200, {"ok": True, "service": "macexplorer-plugin-mock"})
            return
        if self.path.startswith("/files/"):
            name = Path(self.path[len("/files/"):]).name
            target = UPLOAD_DIR / name
            if target.is_file():
                data = target.read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
        self.send_json(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length) if length > 0 else b""

        if self.path == "/upload":
            fname = Path(extract_multipart_filename(body)).name or "upload.bin"
            (UPLOAD_DIR / fname).write_bytes(body[:1024])
            url = f"http://127.0.0.1:{PORT}/files/{fname}"
            self.send_json(200, {"ok": True, "data": {"url": url, "filename": fname}, "url": url})
            return

        if self.path == "/v1/audio/transcriptions":
            fname = extract_multipart_filename(body)
            srt = (
                "1\n00:00:00,000 --> 00:00:03,200\n"
                f"欢迎收听 Mac Explorer 插件实机验证音频（源文件：{fname}）。\n\n"
                "2\n00:00:03,200 --> 00:00:06,800\n"
                "第一项结论：Wasm API v3 插件沙盒支持音视频抽音频与转字幕闭环。\n\n"
                "3\n00:00:06,800 --> 00:00:10,000\n"
                "第二项待办：整理验证产物并归档至 GitHub 仓库。\n"
            )
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            data = srt.encode("utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return

        if self.path == "/v1/removebg":
            png = tiny_transparent_png()
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(png)))
            self.end_headers()
            self.wfile.write(png)
            return

        if self.path == "/v1/chat/completions":
            try:
                req = json.loads(body.decode("utf-8"))
            except Exception:
                req = {}
            prompt_text = json.dumps(req.get("messages", []), ensure_ascii=False)
            if "suggestedName" in prompt_text or "建议文件名" in prompt_text:
                content = json.dumps({
                    "suggestedName": "macos_sunset_workspace_preview",
                    "title": "极简日落桌面界面预览图",
                    "tags": ["桌面截图", "极简风", "高分辨率"],
                    "description": "一张色彩柔和的桌面界面预览图，适合作为产品展示配图。"
                }, ensure_ascii=False)
            elif "会议纪要" in prompt_text or "SRT" in prompt_text or "字幕" in prompt_text:
                content = (
                    "## 会议主题\nMac Explorer 插件套件验证同步\n\n"
                    "## 核心结论\n- Wasm API v3 音视频抽音频 + 转写链路畅通。\n- 密钥通过宿主 `secrets` 隔离读取。\n\n"
                    "## 行动项（Action Items）\n1. 完成 16 款插件实机验证。\n2. 整理 `SDK_FEEDBACK.md` 升级清单。"
                )
            elif "风险" in prompt_text or "合同" in prompt_text:
                content = (
                    "## 文档风险体检报告\n\n"
                    "- **高优先级**：未明确约定违约金上限与争议解决地。\n"
                    "- **中优先级**：交付验收周期缺少超时自动验收条款。\n"
                    "- **建议**：补充知识产权归属与保密期限条款。"
                )
            elif "翻译" in prompt_text or "双语" in prompt_text:
                content = (
                    "## 中英双语对照\n\n"
                    "> **Original**: Mac Explorer Plugin SDK v2.0.3 brings full Wasm sandbox support.\n\n"
                    "**中文译文**：Mac Explorer 插件 SDK v2.0.3 带来完整的 Wasm 沙盒支持。"
                )
            else:
                content = (
                    "## 文档核心摘要\n\n"
                    "1. 本文档验证了 `pdf.toText` 提取正文后调用 OpenAI 兼容接口的完整流程。\n"
                    "2. 支持自定义模型、接口地址与加密凭证读取。\n"
                    "3. 生成结果同时落盘 Markdown 并弹出可复制结果视图。"
                )
            self.send_json(200, {
                "id": "mock-cmpl-001",
                "object": "chat.completion",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}]
            })
            return

        self.send_json(404, {"error": f"unhandled path: {self.path}"})


if __name__ == "__main__":
    print(f"Starting Mac Explorer Plugin Mock Server on http://127.0.0.1:{PORT}")
    HTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
