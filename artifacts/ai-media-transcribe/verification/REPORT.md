# 真机实测报告：音视频转字幕与纪要 (`ai-media-transcribe`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 真机 Multipart 上传音频至 Mock Whisper 接口生成 `.srt` + 大模型整理 `.md` 纪要：sample_voice.srt (336 B), sample_voice_notes.md (326 B)
