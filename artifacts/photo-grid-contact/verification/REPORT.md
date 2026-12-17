# 真机实测报告：九宫格切图与胶片联系表 (`photo-grid-contact`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 单图真机九宫格 `crop` 切图（共 9 张分片整理至子文件夹）
- 4 张真实 EXIF 照片原生 `exif.read` + Skia 复古胶片联系表：contact_sheet_4p.jpg (180204 B)
