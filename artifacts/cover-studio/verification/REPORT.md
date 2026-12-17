# 真机实测报告：封面排版工坊 (`cover-studio`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 真机打开原生双栏交互面板（`PluginPanelDialog`），左栏在 `/data` 动态渲染缓存 6 款封面缩略图，切换模板并点击「导出封面」完成合成。
- 真机 Skia 输出成品封面：cover_photo_cover_wechat_235.jpg (111907 B)
