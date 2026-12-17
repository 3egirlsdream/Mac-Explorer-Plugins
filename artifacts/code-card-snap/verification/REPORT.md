# 真机实测报告：代码与笔记颜值卡片 (`code-card-snap`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 宿主原生 Skia 富文本 `spans[]` 语法着色 + 行号 + 窗口卡片渲染：hello_plugin_card.png (97933 B)
