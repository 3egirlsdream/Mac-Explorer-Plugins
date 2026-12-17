# 真机实测报告：PDF 防泄密满屏水印 (`pdf-watermark-shield`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 原生 PDFKit 拆页 → Skia SVG 斜向满屏水印 → 原生 PDF 合并：sample_contract_watermarked.pdf (468465 B)
