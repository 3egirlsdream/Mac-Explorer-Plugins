# 真机实测报告：文件与目录找不同 (`folder-diff-compare`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 双文件夹 `diff_left` vs `diff_right` 真机原生 SHA-256 递归对比：diff_left_vs_diff_right_diff.md (476 B)
