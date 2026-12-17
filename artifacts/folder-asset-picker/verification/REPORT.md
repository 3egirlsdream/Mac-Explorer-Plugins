# 真机实测报告：文件夹免费图标与素材下载器 (`folder-asset-picker`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 真机右键文件夹打开原生双栏面板（`PluginPanelDialog`），直连公网免 Key Iconify API 拉取图标并渲染缩略图卡片。
- 点击「立即下载」从公网实时下载 SVG 落盘：0_icons/material-symbols_rocket.svg (499 B)
