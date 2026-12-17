# 真机实测报告：PDF 智能速读与翻译 (`ai-pdf-assistant`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 真机原生 `pdf.toText` 提取正文 → 调用本地 Mock OpenAI 接口 → 生成报告并写入剪贴板：sample_contract_ai_summary.md (309 B)
